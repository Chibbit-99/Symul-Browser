#!/usr/bin/env python3
"""Account for a Linux x86-64 ET_DYN ELF's file bytes without loading it."""

import argparse
from io import BytesIO
import json
import os
import stat
import struct
import sys
import unittest

ELF_HEADER = struct.Struct("<16sHHIQQQIHHHHHH")
SECTION = struct.Struct("<IIQQQQIIQQ")
MAX_SECTIONS = 4096
MAX_NAMES = 1024 * 1024
MAX_NAME = 256
SHT_NULL, SHT_SYMTAB, SHT_STRTAB, SHT_NOBITS, SHT_DYNSYM, SHT_SYMTAB_SHNDX = 0, 2, 3, 8, 11, 18
SHF_ALLOC, SHF_EXECINSTR = 2, 4
BUCKETS = (
    "allocated_executable",
    "allocated_dynamic_symbols_strings",
    "allocated_other",
    "nonallocated_named_debug",
    "nonallocated_static_symbols_strings",
    "nonallocated_other",
    "headers_padding_unassigned",
)


def extent(offset, length, file_bytes):
    end = offset + length
    if offset < 0 or length < 0 or end > file_bytes:
        raise ValueError("ELF extent is outside the file")
    return offset, end


def read_at(stream, offset, length, file_bytes):
    extent(offset, length, file_bytes)
    stream.seek(offset)
    value = stream.read(length)
    if len(value) != length:
        raise ValueError("ELF was truncated during the metadata read")
    return value


def name_at(names, offset):
    if offset >= len(names):
        raise ValueError("section name offset is out of range")
    end = names.find(b"\0", offset, offset + MAX_NAME)
    if end < 0:
        raise ValueError("section name is unterminated or oversized")
    return names[offset:end]


def linked_strings(sections, kind):
    result = set()
    for section in sections:
        if section[1] == kind:
            index = section[6]
            if not 0 < index < len(sections) or sections[index][1] != SHT_STRTAB:
                raise ValueError("symbol table does not link to a valid string table")
            result.add(index)
    return result


def bucket_for(index, section, name, sections, dyn_strings, static_strings):
    kind, flags, link = section[1], section[2], section[6]
    if flags & SHF_ALLOC:
        if flags & SHF_EXECINSTR:
            return "allocated_executable"
        if kind == SHT_DYNSYM or index in dyn_strings:
            return "allocated_dynamic_symbols_strings"
        return "allocated_other"
    if name.startswith((b".debug_", b".zdebug_")) or name in {
        b".gdb_index", b".gnu_debugdata", b".stab", b".stabstr",
    }:
        return "nonallocated_named_debug"
    if kind == SHT_SYMTAB or index in static_strings:
        return "nonallocated_static_symbols_strings"
    if kind == SHT_SYMTAB_SHNDX and 0 < link < len(sections) and sections[link][1] == SHT_SYMTAB:
        return "nonallocated_static_symbols_strings"
    return "nonallocated_other"


def classify_elf(stream, file_bytes):
    h = ELF_HEADER.unpack(read_at(stream, 0, ELF_HEADER.size, file_bytes))
    ident, elf_type, machine, version = h[:4]
    if ident[:7] != b"\x7fELF\x02\x01\x01" or (elf_type, machine, version) != (3, 62, 1):
        raise ValueError("expected little-endian ELF64 x86-64 ET_DYN")
    phoff, shoff, _flags, ehsize, phentsize, phnum, shentsize, shnum, names_index = h[5:]
    if ehsize != ELF_HEADER.size or shentsize != SECTION.size or shoff < ehsize:
        raise ValueError("missing or unsupported ELF section headers")
    zero = SECTION.unpack(read_at(stream, shoff, SECTION.size, file_bytes))
    if zero[1] != SHT_NULL:
        raise ValueError("expected section zero to be inactive")
    shnum = shnum or zero[5]
    names_index = zero[6] if names_index == 0xFFFF else names_index
    phnum = zero[7] if phnum == 0xFFFF else phnum
    if not 1 <= shnum <= MAX_SECTIONS or not 0 < names_index < shnum:
        raise ValueError("section table or section-name index is outside the bounded format")

    table_bytes = shnum * SECTION.size
    sections = list(SECTION.iter_unpack(read_at(stream, shoff, table_bytes, file_bytes)))
    ranges = [(0, ehsize), extent(shoff, table_bytes, file_bytes)]
    if phnum:
        if phentsize != 56 or phnum > MAX_SECTIONS or phoff < ehsize:
            raise ValueError("unsupported ELF program-header bounds")
        ranges.append(extent(phoff, phnum * phentsize, file_bytes))
    names_section = sections[names_index]
    if names_section[1] != SHT_STRTAB or not 1 <= names_section[5] <= MAX_NAMES:
        raise ValueError("unsupported section-name string table")
    names = read_at(stream, names_section[4], names_section[5], file_bytes)
    if names[0] != 0 or names[-1] != 0:
        raise ValueError("section-name string table must be NUL-bounded")

    statics = linked_strings(sections, SHT_SYMTAB)
    dynamics = linked_strings(sections, SHT_DYNSYM)
    buckets = dict.fromkeys(BUCKETS, 0)
    nobits = 0
    for index, section in enumerate(sections):
        name_index, kind, flags, _address, offset, size = section[:6]
        if kind == SHT_NOBITS:
            if flags & SHF_ALLOC:
                nobits += size
            continue
        if kind == SHT_NULL or not size:
            continue
        ranges.append(extent(offset, size, file_bytes))
        name = name_at(names, name_index)
        bucket = bucket_for(index, section, name, sections, dynamics, statics)
        buckets[bucket] += size
    end = 0
    for first, last in sorted(ranges):
        if first < end:
            raise ValueError("overlapping ELF ranges would double-count file bytes")
        end = last
    buckets["headers_padding_unassigned"] = file_bytes - sum(buckets.values())
    return {
        "file_bytes": file_bytes,
        "section_headers": shnum,
        "file_bytes_by_section_kind": buckets,
        "allocated_nobits_declared_bytes_not_on_disk": nobits,
    }


