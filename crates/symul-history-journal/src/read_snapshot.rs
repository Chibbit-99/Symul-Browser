//! Bounded, read-only intake for an explicitly supplied history snapshot.
//! This module never opens files or authorizes a profile.

use std::io::{self, Read};

use crate::{Error, Journal, MAX_BYTES, Scope, Visit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadError {
    TooLarge,
    Io(io::ErrorKind),
    Codec(Error),
}

/// A complete, decoded snapshot without a mutation or encoding interface.
pub struct Snapshot(Journal);

impl Snapshot {
    /// Returns scoped host-and-order records, oldest first.
    pub fn visits(&self, scope: Scope) -> Result<&[Visit], Error> {
        self.0.visits(scope)
    }
}

/// Reads one explicitly supplied finite source through clean EOF, or rejects
/// it. At most `MAX_BYTES + 1` bytes are read from this interface, including the
/// overflow probe. The caller supplies a source that returns promptly and signals EOF
/// with zero. Every I/O error (including Interrupted) stops without a retry;
/// only its kind is retained. Scope equality is not authorization.
pub fn read_snapshot(scope: Scope, mut input: impl Read) -> Result<Snapshot, ReadError> {
    let mut bytes = [0; MAX_BYTES + 1];
    let mut used = 0;
    loop {
        let remaining = &mut bytes[used..];
        let count = match input.read(remaining) {
            Ok(count) => count,
            Err(error) => return Err(ReadError::Io(error.kind())),
        };
        if count == 0 {
            return Journal::decode(scope, &bytes[..used])
                .map(Snapshot)
                .map_err(ReadError::Codec);
        }
        if count > remaining.len() {
            return Err(ReadError::Io(io::ErrorKind::InvalidData));
        }
        used += count;
        if used > MAX_BYTES {
            return Err(ReadError::TooLarge);
        }
    }
}
