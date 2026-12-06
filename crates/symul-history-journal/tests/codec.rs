use symul_history_journal::{Error, Journal, MAX_BYTES, MAX_SITE_BYTES, MAX_VISITS, Scope};

fn scope(byte: u8) -> Scope {
    Scope::new([byte; 16]).unwrap()
}

fn visits(journal: &Journal, scope: Scope) -> Vec<(u64, &str)> {
    journal
        .visits(scope)
        .unwrap()
        .iter()
        .map(|row| (row.id(), row.site()))
        .collect()
}

#[test]
fn canonical_round_trip_preserves_only_host_and_ordinal() {
    let work = scope(1);
    let mut state = Journal::empty(work);
    assert_eq!(state.append(work, "notes.example"), Ok(1));
    assert_eq!(state.append(work, "review-2.example"), Ok(2));
    assert_eq!(state.append(work, "notes.example"), Ok(3));
    let bytes = state.encode(work).unwrap();
    let mut expected = b"SYMHST\x01\0".to_vec();
    expected.extend_from_slice(&[1; 16]);
    expected.extend_from_slice(&3_u64.to_le_bytes());
    expected.extend_from_slice(&3_u16.to_le_bytes());
    for (id, host) in [
        (1_u64, "notes.example"),
        (2, "review-2.example"),
        (3, "notes.example"),
    ] {
        expected.extend_from_slice(&id.to_le_bytes());
        expected.push(host.len() as u8);
        expected.extend_from_slice(host.as_bytes());
    }
    assert_eq!(bytes, expected);
    let reopened = Journal::decode(work, &bytes).unwrap();
    assert_eq!(visits(&reopened, work), visits(&state, work));
    assert_eq!(reopened.encode(work).unwrap(), bytes);
}

#[test]
fn foreign_scope_cannot_read_change_or_encode_the_journal() {
    let left = scope(1);
    let right = scope(2);
    assert!(Scope::new([0; 16]).is_none());
    let mut state = Journal::empty(left);
    state.append(left, "notes.example").unwrap();
    let original = state.encode(left).unwrap();
    assert_eq!(
        Journal::decode(right, &original).err(),
        Some(Error::WrongScope)
    );
    assert_eq!(state.visits(right).err(), Some(Error::WrongScope));
    assert_eq!(state.encode(right).err(), Some(Error::WrongScope));
    assert_eq!(
        state.append(right, "foreign.example"),
        Err(Error::WrongScope)
    );
    assert_eq!(state.remove(right, 1), Err(Error::WrongScope));
    assert_eq!(state.clear(right), Err(Error::WrongScope));
    assert_eq!(state.encode(left).unwrap(), original);
    assert!(visits(&Journal::empty(right), right).is_empty());
}

#[test]
fn exact_remove_and_clear_round_trip_without_reusing_old_ids() {
    let work = scope(1);
    let mut state = Journal::empty(work);
    state.append(work, "first.example").unwrap();
    state.append(work, "second.example").unwrap();
    assert!(!state.remove(work, 8).unwrap());
    assert!(state.remove(work, 2).unwrap());
    assert!(!state.remove(work, 2).unwrap());
    let bytes = state.encode(work).unwrap();
    assert!(
        !bytes
            .windows(b"second.example".len())
            .any(|part| part == b"second.example")
    );
    let mut reopened = Journal::decode(work, &bytes).unwrap();
    assert_eq!(visits(&reopened, work), [(1, "first.example")]);
    assert_eq!(reopened.append(work, "third.example"), Ok(3));
    reopened.clear(work).unwrap();
    let clean = reopened.encode(work).unwrap();
    assert_eq!(clean.len(), 34);
    let mut reopened = Journal::decode(work, &clean).unwrap();
    assert!(visits(&reopened, work).is_empty());
    assert_eq!(reopened.append(work, "fourth.example"), Ok(4));
    assert!(!reopened.remove(work, 3).unwrap());
    assert_eq!(visits(&reopened, work), [(4, "fourth.example")]);
}

