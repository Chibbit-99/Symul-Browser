#!/usr/bin/env python3
"""Exercise the static PE audit against locally generated, never-run PE-shaped bytes."""

from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest


AUDIT = Path(__file__).with_name("windows-pe-import-audit.py").resolve()
PE_HEADER = 0x80
OPT = PE_HEADER + 24
SECTIONS = OPT + 0xF0
DATA_RVA = 0x2000
DATA_FILE = 0x400


def put(image, offset, fmt, *values):
    struct.pack_into("<" + fmt, image, offset, *values)


def directory(image, index, rva, length):
    put(image, OPT + 112 + 8 * index, "II", rva, length)


def example(*, eager=(), delay=(), label=b"RunWinMain", target=0x1000):
    image = bytearray(0xA00)
    image[:2] = b"MZ"
    put(image, 0x3C, "I", PE_HEADER)
    image[PE_HEADER:PE_HEADER + 4] = b"PE\0\0"
    put(image, PE_HEADER + 4, "HHIIIHH", 0x8664, 2, 0, 0, 0, 0xF0, 0x2022)
    put(image, OPT, "H", 0x20B)
    put(image, OPT + 56, "II", 0x3000, 0x200)
    put(image, OPT + 108, "I", 16)

    put(image, SECTIONS, "8sIIIIIIIHH", b".text", 0x200, 0x1000, 0x200, 0x200,
        0, 0, 0, 0, 0)
    # Set the executable bit on the synthetic function section.
    put(image, SECTIONS + 36, "I", 0x60000020)
    put(image, SECTIONS + 40, "8sIIII", b".rdata", 0x600, DATA_RVA, 0x600, DATA_FILE)
    put(image, SECTIONS + 76, "I", 0x40000040)

    directory(image, 0, DATA_RVA, 0x90)
    put(image, DATA_FILE + 20, "5I", 1, 1, DATA_RVA + 0x40, DATA_RVA + 0x44,
        DATA_RVA + 0x48)
    put(image, DATA_FILE + 0x40, "IIH", target, DATA_RVA + 0x50, 0)
    image[DATA_FILE + 0x50:DATA_FILE + 0x50 + len(label) + 1] = label + b"\0"

    if eager:
        directory(image, 1, DATA_RVA + 0x100, 20 * (len(eager) + 1))
        for index, dll in enumerate(eager):
            name = 0x300 + index * 32
            put(image, DATA_FILE + 0x100 + 20 * index, "5I", 0, 0, 0, DATA_RVA + name, 0)
            image[DATA_FILE + name:DATA_FILE + name + len(dll) + 1] = dll + b"\0"
    if delay:
        directory(image, 13, DATA_RVA + 0x200, 32 * (len(delay) + 1))
        for index, dll in enumerate(delay):
            name = 0x400 + index * 32
            put(image, DATA_FILE + 0x200 + 32 * index, "8I", 1, DATA_RVA + name,
                0, 0, 0, 0, 0, 0)
            image[DATA_FILE + name:DATA_FILE + name + len(dll) + 1] = dll + b"\0"
    return image


class Audit(unittest.TestCase):
    def setUp(self):
        output = tempfile.TemporaryDirectory(prefix="symul-pe-audit-")
        self.addCleanup(output.cleanup)
        self.dll = Path(output.name) / "synthetic.dll"

    def cli(self, image):
        self.dll.write_bytes(image)
        return subprocess.run(
            [sys.executable, str(AUDIT), str(self.dll)],
            capture_output=True, text=True, timeout=10,
        )

    def accepts(self, image, evidence):
        result = self.cli(image)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(evidence, result.stdout)
        self.assertIn("no DLL executed and no trust checked", result.stdout)

    def rejects(self, image, reason):
        result = self.cli(image)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn(reason, result.stderr)
        self.assertNotIn("Traceback", result.stderr)

    def test_distinguishes_normal_delayed_and_absent_cef_imports(self):
        self.accepts(example(eager=(b"KERNEL32.dll",), delay=(b"LIBCEF.DLL",)),
                     "delay-imported (1 ordinary, 1 delay modules)")
        self.accepts(example(eager=(b"KERNEL32.dll",), delay=(b"USER32.dll",)),
                     "absent (1 ordinary, 1 delay modules)")
        self.accepts(example(), "absent (0 ordinary, 0 delay modules)")

    def test_eager_cef_is_rejected_even_when_a_delay_entry_also_exists(self):
        for eager in (b"LiBcEf.DlL", b"libcef"):
            with self.subTest(eager=eager):
                self.rejects(example(eager=(b"USER32.dll", eager), delay=(b"libcef.dll",)),
                             "eager libcef.dll import")

    def test_wrong_architecture_and_non_dll(self):
        for machine, flags in ((0xAA64, 0x2022), (0x14C, 0x2022), (0x8664, 0x22)):
            with self.subTest(machine=machine, flags=flags):
                image = example()
                put(image, PE_HEADER + 4, "H", machine)
                put(image, PE_HEADER + 22, "H", flags)
                self.rejects(image, "expected an AMD64 executable DLL")
        image = example()
        put(image, OPT, "H", 0x10B)
        self.rejects(image, "expected a PE32+")

    def test_wrong_export_forwarder_and_non_executable_address(self):
        self.rejects(example(label=b"runWinMain"), "named RunWinMain")
        self.rejects(example(label=b"RunWinMainExtra"), "named RunWinMain")
        self.rejects(example(target=DATA_RVA + 0x58), "forwarded export")
        self.rejects(example(target=DATA_RVA + 0xA0), "executable section")
        image = example()
        put(image, DATA_FILE + 0x48, "H", 1)
        self.rejects(image, "invalid export ordinal")

    def test_malformed_import_layout_does_not_pass_as_absence(self):
        image = example(eager=(b"KERNEL32.dll",))
        directory(image, 1, DATA_RVA + 0x100, 20)
        self.rejects(image, "unterminated")
        image = example(delay=(b"KERNEL32.dll",))
        directory(image, 13, DATA_RVA + 0x200, 32)
        self.rejects(image, "unterminated")
        image = example(delay=(b"libcef.dll",))
        put(image, DATA_FILE + 0x200, "I", 0)
        self.rejects(image, "delay-import attributes")
        image = example(eager=(b"x.dll",))
        put(image, DATA_FILE + 0x100 + 12, "I", DATA_RVA + 0x600)
        self.rejects(image, "unmapped")
        self.rejects(example(eager=(b"fake/libcef.dll",)), "unsupported import name")
        image = example()
        directory(image, 13, 0, 32)
        self.rejects(image, "incomplete data directory")

    def test_bounds_and_ambiguous_sections_fail_closed(self):
        self.rejects(example()[:-1], "invalid section file range")
        self.rejects(b"MZ", "truncated")
        image = example()
        put(image, OPT + 108, "I", 13)
        self.rejects(image, "missing required directory slot")
        image = example()
        put(image, SECTIONS + 40 + 12, "I", 0x1100)
        self.rejects(image, "overlapping sections")


if __name__ == "__main__":
    unittest.main()
