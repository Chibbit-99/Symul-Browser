#!/usr/bin/python3 -I
"""Prove real dpkg-deb ownership normalization on a tiny inert Linux fixture.

This deliberately builds only a fake package with no runtime or valid
executables. It does not install, extract, execute or upload the package.
Pass --version-only [-v] to compare fixed Debian versions without building a package.
Run on Debian/Ubuntu as an ordinary user, not root, using system dpkg-deb
(with --root-owner-group, --fsys-tarfile and --ctrl-tarfile).
"""

from io import BytesIO
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tarfile
import tempfile
import unittest

TOOL = "/usr/bin/dpkg-deb"
CONTROL = b"""Package: symul-layout-fixture
Version: 0.0.1~synthetic1
Section: devel
Priority: optional
Architecture: amd64
Maintainer: Symul Synthetic Fixture <fixture@example.invalid>
Description: Inert Symul packaging mechanics fixture
 No browser or runtime is supplied. Do not install.
"""
FILES = {
    "usr/bin/symul": (0o755, b"\0synthetic launcher bytes; never execute\n"),
    "usr/lib/symul/symul": (0o755, b"\0synthetic browser bytes; never execute\n"),
    "usr/lib/symul/cef/libcef.so": (0o644, b"\0synthetic library bytes; never load\n"),
    "usr/share/doc/symul/copyright": (0o644, b"Fixture marker only, not a license receipt.\n"),
}
LIMIT = 128 * 1024


def no_privileges():
    if sys.platform != "linux" or os.uname().machine != "x86_64":
        raise RuntimeError("Run on ordinary-user Linux x86-64.")
    uid, gid = os.getuid(), os.getgid()
    if (uid == 0 or gid == 0 or 0 in os.getgroups()
            or os.getresuid() != (uid,) * 3 or os.getresgid() != (gid,) * 3):
        raise RuntimeError("Ordinary matching real/effective/saved identities are required.")
    # Only inspect this process. An active capability set is not an ordinary
    # test identity even when the real user ID is nonzero.
    with open("/proc/self/status", encoding="ascii") as status:
        observed = dict(tuple(line.split(":", 1)) for line in status if ":" in line)
    if any(int(observed[key].strip(), 16) for key in ("CapInh", "CapPrm", "CapEff", "CapAmb")):
        raise RuntimeError("Refusing to claim ordinary-user proof with process capabilities.")


# Test-only mapping from fixed, canonical release receipt labels, not filenames.
DPKG = "/usr/bin/dpkg"
DECIMAL = r"(0|[1-9][0-9]*)"
RELEASE_LABEL = re.compile(
    rf"{DECIMAL}\.{DECIMAL}\.{DECIMAL}(?:-preview\.([1-9][0-9]*))?", re.ASCII
)


def synthetic_debian_version(label):
    match = RELEASE_LABEL.fullmatch(label) if 5 <= len(label) <= 40 else None
    if match is None:
        raise ValueError("Expected a canonical release label.")
    major, minor, patch, preview = match.groups()
    if (any(int(part) > 0xFFFF for part in (major, minor, patch))
            or (preview is not None and int(preview) > 0xFFFFFFFF)):
        raise ValueError("Release component exceeds its canonical width.")
    prerelease = f"~preview.{preview}" if preview is not None else ""
    return f"{major}.{minor}.{patch}{prerelease}-1"


