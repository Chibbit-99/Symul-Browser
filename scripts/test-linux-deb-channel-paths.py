#!/usr/bin/python3 -I
"""Exercise proposed package channel paths using inert, in-memory declarations."""

from dataclasses import dataclass, replace
import re
import unittest


COMPONENT = re.compile(r"[a-zA-Z0-9][a-zA-Z0-9_.-]{0,47}", re.ASCII)
MAX_PATH = 144
MAX_MEMBERS = 16


@dataclass(frozen=True)
class Member:
    path: str
    mode: int = 0o644
    uid: int = 0
    gid: int = 0
    kind: str = "regular"


@dataclass(frozen=True)
class Package:
    name: str
    members: tuple[Member, ...]
    launcher: str
    executable: str
    resources: str
    library_path: str
    preload: str
    desktop: tuple[tuple[str, str], ...]
    relationships: tuple[tuple[str, str], ...] = ()


# Separate reviewed candidate manifests, not name substitution in one template.
STABLE = Package(
    "symul",
    (
        Member("usr/bin/symul", 0o755),
        Member("usr/lib/symul/symul", 0o755),
        Member("usr/lib/symul/cef/libcef.so"),
        Member("usr/lib/symul/cef/resources.pak"),
        Member("usr/share/doc/symul/copyright"),
        Member("usr/share/applications/org.symul.Browser.desktop"),
        Member("usr/share/icons/hicolor/256x256/apps/symul.png"),
    ),
    "/usr/bin/symul",
    "/usr/lib/symul/symul",
    "/usr/lib/symul/cef",
    "/usr/lib/symul/cef",
    "/usr/lib/symul/cef/libcef.so",
    (("Type", "Application"), ("Name", "Symul"),
     ("Exec", "/usr/bin/symul"), ("Icon", "symul")),
)

PREVIEW = Package(
    "symul-preview",
    (
        Member("usr/bin/symul-preview", 0o755),
        Member("usr/lib/symul-preview/symul", 0o755),
        Member("usr/lib/symul-preview/cef/libcef.so"),
        Member("usr/lib/symul-preview/cef/resources.pak"),
        Member("usr/share/doc/symul-preview/copyright"),
        Member("usr/share/applications/org.symul.BrowserPreview.desktop"),
        Member("usr/share/icons/hicolor/256x256/apps/symul-preview.png"),
    ),
    "/usr/bin/symul-preview",
    "/usr/lib/symul-preview/symul",
    "/usr/lib/symul-preview/cef",
    "/usr/lib/symul-preview/cef",
    "/usr/lib/symul-preview/cef/libcef.so",
    (("Type", "Application"), ("Name", "Symul Preview"),
     ("Exec", "/usr/bin/symul-preview"), ("Icon", "symul-preview")),
)


def require(condition, message):
    if not condition:
        raise ValueError(message)


def normalized(path):
    return (len(path) <= MAX_PATH
            and 2 <= len(path.split("/")) <= 9
            and all(COMPONENT.fullmatch(part) and not part.endswith(".")
                    for part in path.split("/")))


def paths(pkg):
    require(0 < len(pkg.members) <= MAX_MEMBERS, "Unexpected member count.")
    seen = set()
    for item in pkg.members:
        require(normalized(item.path), "Noncanonical member path.")
        require(item.path not in seen, "Duplicate member path.")
        require((item.kind, item.uid, item.gid) == ("regular", 0, 0)
                and item.mode in (0o644, 0o755), "Unsafe declared member.")
        seen.add(item.path)
    return seen


def check_channel(pkg, expected):
    require(pkg.name == expected.name, "Wrong channel package name.")
    require(set(pkg.members) == set(expected.members), "Unexpected channel members or modes.")
    require(not pkg.relationships, "Unexpected channel relationship.")
    require((pkg.launcher, pkg.executable, pkg.resources, pkg.library_path, pkg.preload)
            == (expected.launcher, expected.executable, expected.resources,
                expected.library_path, expected.preload), "Launcher is not fixed to its channel.")
    # Exact control allowlist ensures any MIME handler, action, TryExec,
    # D-Bus activation or unexpected key fails instead of being ignored.
    config = dict(pkg.desktop)
    require(len(config) == len(pkg.desktop) == len(expected.desktop)
            and config == dict(expected.desktop), "Unexpected desktop entry or icon.")


