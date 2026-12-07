use std::io::{self, Read};

use symul_history_journal::{
    Error, Journal, MAX_BYTES, MAX_VISITS, Scope,
    read_snapshot::{ReadError, read_snapshot},
};

fn scope(byte: u8) -> Scope {
    Scope::new([byte; 16]).unwrap()
}

struct Fragmented<'a> {
    remaining: &'a [u8],
    chunk_size: usize,
    on_end: Option<io::ErrorKind>,
    end_calls: usize,
}

impl Read for Fragmented<'_> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        assert!(!output.is_empty());
        if self.remaining.is_empty() {
            self.end_calls += 1;
            return match self.on_end {
                None => Ok(0),
                Some(kind) => Err(io::Error::new(kind, "unreported synthetic source")),
            };
        }
        let count = self.remaining.len().min(output.len()).min(self.chunk_size);
        output[..count].copy_from_slice(&self.remaining[..count]);
        self.remaining = &self.remaining[count..];
        Ok(count)
    }
}

fn full_snapshot(owner: Scope) -> (String, Vec<u8>) {
    let label = "a".repeat(63);
    let site = format!("{label}.{label}.{label}.{}", "z".repeat(61));
    let mut journal = Journal::empty(owner);
    for _ in 0..MAX_VISITS {
        journal.append(owner, &site).unwrap();
    }
    let bytes = journal.encode(owner).unwrap();
    assert_eq!(bytes.len(), MAX_BYTES);
    (site, bytes)
}

#[test]
fn exact_capacity_in_short_reads_requires_the_overflow_probe_to_return_eof() {
    let owner = scope(1);
    let (site, bytes) = full_snapshot(owner);
    let mut source = Fragmented {
        remaining: &bytes,
        chunk_size: 17,
        on_end: None,
        end_calls: 0,
    };
    let snapshot = read_snapshot(owner, &mut source).unwrap();
    assert_eq!(source.end_calls, 1);
    assert!(source.remaining.is_empty());
    let rows = snapshot.visits(owner).unwrap();
    assert_eq!(rows.len(), MAX_VISITS);
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.site(), site.as_str());
        assert_eq!(row.id(), (index + 1) as u64);
    }
    assert_eq!(snapshot.visits(scope(2)).err(), Some(Error::WrongScope));
}

#[test]
fn one_overflow_byte_is_consumed_and_no_more() {
    let owner = scope(1);
    let (_, mut bytes) = full_snapshot(owner);
    bytes.extend_from_slice(&[11, 22, 33]);
    let mut source = Fragmented {
        remaining: &bytes,
        chunk_size: MAX_BYTES,
        on_end: None,
        end_calls: 0,
    };
    assert_eq!(
        read_snapshot(owner, &mut source).err(),
        Some(ReadError::TooLarge)
    );
    assert_eq!(source.remaining, &[22, 33]);
    assert_eq!(source.end_calls, 0);
}

#[test]
fn apparent_complete_bytes_are_rejected_if_the_next_read_fails() {
    let owner = scope(1);
    let mut journal = Journal::empty(owner);
    journal.append(owner, "notes.example").unwrap();
    let bytes = journal.encode(owner).unwrap();
    for kind in [io::ErrorKind::Interrupted, io::ErrorKind::UnexpectedEof] {
        let mut source = Fragmented {
            remaining: &bytes,
            chunk_size: 5,
            on_end: Some(kind),
            end_calls: 0,
        };
        assert_eq!(
            read_snapshot(owner, &mut source).err(),
            Some(ReadError::Io(kind))
        );
        assert_eq!(source.end_calls, 1);
        assert!(source.remaining.is_empty());
    }
}

#[test]
fn clean_no_bytes_wrong_scope_and_valid_empty_are_distinct() {
    let owner = scope(1);
    let bytes = Journal::empty(owner).encode(owner).unwrap();
    assert_eq!(
        read_snapshot(owner, io::empty()).err(),
        Some(ReadError::Codec(Error::InvalidBytes))
    );
    assert_eq!(
        read_snapshot(scope(2), bytes.as_slice()).err(),
        Some(ReadError::Codec(Error::WrongScope))
    );
    let result = read_snapshot(owner, bytes.as_slice()).unwrap();
    assert!(result.visits(owner).unwrap().is_empty());
}

#[test]
fn clean_eof_cannot_make_an_incomplete_or_trailing_snapshot_valid() {
    let owner = scope(1);
    let mut journal = Journal::empty(owner);
    journal.append(owner, "notes.example").unwrap();
    let mut bytes = journal.encode(owner).unwrap();
    assert_eq!(
        read_snapshot(owner, &bytes[..bytes.len() - 1]).err(),
        Some(ReadError::Codec(Error::InvalidBytes))
    );
    bytes.push(0);
    assert_eq!(
        read_snapshot(owner, bytes.as_slice()).err(),
        Some(ReadError::Codec(Error::InvalidBytes))
    );
}

#[test]
fn invalid_read_count_is_rejected_without_indexing_reported_bytes() {
    struct InvalidCount;

    impl Read for InvalidCount {
        fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
            Ok(output.len() + 1)
        }
    }

    assert_eq!(
        read_snapshot(scope(1), InvalidCount).err(),
        Some(ReadError::Io(io::ErrorKind::InvalidData))
    );
}
