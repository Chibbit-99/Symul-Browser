//! Portable host-only visit journal. Callers supply a scope and bytes; this
//! crate never examines a browser profile, a URL, a clock, or the filesystem.
//! Scope equality is not authorization, and even host names can be sensitive.

#![forbid(unsafe_code)]

pub mod read_snapshot;
pub mod search;

const MAGIC: &[u8; 8] = b"SYMHST\x01\0";
const HEADER_BYTES: usize = 8 + 16 + 8 + 2;
pub const MAX_VISITS: usize = 64;
pub const MAX_SITE_BYTES: usize = 253;
pub const MAX_BYTES: usize = HEADER_BYTES + MAX_VISITS * (8 + 1 + MAX_SITE_BYTES);

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Scope([u8; 16]);

impl Scope {
    pub fn new(bytes: [u8; 16]) -> Option<Self> {
        (bytes != [0; 16]).then_some(Self(bytes))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    WrongScope,
    InvalidBytes,
    InvalidSite,
    Full,
    IdExhausted,
}

pub struct Visit {
    id: u64,
    site: String,
}

impl Visit {
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn site(&self) -> &str {
        &self.site
    }
}

pub struct Journal {
    scope: Scope,
    high_water: u64,
    visits: Vec<Visit>,
}

impl Journal {
    pub fn empty(scope: Scope) -> Self {
        Self {
            scope,
            high_water: 0,
            visits: Vec::new(),
        }
    }

    fn check_scope(&self, scope: Scope) -> Result<(), Error> {
        if self.scope == scope {
            Ok(())
        } else {
            Err(Error::WrongScope)
        }
    }

    /// Returns the exact scoped visits in record order, oldest first.
    pub fn visits(&self, scope: Scope) -> Result<&[Visit], Error> {
        self.check_scope(scope)?;
        Ok(&self.visits)
    }

    /// Appends one canonical ASCII DNS host. No trimming, URL parsing,
    /// conversion, or silent eviction. The new identifier survives encoding.
    pub fn append(&mut self, scope: Scope, site: &str) -> Result<u64, Error> {
        self.check_scope(scope)?;
        if !canonical_site(site) {
            return Err(Error::InvalidSite);
        }
        if self.visits.len() == MAX_VISITS {
            return Err(Error::Full);
        }
        let id = self.high_water.checked_add(1).ok_or(Error::IdExhausted)?;
        self.visits.push(Visit {
            id,
            site: site.to_owned(),
        });
        self.high_water = id;
        Ok(id)
    }

    /// Removes only this exact identifier if present. The high-water mark
    /// prevents an old ID from selecting a later append in this snapshot lineage.
    pub fn remove(&mut self, scope: Scope, id: u64) -> Result<bool, Error> {
        self.check_scope(scope)?;
        let Ok(index) = self.visits.binary_search_by_key(&id, Visit::id) else {
            return Ok(false);
        };
        self.visits.remove(index);
        Ok(true)
    }

    /// Clears the current snapshot, not other copies or retained bytes.
    pub fn clear(&mut self, scope: Scope) -> Result<(), Error> {
        self.check_scope(scope)?;
        self.visits.clear();
        Ok(())
    }

    /// Fixed framing: magic/version, scope, LE high-water ID, LE row count,
    /// then rows of LE ID, one-byte host length and canonical ASCII host.
    pub fn encode(&self, scope: Scope) -> Result<Vec<u8>, Error> {
        self.check_scope(scope)?;
        let size = HEADER_BYTES
            + self
                .visits
                .iter()
                .map(|row| 9 + row.site.len())
                .sum::<usize>();
        let mut bytes = Vec::with_capacity(size);
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&scope.0);
        bytes.extend_from_slice(&self.high_water.to_le_bytes());
        bytes.extend_from_slice(&(self.visits.len() as u16).to_le_bytes());
        for row in &self.visits {
            bytes.extend_from_slice(&row.id.to_le_bytes());
            bytes.push(row.site.len() as u8);
            bytes.extend_from_slice(row.site.as_bytes());
        }
        Ok(bytes)
    }

    /// Expects one complete bounded snapshot. Rejects malformed bytes, foreign
    /// scopes, unknown versions and unconsumed bytes without exposing content.
    pub fn decode(scope: Scope, mut bytes: &[u8]) -> Result<Self, Error> {
        if !(HEADER_BYTES..=MAX_BYTES).contains(&bytes.len()) || take(&mut bytes, 8)? != MAGIC {
            return Err(Error::InvalidBytes);
        }
        let encoded_scope = take(&mut bytes, 16)?;
        if encoded_scope == [0; 16].as_slice() {
            return Err(Error::InvalidBytes);
        }
        if encoded_scope != scope.0.as_slice() {
            return Err(Error::WrongScope);
        }
        let high_water = read_id(&mut bytes)?;
        let count = take(&mut bytes, 2)?;
        let count = usize::from(u16::from_le_bytes([count[0], count[1]]));
        if count > MAX_VISITS || count as u64 > high_water {
            return Err(Error::InvalidBytes);
        }

        let mut visits = Vec::with_capacity(count);
        let mut previous_id = 0;
        for _ in 0..count {
            let id = read_id(&mut bytes)?;
            if id <= previous_id || id > high_water {
                return Err(Error::InvalidBytes);
            }
            let length = usize::from(take(&mut bytes, 1)?[0]);
            if !(1..=MAX_SITE_BYTES).contains(&length) {
                return Err(Error::InvalidBytes);
            }
            let site =
                std::str::from_utf8(take(&mut bytes, length)?).map_err(|_| Error::InvalidBytes)?;
            if !canonical_site(site) {
                return Err(Error::InvalidBytes);
            }
            visits.push(Visit {
                id,
                site: site.to_owned(),
            });
            previous_id = id;
        }
        if !bytes.is_empty() {
            return Err(Error::InvalidBytes);
        }
        Ok(Self {
            scope,
            high_water,
            visits,
        })
    }
}

fn take<'a>(bytes: &mut &'a [u8], length: usize) -> Result<&'a [u8], Error> {
    let remaining = *bytes;
    let (head, tail) = remaining
        .split_at_checked(length)
        .ok_or(Error::InvalidBytes)?;
    *bytes = tail;
    Ok(head)
}

fn read_id(bytes: &mut &[u8]) -> Result<u64, Error> {
    let value = take(bytes, 8)?
        .try_into()
        .map_err(|_| Error::InvalidBytes)?;
    Ok(u64::from_le_bytes(value))
}

fn canonical_site(site: &str) -> bool {
    if site.len() > MAX_SITE_BYTES {
        return false;
    }
    let Some((_, last)) = site.rsplit_once('.') else {
        return false;
    };
    last.bytes().any(|byte| byte.is_ascii_lowercase())
        && site.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        })
}
