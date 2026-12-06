//! Standalone storage for Symul-owned bookmarks in an explicitly supplied directory.
//!
//! Opening only reads: no directory creation, migration, repair, profile discovery,
//! URL parsing, or network access. See the crate README for the filesystem contract.

use std::{
    collections::BTreeMap,
    fmt,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt as _;

use serde::{Deserialize, Serialize};
use symul_library_model::bookmark_tree::{
    BookmarkId, BookmarkTree, Entry, EntryId, FolderId, InvalidTree,
};

#[cfg(target_os = "linux")]
pub mod linux_read;

pub const FORMAT_VERSION: u64 = 1;
pub const DATA_FILE: &str = "bookmarks.json";
/// Exclusive staging name. A leftover file blocks saving rather than being removed.
pub const STAGING_FILE: &str = ".bookmarks.pending";
pub const MAX_FILE_BYTES: usize = 1_048_576;
pub const MAX_TEXT_BYTES: usize = 16_384;

/// IDs for folders and links have separate namespaces, as in the shared model.
/// URLs are bounded opaque UTF-8 strings: this store neither normalizes nor opens them.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Record {
    Folder {
        id: u64,
        parent: Option<u64>,
        order: u32,
        title: String,
    },
    Link {
        id: u64,
        parent: Option<u64>,
        order: u32,
        title: String,
        url: String,
    },
}

impl Record {
    fn placement(&self) -> Entry {
        match self {
            Self::Folder {
                id, parent, order, ..
            } => Entry {
                id: EntryId::Folder(FolderId(*id)),
                parent: parent.map(FolderId),
                order: *order,
            },
            Self::Link {
                id, parent, order, ..
            } => Entry {
                id: EntryId::Bookmark(BookmarkId(*id)),
                parent: parent.map(FolderId),
                order: *order,
            },
        }
    }

    fn validate_text(&self) -> Result<(), Error> {
        let (title, url) = match self {
            Self::Folder { title, .. } => (title, None),
            Self::Link { title, url, .. } => (title, Some(url)),
        };
        if title.len() > MAX_TEXT_BYTES {
            return Err(Error::InvalidData("title exceeds the byte limit"));
        }
        if let Some(url) = url
            && (url.is_empty() || url.len() > MAX_TEXT_BYTES)
        {
            return Err(Error::InvalidData("URL is empty or exceeds the byte limit"));
        }
        Ok(())
    }
}

/// A validated whole-tree snapshot in parent-first, mixed sibling order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Snapshot {
    records: Vec<Record>,
}

impl Snapshot {
    pub fn new(records: Vec<Record>) -> Result<Self, Error> {
        let placements: Vec<_> = records.iter().map(Record::placement).collect();
        let tree = BookmarkTree::project(&placements).map_err(Error::InvalidTree)?;
        for record in &records {
            record.validate_text()?;
        }
        let mut by_id: BTreeMap<_, _> = records
            .into_iter()
            .map(|record| (record.placement().id, record))
            .collect();
        let records = tree
            .rows()
            .iter()
            .map(|row| by_id.remove(&row.id).expect("validated tree record"))
            .collect();
        Ok(Self { records })
    }

