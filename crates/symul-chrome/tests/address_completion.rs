use symul_chrome::address_completion::{
    AddressEdit, AddressEditKind, Selection, propose_inline_suffix,
};

fn edit<'a>(before: &'a str, after: &'a str) -> AddressEdit<'a> {
    AddressEdit {
        kind: AddressEditKind::KeyInsertion,
        before,
        after,
        previous_selection: Selection::caret(before.encode_utf16().count()),
        selection: Selection::caret(after.encode_utf16().count()),
        revision: 7,
    }
}

#[test]
fn proposes_only_the_literal_remainder_with_utf16_offsets() {
    let value = "a🪴bc";
    let offer = propose_inline_suffix(edit("a", "a🪴"), value).expect("local suffix");
    assert_eq!(offer.suffix(), "bc");
    assert_eq!(
        offer.selection(),
        Selection {
            anchor: 3,
            focus: 5
        }
    );
    let selection = offer.selection();
    assert!(offer.can_keep(7, value, selection));
}

#[test]
fn overwrite_delete_paste_and_composition_never_propose() {
    for kind in [
        AddressEditKind::Paste,
        AddressEditKind::Composition,
        AddressEditKind::Other,
    ] {
        assert!(
            propose_inline_suffix(
                AddressEdit {
                    kind,
                    ..edit("a", "ab")
                },
                "abc"
            )
            .is_none()
        );
    }
    for (before, after) in [("abcd", "ab"), ("ax", "ab"), ("ab", "ab"), ("", "")] {
        assert!(propose_inline_suffix(edit(before, after), "abc").is_none());
    }
    assert!(
        propose_inline_suffix(
            AddressEdit {
                previous_selection: Selection {
                    anchor: 0,
                    focus: 1
                },
                ..edit("a", "ab")
            },
            "abc",
        )
        .is_none()
    );
    assert!(
        propose_inline_suffix(
            AddressEdit {
                selection: Selection::caret(1),
                ..edit("a", "ab")
            },
            "abc",
        )
        .is_none()
    );
}

#[test]
fn no_suffix_for_ambiguous_or_unsafe_display_text() {
    for label in [
        "a",
        "Aardvark",
        "a\nlabel",
        "a\u{202e}site",
        "a\u{2067}site",
    ] {
        assert!(propose_inline_suffix(edit("", "a"), label).is_none());
    }
    let long = "a".repeat(2049);
    assert!(propose_inline_suffix(edit("", "a"), &long).is_none());
    assert!(propose_inline_suffix(edit("", " "), " local").is_none());
    assert!(
        propose_inline_suffix(
            AddressEdit {
                revision: 0,
                ..edit("", "a")
            },
            "ab"
        )
        .is_none()
    );
}

#[test]
fn explicit_keep_rechecks_context_value_and_suffix_selection() {
    let make = || propose_inline_suffix(edit("d", "de"), "demo").unwrap();
    for (revision, value, selection) in [
        (
            8,
            "demo",
            Selection {
                anchor: 2,
                focus: 4,
            },
        ),
        (
            7,
            "dent",
            Selection {
                anchor: 2,
                focus: 4,
            },
        ),
        (7, "demo", Selection::caret(4)),
    ] {
        assert!(!make().can_keep(revision, value, selection));
    }
    assert!(make().can_keep(
        7,
        "demo",
        Selection {
            anchor: 4,
            focus: 2
        }
    ));
}