class DpkgVersionTest(unittest.TestCase):
    def check_dpkg(self, *args, status=0):
        # Only comparison/validation of fixed strings, never dpkg package actions.
        result = subprocess.run([DPKG, *args], cwd="/", env={"LC_ALL": "C"},
                                capture_output=True, check=False, timeout=12)
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (status, b"", b""), args)

    def test_release_previews_use_numeric_order_and_sort_below_stable(self):
        expected = (
            ("0.1.0", "0.1.0-1"),
            ("0.1.1-preview.1", "0.1.1~preview.1-1"),
            ("0.1.1-preview.2", "0.1.1~preview.2-1"),
            ("0.1.1-preview.10", "0.1.1~preview.10-1"),
            ("0.1.1", "0.1.1-1"),
            ("65535.65535.65535-preview.4294967295", "65535.65535.65535~preview.4294967295-1"),
        )
        versions = []
        for label, version in expected:
            with self.subTest(label=label):
                observed = synthetic_debian_version(label)
                self.assertEqual(observed, version)
                self.check_dpkg("--validate-version", observed)
                self.check_dpkg("--compare-versions", observed, "eq", version)
                versions.append(observed)
        for older, newer in zip(versions, versions[1:]):
            with self.subTest(older=older, newer=newer):
                self.check_dpkg("--compare-versions", older, "lt", newer)
                self.check_dpkg("--compare-versions", newer, "lt", older, status=1)

    def test_raw_filename_label_would_invert_the_stable_preview_relation(self):
        # The release label used in a filename is not a Debian Version.
        self.check_dpkg("--compare-versions", "0.1.1-preview.1", "gt", "0.1.1")
        self.check_dpkg("--compare-versions", "0.1.1-preview.1", "lt", "0.1.1", status=1)

    def test_noncanonical_or_overflowing_release_labels_are_rejected(self):
        for label in ("", "v0.1.1", "00.1.1", "0.01.1", "0.1.01",
                      "0.1.1-preview.0", "0.1.1-preview.01", "0.1.1-preview",
                      "0.1.1-rc.1", "0.1.1+build", "０.1.1", "0.1.1\n",
                      "symul-0.1.1-preview.1-linux-amd64.deb",
                      "65536.0.0", "0.65536.0", "0.0.65536",
                      "0.1.1-preview.4294967296", "9" * 41 + ".1.1"):
            with self.subTest(label=label):
                with self.assertRaises(ValueError):
                    synthetic_debian_version(label)


def directories(members):
    result = {""}
    for name in members:
        parents = Path(name).parents
        result.update(parent.as_posix() for parent in parents if parent != Path("."))
    return result


def read_metadata(raw, files, *, owner):
    """Compare exact tar member headers and inert bytes without extracting data."""
    if not 0 < len(raw) <= LIMIT:
        raise ValueError("Unexpected synthetic tar size.")
    required_dirs = directories(files)
    remaining = required_dirs | files.keys()
    with tarfile.open(fileobj=BytesIO(raw), mode="r:") as archive:
        for item in archive:
            if item.name == ".":
                relative = ""
            elif item.name.startswith("./"):
                relative = item.name[2:]
            else:
                raise ValueError("Unexpected archive path prefix.")
            if relative not in remaining:
                raise ValueError("Unexpected or duplicated archive member.")
            remaining.remove(relative)
            if (item.uid, item.gid) != owner:
                raise ValueError(f"Unexpected tar ownership for {relative or '.'}.")
            if item.linkname or item.pax_headers or item.sparse:
                raise ValueError("Unexpected link or extra tar metadata.")
            if relative in required_dirs:
                if item.type != tarfile.DIRTYPE or item.mode != 0o755 or item.size:
                    raise ValueError("Unexpected staged directory mode or kind.")
            else:
                mode, contents = files[relative]
                if item.type != tarfile.REGTYPE or item.mode != mode or item.size != len(contents):
                    raise ValueError("Unexpected staged file mode, kind or size.")
                with archive.extractfile(item) as stream:
                    if stream.read(len(contents) + 1) != contents:
                        raise ValueError("Unexpected synthetic member contents.")
    if remaining:
        raise ValueError("Required synthetic tar member is missing.")