    pub fn records(&self) -> &[Record] {
        &self.records
    }
}

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    Json(serde_json::Error),
    UnsupportedVersion(u64),
    InvalidData(&'static str),
    InvalidTree(InvalidTree),
    /// The data no longer matches this handle's last successful open/save.
    ChangedOnDisk,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "bookmark store I/O: {error}"),
            Self::Json(error) => write!(f, "invalid bookmark JSON: {error}"),
            Self::UnsupportedVersion(version) => {
                write!(f, "unsupported bookmark version {version}")
            }
            Self::InvalidData(reason) => write!(f, "invalid bookmark data: {reason}"),
            Self::InvalidTree(reason) => write!(f, "invalid bookmark tree: {reason:?}"),
            Self::ChangedOnDisk => {
                f.write_str("bookmark data changed on disk; reopen before saving")
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Json(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

#[derive(Deserialize)]
struct Version {
    version: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u64,
    records: Vec<Record>,
}

/// A handle to one explicitly supplied, existing directory, not a browser profile.
/// Saving commits a whole snapshot; failure leaves the handle's snapshot unchanged.
pub struct Store {
    directory: PathBuf,
    snapshot: Snapshot,
    committed: Option<Vec<u8>>,
}

impl Store {
    pub fn open(directory: impl AsRef<Path>) -> Result<Self, Error> {
        // Resolve relative paths once, so a later working-directory change cannot
        // redirect a save. The caller must own/trust this directory (see README).
        let directory = fs::canonicalize(directory)?;
        if !fs::metadata(&directory)?.is_dir() {
            return Err(Error::InvalidData("store location is not a directory"));
        }
        let committed = read_data(&directory.join(DATA_FILE))?;
        let snapshot = match &committed {
            Some(bytes) => decode(bytes)?,
            None => Snapshot::default(),
        };
        Ok(Self {
            directory,
            snapshot,
            committed,
        })
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    pub fn save(&mut self, snapshot: Snapshot) -> Result<(), Error> {
        self.save_with(snapshot, |file, bytes| file.write_all(bytes))
    }

    fn save_with(
        &mut self,
        snapshot: Snapshot,
        write: impl FnOnce(&mut File, &[u8]) -> io::Result<()>,
    ) -> Result<(), Error> {
        let mut bytes = serde_json::to_vec_pretty(&Document {
            version: FORMAT_VERSION,
            records: snapshot.records.clone(),
        })?;
        bytes.push(b'\n');
        if bytes.len() > MAX_FILE_BYTES {
            return Err(Error::InvalidData(
                "encoded document exceeds the byte limit",
            ));
        }
        let destination = self.directory.join(DATA_FILE);
        let mut pending = Pending::create(self.directory.join(STAGING_FILE))?;
        self.check_current(&destination)?;
        let file = pending.file.as_mut().expect("open staging file");
        write(file, &bytes)?;
        file.sync_all()?;
        // Close before renaming for platforms that restrict open-file replacement.
        drop(pending.file.take());
        self.check_current(&destination)?;
        fs::rename(&pending.path, &destination)?;
        pending.remove_on_drop = false;
        // Rename is the commit point. No fallible operations follow it.
        self.committed = Some(bytes);
        self.snapshot = snapshot;
        Ok(())
    }

    fn check_current(&self, destination: &Path) -> Result<(), Error> {
        let current = read_data(destination)?;
        if let Some(bytes) = &current {
            // Unsupported, malformed, or structurally invalid data must never
            // be treated as an empty store or silently replaced.
            decode(bytes)?;
        }
        if current != self.committed {
            return Err(Error::ChangedOnDisk);
        }
        Ok(())
    }
}

fn decode(bytes: &[u8]) -> Result<Snapshot, Error> {
    let version: Version = serde_json::from_slice(bytes)?;
    if version.version != FORMAT_VERSION {
        return Err(Error::UnsupportedVersion(version.version));
    }
    let document: Document = serde_json::from_slice(bytes)?;
    Snapshot::new(document.records)
}

fn read_data(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if !metadata.file_type().is_file() {
        return Err(Error::InvalidData("data path is not a regular file"));
    }
    read_bounded(File::open(path)?).map(Some)
}

fn read_bounded(reader: impl Read) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    reader
        .take((MAX_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(Error::InvalidData("document exceeds the byte limit"));
    }
    Ok(bytes)
}

struct Pending {
    path: PathBuf,
    file: Option<File>,
    remove_on_drop: bool,
}

impl Pending {
    fn create(path: PathBuf) -> io::Result<Self> {
        // create_new also rejects symlinks and stale staging files. A failed
        // create never constructs this guard, so it cannot delete another file.
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        // The pending file becomes the committed file on rename. Set the
        // creation mode here, before bookmark data is written.
        #[cfg(unix)]
        options.mode(0o600);
        let file = options.open(&path)?;
        Ok(Self {
            path,
            file: Some(file),
            remove_on_drop: true,
        })
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        drop(self.file.take());
        // Never remove a subsequent writer's staging file after our rename.
        // Cleanup failure leaves a blocker, never a replacement document.
        if self.remove_on_drop {
            let _ = fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_write_failure_preserves_last_committed_bytes_and_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = Store::open(directory.path()).unwrap();
        let first = Snapshot::new(vec![Record::Link {
            id: 1,
            parent: None,
            order: 0,
            title: "First".into(),
            url: "https://first.example.test/exact?q=1#part".into(),
        }])
        .unwrap();
        store.save(first.clone()).unwrap();
        let before = fs::read(directory.path().join(DATA_FILE)).unwrap();
        let error = store
            .save_with(Snapshot::default(), |file, bytes| {
                file.write_all(&bytes[..bytes.len() / 2])?;
                Err(io::Error::other(
                    "injected failure after partial staging write",
                ))
            })
            .unwrap_err();
        assert!(matches!(error, Error::Io(_)));
        assert_eq!(fs::read(directory.path().join(DATA_FILE)).unwrap(), before);
        assert_eq!(store.snapshot(), &first);
        assert_eq!(Store::open(directory.path()).unwrap().snapshot(), &first);
        assert!(!directory.path().join(STAGING_FILE).exists());
        store.save(Snapshot::default()).unwrap();
        assert!(
            Store::open(directory.path())
                .unwrap()
                .snapshot()
                .records()
                .is_empty()
        );
    }
}
