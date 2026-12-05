#!/usr/bin/python3 -I
"""Synthetic notice coverage fixture; no Cargo graph or real license inputs.

The independent expected set below describes invented components and notice
bytes. It is not a product validator, an SBOM, a policy approval, or a claim
about what is linked, built, or shipped in Symul. Do not reuse these labels.
"""

from dataclasses import dataclass, replace
import hashlib
import unittest


Identity = tuple[str, str, str]
REGISTRY = "registry+https://example.invalid/synthetic-index"
FRONTEND = ("fixture-frontend", "1.0.0", REGISTRY)
BUILDER = ("fixture-frontend", "2.0.0", REGISTRY)
SHARED = ("fixture-shared", "3.1.0", REGISTRY)
DEVELOPER = ("fixture-dev", "0.1.0", "path+fixture://dev-only")
GENERATED = ("fixture-generator", "1.2.0", REGISTRY)
MAX_ROWS, MAX_BODY = 16, 4096


@dataclass(frozen=True)
class Component:
    component: Identity
    roles: tuple[str, ...]
    delivered: bool


@dataclass(frozen=True)
class Notice:
    component: Identity
    label: str
    body: bytes


# Fixed review-side expectations, deliberately independent of candidate input.
# A build-only row need not be shipped. The generator below is different:
# its invented output reaches the payload by an explicit fixture decision.
EXPECTED = {
    FRONTEND: (frozenset({"normal"}), True, ("fixture-a", "8c5fbc58629d4fa11d74ca009ea398ecfbe6d88c1f538e96e0bd094bfbbec804")),
    BUILDER: (frozenset({"build"}), False, None),
    SHARED: (frozenset({"normal", "build"}), True, ("fixture-b", "40e665eca40607c3e77047d85d42149da5769616eb587401421bc0236ce96010")),
    DEVELOPER: (frozenset({"dev-only"}), False, None),
    GENERATED: (frozenset({"build"}), True, ("fixture-c", "d8e9211abe8ed3217cb98a067faecf17c71ab874fff641769d41b620834fd08b")),
}


def check_fake_inventory(components, notices):
    if any(len(rows) > MAX_ROWS for rows in (components, notices)):
        raise ValueError("synthetic inventory exceeds its row bound")
    remaining = set(EXPECTED)
    for row in components:
        if row.component not in remaining:
            raise ValueError("unknown or duplicate component identity")
        remaining.remove(row.component)
        roles, delivered, _ = EXPECTED[row.component]
        if frozenset(row.roles) != roles or len(row.roles) != len(roles):
            raise ValueError("component role mismatch")
        if row.delivered is not delivered:
            raise ValueError("delivery status mismatch")
    if remaining:
        raise ValueError("missing component identity")

    needed = {key: value for key, (_, _, value) in EXPECTED.items() if value is not None}
    for row in notices:
        if row.component not in needed:
            raise ValueError("notice has an unexpected or duplicate identity")
        label, digest = needed.pop(row.component)
        if row.label != label:
            raise ValueError("notice label differs from the fixed review")
        if not isinstance(row.body, bytes) or not 0 < len(row.body) <= MAX_BODY:
            raise ValueError("invalid synthetic notice bytes or size")
        if hashlib.sha256(row.body).hexdigest() != digest:
            raise ValueError("notice byte hash differs from the fixed review")
    if needed:
        raise ValueError("missing delivered-component notice")


COMPONENTS = [Component(FRONTEND, ("normal",), True), Component(BUILDER, ("build",), False),
              Component(SHARED, ("normal", "build"), True),
              Component(DEVELOPER, ("dev-only",), False),
              Component(GENERATED, ("build",), True)]
NOTICES = [Notice(FRONTEND, "fixture-a", b"FIXTURE ONLY: frontend v1 attribution.\n"),
           Notice(SHARED, "fixture-b", b"FIXTURE ONLY: shared contribution.\n"),
           Notice(GENERATED, "fixture-c", b"FIXTURE ONLY: generated content attribution.\n")]


class SyntheticInventoryTest(unittest.TestCase):
    def test_exact_coverage_accepts_role_and_order_permutations(self):
        check_fake_inventory([replace(row, roles=row.roles[::-1]) for row in COMPONENTS[::-1]],
                             NOTICES[::-1])

    def test_exact_component_identity_cannot_be_omitted_duplicated_or_substituted(self):
        for label, rows, error in (
            ("missing", COMPONENTS[:-1], "missing component"),
            ("duplicate", COMPONENTS + [COMPONENTS[0]], "duplicate component"),
            ("other version",
             [replace(COMPONENTS[0], component=(FRONTEND[0], "3.0.0", REGISTRY)), *COMPONENTS[1:]],
             "component identity"),
            ("other source", [replace(COMPONENTS[0], component=(*FRONTEND[:2], "fixture+other")),
                              *COMPONENTS[1:]], "component identity"),
        ):
            with self.subTest(label=label), self.assertRaisesRegex(ValueError, error):
                check_fake_inventory(rows, NOTICES)

    def test_scope_neither_conflates_normal_build_and_dev_nor_duplicates_roles(self):
        for index, roles in ((1, ("normal",)), (2, ("normal",)),
                             (2, ("normal", "normal", "build")), (3, ("build",))):
            changed = COMPONENTS.copy()
            changed[index] = replace(changed[index], roles=roles)
            with self.subTest(index=index, roles=roles), self.assertRaisesRegex(ValueError, "role mismatch"):
                check_fake_inventory(changed, NOTICES)

    def test_delivery_is_explicit_not_inferred_from_role(self):
        for index, shipped in ((1, True), (3, True), (4, False), (0, 1)):
            changed = COMPONENTS.copy()
            changed[index] = replace(changed[index], delivered=shipped)
            with self.subTest(index=index), self.assertRaisesRegex(ValueError, "delivery status"):
                check_fake_inventory(changed, NOTICES)

    def test_missing_normal_or_delivered_build_output_notice_fails(self):
        for index in (0, 2):
            with self.subTest(index=index), self.assertRaisesRegex(ValueError, "missing delivered-component"):
                check_fake_inventory(COMPONENTS, NOTICES[:index] + NOTICES[index + 1:])

    def test_extra_wrong_version_dev_and_duplicate_notices_fail(self):
        for row in (replace(NOTICES[0], component=BUILDER),
                    replace(NOTICES[0], component=DEVELOPER), NOTICES[0]):
            with self.subTest(row=row), self.assertRaisesRegex(ValueError, "unexpected or duplicate identity"):
                check_fake_inventory(COMPONENTS, NOTICES + [row])

    def test_notice_label_and_bytes_are_independent_checks(self):
        first = NOTICES[0]
        for row, error in ((replace(first, label="fixture-b"), "label differs"),
                           (replace(first, body=first.body.replace(b"v1", b"v2")), "byte hash differs"),
                           (replace(first, body=b"x" * (MAX_BODY + 1)), "invalid synthetic notice")):
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                check_fake_inventory(COMPONENTS, [row, *NOTICES[1:]])

    def test_rejects_out_of_fixture_row_counts(self):
        with self.assertRaisesRegex(ValueError, "row bound"):
            check_fake_inventory(COMPONENTS * 4, NOTICES)


if __name__ == "__main__":
    unittest.main()