#[test]
fn strict_host_only_input_and_exact_capacity() {
    let work = scope(1);
    let mut state = Journal::empty(work);
    for invalid in [
        "",
        "https://notes.example/private?q=test#secret",
        "user@notes.example",
        "notes.example:443",
        "notes.example/path",
        "notes.example?query",
        "notes.example#fragment",
        " Notes.example",
        "Notes.example",
        "notes.example.",
        "-notes.example",
        "notes-.example",
        "notes..example",
        "notes.example\n",
        "notes_example.test",
        "nōtes.example",
        "127.0.0.1",
        "::1",
        "localhost",
    ] {
        assert_eq!(state.append(work, invalid), Err(Error::InvalidSite));
    }
    let max_label = "a".repeat(63);
    let too_long_label = format!("{max_label}b.example");
    assert_eq!(state.append(work, &too_long_label), Err(Error::InvalidSite));
    let max = format!("{max_label}.{max_label}.{max_label}.{}", "z".repeat(61));
    assert_eq!(max.len(), MAX_SITE_BYTES);
    assert_eq!(
        state.append(work, &(max.clone() + "x")),
        Err(Error::InvalidSite)
    );
    for expected in 1..=MAX_VISITS as u64 {
        assert_eq!(state.append(work, &max), Ok(expected));
    }
    let bytes = state.encode(work).unwrap();
    assert_eq!(bytes.len(), MAX_BYTES);
    assert_eq!(state.append(work, "another.example"), Err(Error::Full));
    assert_eq!(state.encode(work).unwrap(), bytes);
    assert_eq!(
        Journal::decode(work, &bytes)
            .unwrap()
            .visits(work)
            .unwrap()
            .len(),
        MAX_VISITS
    );
}

#[test]
fn malformed_bytes_never_decode_as_empty_or_partial() {
    let work = scope(1);
    let mut state = Journal::empty(work);
    state.append(work, "one.example").unwrap();
    state.append(work, "two.example").unwrap();
    let valid = state.encode(work).unwrap();
    for prefix in 0..valid.len() {
        assert_eq!(
            Journal::decode(work, &valid[..prefix]).err(),
            Some(Error::InvalidBytes)
        );
    }
    for (offset, replacement) in [
        (6, 2),    // unknown version
        (24, 0),   // high-water lower than row count
        (32, 65),  // too many rows
        (34, 0),   // zero ID
        (42, 0),   // empty site length
        (42, 254), // overlong site length
        (43, b'/'),
        (43, 0xff),
        (54, 1), // duplicate ID: header + row 1 (8 + 1 + 11)
        (54, 3), // ID beyond high water
    ] {
        let mut invalid = valid.clone();
        invalid[offset] = replacement;
        assert_eq!(
            Journal::decode(work, &invalid).err(),
            Some(Error::InvalidBytes)
        );
    }
    let mut zero_scope = valid.clone();
    zero_scope[8..24].fill(0);
    assert_eq!(
        Journal::decode(work, &zero_scope).err(),
        Some(Error::InvalidBytes)
    );
    let mut extra = valid;
    extra.push(0);
    assert_eq!(
        Journal::decode(work, &extra).err(),
        Some(Error::InvalidBytes)
    );
    assert_eq!(
        Journal::decode(work, &vec![0; MAX_BYTES + 1]).err(),
        Some(Error::InvalidBytes)
    );
}

#[test]
fn high_water_exhaustion_cannot_wrap_after_clear() {
    let work = scope(1);
    let mut bytes = Journal::empty(work).encode(work).unwrap();
    bytes[24..32].copy_from_slice(&u64::MAX.to_le_bytes());
    let mut state = Journal::decode(work, &bytes).unwrap();
    assert_eq!(
        state.append(work, "no-wrap.example"),
        Err(Error::IdExhausted)
    );
    state.clear(work).unwrap();
    assert_eq!(state.encode(work).unwrap(), bytes);
}