def report_file(path, expected_bytes):
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
    with os.fdopen(os.open(path, flags), "rb") as stream:
        before = os.fstat(stream.fileno())
        if not stat.S_ISREG(before.st_mode) or before.st_size != expected_bytes:
            raise ValueError("expected a regular file with the exact reported logical size")
        result = classify_elf(stream, before.st_size)
        after = os.fstat(stream.fileno())
        if (before.st_size, before.st_mtime_ns, before.st_ctime_ns) != (
            after.st_size, after.st_mtime_ns, after.st_ctime_ns,
        ):
            raise ValueError("ELF changed during the metadata read")
    return result


def synthetic_elf(*, overlap=False, bad_link=False):
    names = b"\0.shstrtab\0.text\0.rodata\0.bss\0.debug_info\0.symtab\0.strtab\0.dynsym\0.dynstr\0"
    shoff = ELF_HEADER.size
    shnum = 10
    start = shoff + shnum * SECTION.size
    cursor = start

    def section(name, kind, flags, size, link=0):
        nonlocal cursor
        data = SECTION.pack(names.index(name + b"\0"), kind, flags, 0, cursor, size, link, 0, 1, 0)
        if kind != SHT_NOBITS:
            cursor += size
        return data

    entries = [
        bytes(SECTION.size),
        section(b".shstrtab", SHT_STRTAB, 0, len(names)),
        section(b".text", 1, SHF_ALLOC | SHF_EXECINSTR, 40),
    ]
    if overlap:
        cursor -= 1
    entries += [
        section(b".rodata", 1, SHF_ALLOC, 20),
        section(b".bss", SHT_NOBITS, SHF_ALLOC, 1024),
        section(b".debug_info", 1, 0, 30),
        section(b".symtab", SHT_SYMTAB, 0, 24, 99 if bad_link else 7),
        section(b".strtab", SHT_STRTAB, 0, 8),
        section(b".dynsym", SHT_DYNSYM, SHF_ALLOC, 24, 9),
        section(b".dynstr", SHT_STRTAB, SHF_ALLOC, 6),
    ]
    ident = b"\x7fELF\x02\x01\x01".ljust(16, b"\0")
    return (
        ELF_HEADER.pack(ident, 3, 62, 1, 0, 0, shoff, 0, ELF_HEADER.size, 0, 0, SECTION.size, shnum, 1)
        + b"".join(entries) + names + bytes(cursor - start - len(names)) + b"\0" * 3
    )


class AccountingTests(unittest.TestCase):
    def test_code_data_debug_and_symbols_are_not_conflated(self):
        elf = synthetic_elf()
        result = classify_elf(BytesIO(elf), len(elf))
        actual = result["file_bytes_by_section_kind"]
        self.assertEqual(tuple(actual.values())[:5], (40, 30, 20, 30, 32))
        self.assertEqual(sum(actual.values()), len(elf))
        self.assertEqual(actual["headers_padding_unassigned"], ELF_HEADER.size + 10 * SECTION.size + 3)
        self.assertEqual(result["allocated_nobits_declared_bytes_not_on_disk"], 1024)
        self.assertNotIn(".debug_info", json.dumps(result))

    def test_invalid_extents_and_links_are_rejected(self):
        for elf in (synthetic_elf(overlap=True), synthetic_elf(bad_link=True), synthetic_elf()[:-4]):
            with self.assertRaises(ValueError):
                classify_elf(BytesIO(elf), len(elf))

    def test_reads_only_metadata_with_bounded_size(self):
        class ReadCounter(BytesIO):
            count = 0

            def read(self, size):
                self.count += size
                return super().read(size)

        elf = synthetic_elf() + bytes(2 * 1024 * 1024)
        reader = ReadCounter(elf)
        classify_elf(reader, len(elf))
        self.assertLess(reader.count, 1024)


def main():
    if sys.argv[1:] == ["--self-test"]:
        unittest.main(argv=[sys.argv[0]])
        return
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("elf")
    parser.add_argument("--expect-bytes", type=int, required=True)
    args = parser.parse_args()
    try:
        print(json.dumps(report_file(args.elf, args.expect_bytes), indent=2))
    except OSError:
        parser.exit(1, "ELF metadata is unreadable\n")
    except ValueError as error:
        parser.exit(1, f"invalid ELF input: {error}\n")


if __name__ == "__main__":
    main()