def check_pair(stable, preview):
    a, b = paths(stable), paths(preview)
    # A regular file may not occupy a shared directory ancestor either.
    require(not a & b and not any(x.startswith(y + "/") or y.startswith(x + "/")
                                  for x in a for y in b), "Channel path ownership collision.")
    check_channel(stable, STABLE)
    check_channel(preview, PREVIEW)


class CandidateChannelTest(unittest.TestCase):
    def assert_preview_rejected(self, pattern, **changes):
        with self.assertRaisesRegex(ValueError, pattern):
            check_pair(STABLE, replace(PREVIEW, **changes))

    def test_independent_path_sets_pass(self):
        # The observed record order is not a part of the policy.
        check_pair(replace(STABLE, members=STABLE.members[::-1]),
                   replace(PREVIEW, desktop=PREVIEW.desktop[::-1]))

    def test_cross_channel_collision_and_directory_ancestor_fail(self):
        for item in (Member("usr/bin/symul", 0o755), Member("usr/lib/symul")):
            with self.subTest(path=item.path):
                self.assert_preview_rejected("ownership collision", members=(*PREVIEW.members, item))

    def test_desktop_and_icon_paths_must_be_owned_by_different_channels(self):
        for index in (5, 6):
            members = tuple(STABLE.members[index] if i == index else item
                            for i, item in enumerate(PREVIEW.members))
            with self.subTest(path=members[index].path):
                self.assert_preview_rejected("ownership collision", members=members)

    def test_duplicate_malformed_and_alias_members_fail(self):
        self.assert_preview_rejected("Duplicate", members=(*PREVIEW.members, PREVIEW.members[0]))
        for path in ("usr//bin/symul-preview", "/usr/bin/symul-preview",
                     "usr/bin/../symul", "usr/bin/./symul", "usr/bin/symul-preview/",
                     "usr/bin/a:symlink", "usr/bin/symul\n", "usr/" + "x" * MAX_PATH):
            with self.subTest(path=path):
                self.assert_preview_rejected("Noncanonical", members=(*PREVIEW.members, Member(path)))
        for alias in (Member("usr/bin/symul-alt", kind="symlink"),
                      Member("usr/bin/symul-alt", kind="hardlink"),
                      Member("usr/bin/symul-alt"), Member("usr/bin/symul-alt", uid=1000),
                      Member("usr/bin/symul-alt", mode=0o4777)):
            with self.subTest(alias=alias):
                self.assert_preview_rejected("declared member|Unexpected channel members",
                                             members=(*PREVIEW.members, alias))

    def test_cross_channel_launch_and_search_fallback_fail(self):
        for changes in (
            {"launcher": STABLE.launcher}, {"executable": STABLE.executable},
            {"resources": STABLE.resources}, {"library_path": STABLE.library_path},
            {"preload": STABLE.preload}, {"executable": "symul-preview"},
            {"library_path": "/usr/lib"}, {"preload": "libcef.so"},
            {"library_path": PREVIEW.library_path + ":/usr/lib"},
        ):
            with self.subTest(changes=changes):
                self.assert_preview_rejected("Launcher", **changes)

    def test_desktop_exec_icon_and_takeover_fail(self):
        for key, value in (
            ("Exec", STABLE.launcher), ("Exec", "symul-preview %U"), ("Icon", "symul"),
            ("MimeType", "x-scheme-handler/https;"), ("DBusActivatable", "true"),
            ("Actions", "SetDefault;"), ("TryExec", PREVIEW.launcher),
        ):
            entry = tuple((k, v) for k, v in PREVIEW.desktop if k != key) + ((key, value),)
            with self.subTest(key=key, value=value):
                self.assert_preview_rejected("desktop entry or icon", desktop=entry)
        self.assert_preview_rejected("desktop entry or icon",
                                     desktop=(*PREVIEW.desktop, ("Icon", "symul-preview")))
        self.assert_preview_rejected("Unexpected channel members",
                                     members=PREVIEW.members[:-1] + (Member("usr/share/icons/symul-preview.png"),))

    def test_cross_channel_relationships_and_name_fail(self):
        self.assert_preview_rejected("Wrong channel package name", name=STABLE.name)
        for field in ("Provides", "Replaces", "Breaks", "Conflicts", "Depends"):
            with self.subTest(field=field):
                self.assert_preview_rejected("channel relationship", relationships=((field, STABLE.name),))


if __name__ == "__main__":
    unittest.main()