class DpkgDebFixtureTest(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory(prefix="symul-synthetic-deb-", dir="/tmp")
        self.addCleanup(work.cleanup)
        self.work = Path(work.name)
        self.stage = self.work / "staged"
        self.stage.mkdir()
        self.stage.chmod(0o755)
        for name in sorted((directories(FILES) - {""}) | {"DEBIAN"}):
            folder = self.stage / name
            folder.mkdir()
            folder.chmod(0o755)
        self.expected_disk = {"DEBIAN/control": (0o644, CONTROL), **FILES}
        for name, (mode, contents) in self.expected_disk.items():
            path = self.stage / name
            with path.open("xb") as stream:
                stream.write(contents)
            path.chmod(mode)
        self.env = {
            "PATH": "/usr/bin:/bin", "LC_ALL": "C", "HOME": str(self.work),
            "TMPDIR": str(self.work), "SOURCE_DATE_EPOCH": "1764000000",
        }

    def dpkg(self, *args):
        # The sole external program is the trusted system archive tool. All
        # dpkg input paths point into this run's bounded disposable fixture.
        result = subprocess.run([TOOL, *args], cwd=self.work, env=self.env,
                                capture_output=True, check=True, timeout=12)
        if len(result.stdout) > LIMIT or len(result.stderr) > LIMIT:
            raise ValueError("Unexpected synthetic archive tool output size.")
        return result.stdout

    def build(self, *, root_owner_group):
        expected_uid_gid = (os.getuid(), os.getgid())
        self.assertNotEqual(expected_uid_gid[0], 0)
        # Demonstrate producer files were not root-created or root-staged.
        known = directories(FILES) | directories(self.expected_disk) | self.expected_disk.keys()
        observed = {path.relative_to(self.stage).as_posix() for path in self.stage.rglob("*")}
        self.assertEqual(observed, known - {""})
        for name in known:
            path = self.stage / name
            info = path.lstat()
            self.assertEqual((info.st_uid, info.st_gid), expected_uid_gid)
            if name in self.expected_disk:
                self.assertTrue(stat.S_ISREG(info.st_mode))
                self.assertEqual(stat.S_IMODE(info.st_mode), self.expected_disk[name][0])
                self.assertEqual(info.st_nlink, 1)
            else:
                self.assertTrue(stat.S_ISDIR(info.st_mode))
                self.assertEqual(stat.S_IMODE(info.st_mode), 0o755)

        target = self.work / "synthetic-layout-only.deb"
        args = ["-Zgzip"]
        if root_owner_group:
            args += ["--root-owner-group"]
        self.dpkg(*args, "--build", str(self.stage), str(target))
        info = target.lstat()
        self.assertTrue(stat.S_ISREG(info.st_mode))
        self.assertEqual(info.st_uid, expected_uid_gid[0])
        self.assertGreater(info.st_size, 0)
        self.assertLessEqual(info.st_size, LIMIT)
        return target

    def test_root_owner_group_writes_root_tar_headers_without_root_staging(self):
        package = self.build(root_owner_group=True)
        read_metadata(self.dpkg("--fsys-tarfile", str(package)), FILES, owner=(0, 0))
        # The control tar must contain only the exact fixed control file: no
        # preinst, postinst, triggers, conffiles or other package machinery.
        read_metadata(self.dpkg("--ctrl-tarfile", str(package)), {"control": (0o644, CONTROL)},
                      owner=(0, 0))

    def test_unmodified_default_ownership_is_rejected_as_root_owned(self):
        package = self.build(root_owner_group=False)
        data = self.dpkg("--fsys-tarfile", str(package))
        read_metadata(data, FILES, owner=(os.getuid(), os.getgid()))
        with self.assertRaisesRegex(ValueError, "Unexpected tar ownership"):
            read_metadata(data, FILES, owner=(0, 0))


if __name__ == "__main__":
    try:
        no_privileges()
    except (KeyError, OSError, ValueError, RuntimeError) as error:
        sys.exit(str(error))
    if len(sys.argv) > 1 and sys.argv[1] == "--version-only":
        options = sys.argv[2:]
        if options not in ([], ["-v"], ["--verbose"]):
            sys.exit("Usage: test-linux-synthetic-deb.py --version-only [-v]")
        unittest.main(argv=[sys.argv[0], *options, "DpkgVersionTest"])
    else:
        unittest.main()
