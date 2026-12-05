#!/usr/bin/env python3
"""Inspect only a Windows x64 client DLL's direct imports and RunWinMain export."""

import argparse
from pathlib import Path
import re
import struct
import sys


# Data directory indexes and fixed-field layouts:
# https://learn.microsoft.com/en-us/windows/win32/debug/pe-format
MAX_BYTES = 64 * 1024 * 1024
MAX_DESCRIPTORS = 1024
MAX_EXPORTS = 8192
MAX_NAME_BYTES = 512
EXPORTS = 0
IMPORTS = 1
DELAY_IMPORTS = 13
CEF_IMPORT_NAMES = {b"libcef.dll", b"libcef"}


class PEError(ValueError):
    """The inspected image is truncated, ambiguous or outside our strict policy."""


class PE:
    def __init__(self, data):
        self.data = data
        if self.read(0, 2) != b"MZ":
            raise PEError("missing MZ header")
        pointer, = self.unpack("<I", 0x3C)
        if pointer < 0x40 or self.read(pointer, 4) != b"PE\0\0":
            raise PEError("missing PE signature")

        machine, sections, _, _, _, opt_size, flags = self.unpack(
            "<HHIIIHH", pointer + 4
        )
        if machine != 0x8664 or (flags & 0x2002) != 0x2002:
            raise PEError("expected an AMD64 executable DLL")
        if not 1 <= sections <= 96:
            raise PEError("unexpected section count")

        opt = pointer + 24
        end = opt + opt_size
        self.read(opt, opt_size)
        if opt_size < 112 or self.unpack("<H", opt)[0] != 0x20B:
            raise PEError("expected a PE32+ optional header")
        image_size, headers_size = self.unpack("<II", opt + 56)
        count, = self.unpack("<I", opt + 108)
        if not DELAY_IMPORTS < count <= min(16, (opt_size - 112) // 8):
            raise PEError("missing required directory slot or invalid directory count")
        if not end + 40 * sections <= headers_size <= len(data):
            raise PEError("invalid size of headers")
        self.directories = {
            index: self.unpack("<II", opt + 112 + 8 * index)
            for index in (EXPORTS, IMPORTS, DELAY_IMPORTS)
        }
        self.sections = []
        disk_ranges = []
        for index in range(sections):
            section = end + index * 40
            vsize, rva, raw_size, raw = self.unpack("<IIII", section + 8)
            attributes, = self.unpack("<I", section + 36)
            span = max(vsize, raw_size)
            if not span:
                continue
            if not headers_size <= rva < rva + span <= image_size:
                raise PEError("invalid section RVA range")
            if raw_size and not headers_size <= raw < raw + raw_size <= len(data):
                raise PEError("invalid section file range")
            self.sections.append((rva, rva + span, raw, raw_size, attributes))
            if raw_size:
                disk_ranges.append((raw, raw + raw_size))
        self.sections.sort()
        require_disjoint([(section[0], section[1]) for section in self.sections])
        require_disjoint(disk_ranges)

    def read(self, position, length):
        if not 0 <= position <= position + length <= len(self.data):
            raise PEError("file data is truncated")
        return self.data[position:position + length]

    def unpack(self, fmt, position):
        return struct.unpack(fmt, self.read(position, struct.calcsize(fmt)))

    def region(self, rva, width):
        for start, end, raw, raw_size, attributes in self.sections:
            if start <= rva < end:
                displacement = rva - start
                if not width or displacement + width > raw_size:
                    break
                return raw + displacement, raw_size - displacement, attributes
        raise PEError("unmapped or non-file-backed image RVA")

    def directory(self, slot):
        rva, size = self.directories[slot]
        if rva == size == 0:
            return rva, size, 0
        if not rva or not size:
            raise PEError("incomplete data directory entry")
        position, _, _ = self.region(rva, size)
        return rva, size, position

    def name(self, rva):
        offset, available, _ = self.region(rva, 1)
        end = self.data.find(b"\0", offset, offset + min(MAX_NAME_BYTES, available))
        if end <= offset:
            raise PEError("missing or overlong image name")
        return self.data[offset:end]

    def imports(self, delay):
        _, size, start = self.directory(DELAY_IMPORTS if delay else IMPORTS)
        if not size:
            return set()
        fmt = "<8I" if delay else "<5I"
        width = struct.calcsize(fmt)
        names = set()
        for index in range(min(size // width, MAX_DESCRIPTORS)):
            fields = self.unpack(fmt, start + index * width)
            if not any(fields):
                return names
            if delay and fields[0] != 1:
                raise PEError("unsupported non-RVA or reserved delay-import attributes")
            name = self.name(fields[1 if delay else 3])
            # Require plain DLL names, not paths, namespace syntax or ambiguous aliases.
            if not re.fullmatch(rb"[A-Za-z0-9_+.-]+", name) or name.endswith(b"."):
                raise PEError("unsupported import name")
            names.add(name.lower())
        raise PEError("import directory is unterminated or exceeds its limit")

    def require_run_win_main(self):
        rva, size, offset = self.directory(EXPORTS)
        if size < 40:
            raise PEError("missing or truncated export directory")
        functions, names, addresses, labels, ordinals = self.unpack("<5I", offset + 20)
        if not 1 <= names <= functions <= MAX_EXPORTS:
            raise PEError("unexpected export function or name count")
        func_table, _, _ = self.region(addresses, functions * 4)
        name_table, _, _ = self.region(labels, names * 4)
        ordinal_table, _, _ = self.region(ordinals, names * 2)
        matches = 0
        for index in range(names):
            name_rva, = self.unpack("<I", name_table + index * 4)
            ordinal, = self.unpack("<H", ordinal_table + index * 2)
            if ordinal >= functions:
                raise PEError("invalid export ordinal")
            if self.name(name_rva) != b"RunWinMain":
                continue
            matches += 1
            function_rva, = self.unpack("<I", func_table + ordinal * 4)
            if rva <= function_rva < rva + size:
                raise PEError("RunWinMain is a forwarded export")
            _, _, attributes = self.region(function_rva, 1)
            if not attributes & 0x20000000:
                raise PEError("RunWinMain does not point to an executable section")
        if matches != 1:
            raise PEError("expected exactly one named RunWinMain export")


def require_disjoint(ranges):
    ranges = sorted(ranges)
    for first, second in zip(ranges, ranges[1:]):
        if second[0] < first[1]:
            raise PEError("overlapping sections are ambiguous")


def audit(data):
    image = PE(data)
    image.require_run_win_main()
    eager = image.imports(delay=False)
    delayed = image.imports(delay=True)
    if eager & CEF_IMPORT_NAMES:
        raise PEError("eager libcef.dll import: rejected for separate runtime layout")
    return ("delay-imported" if delayed & CEF_IMPORT_NAMES else "absent",
            len(eager), len(delayed))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("dll", type=Path, help="exact compiled x64 client DLL")
    args = parser.parse_args()
    try:
        with args.dll.open("rb") as handle:
            data = handle.read(MAX_BYTES + 1)
        if len(data) > MAX_BYTES:
            raise PEError("file exceeds inspection size limit")
        cef, eager, delayed = audit(data)
    except (OSError, PEError) as error:
        print(f"Windows PE import audit rejected: {error}", file=sys.stderr)
        return 1
    print(f"AMD64 PE32+ client DLL exports local RunWinMain; "
          f"direct libcef.dll import: {cef} ({eager} ordinary, {delayed} delay modules).")
    print("Static direct-import inspection only; no DLL executed and no trust checked.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
