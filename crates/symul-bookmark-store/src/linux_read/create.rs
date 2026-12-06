//! First-write-only initialization using the verified Linux directory descriptor.
use super::{OwnedBookmarkDirectory, verify_file, verify_same_file};
use crate::{DATA_FILE, Error, FORMAT_VERSION, MAX_FILE_BYTES, Record, STAGING_FILE, Snapshot};
use rustix::{
    fs::{
        AtFlags, Mode, OFlags, RenameFlags, fchmod, fstat, fsync, openat, renameat_with, statat,
        unlinkat,
    },
    io::Errno,
};
use serde::Serialize;
use std::{
    fs::File,
    io::{self, Write},
    path::Path,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CreateOutcome {
    /// The file and parent directory both successfully synchronized.
    CreatedAndSynced,
    /// The file was published; directory synchronization was not confirmed.
    CreatedDirectorySyncUnconfirmed,
}

/// Separate capability for explicitly authorized first creation. This does not
/// retain a lexical path, discover profiles, overwrite, repair, or add to an
/// existing store. The caller must trust processes acting as the same UID.
pub struct FirstBookmarkWriter(OwnedBookmarkDirectory);

impl FirstBookmarkWriter {
    pub fn open(path: &Path) -> Result<Self, Error> {
        Self::from_confirmed_selection(OwnedBookmarkDirectory::open(path)?)
    }

    /// Consume the existing directory descriptor after a separate explicit
    /// write opt-in. This does not reopen a possibly replaced pathname.
    /// The caller must establish consent; a read-only preview is not consent.
    pub fn from_confirmed_selection(directory: OwnedBookmarkDirectory) -> Result<Self, Error> {
        let writer = Self(directory);
        writer.verify_writable()?;
        Ok(writer)
    }

    /// Publish a validated snapshot only if the canonical filename is absent.
    /// A pre-existing staging name always blocks the operation.
    pub fn create(&self, snapshot: &Snapshot) -> Result<CreateOutcome, Error> {
        self.verify_writable()?;
        let directory = &self.0.directory;
        match self.0.data_stat() {
            Ok(_) => return Err(Error::ChangedOnDisk),
            Err(Errno::NOENT) => {}
            Err(error) => return Err(io::Error::from(error).into()),
        }

        #[derive(Serialize)]
        struct Document<'a> {
            version: u64,
            records: &'a [Record],
        }

        let mut bytes = BoundedBytes::default();
        serde_json::to_writer_pretty(
            &mut bytes,
            &Document {
                version: FORMAT_VERSION,
                records: snapshot.records(),
            },
        )?;
        bytes.write_all(b"\n")?;
        let permissions = Mode::RUSR | Mode::WUSR;
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = openat(directory, STAGING_FILE, flags, permissions).map_err(io::Error::from)?;
        let mut pending = Pending {
            directory,
            file: File::from(fd),
            renamed: false,
        };

        // Open starts no more permissive than 0600, and still works under
        // a restrictive umask. Use descriptor-based chmod for exactly 0600.
        fchmod(&pending.file, permissions).map_err(io::Error::from)?;
        pending.file.write_all(&bytes.0)?;
        pending.file.sync_all()?;
        self.verify_writable()?;
        let staged = fstat(&pending.file).map_err(io::Error::from)?;
        let named =
            statat(directory, STAGING_FILE, AtFlags::SYMLINK_NOFOLLOW).map_err(io::Error::from)?;
        verify_file(&staged, self.0.uid)?;
        verify_file(&named, self.0.uid)?;
        verify_same_file(&staged, &named)?;
        // Atomically refuse all existing final entries, including malformed
        // stores and dangling symlinks. There is no fallback rename path.
        match renameat_with(
            directory,
            STAGING_FILE,
            directory,
            DATA_FILE,
            RenameFlags::NOREPLACE,
        ) {
            Ok(()) => {}
            Err(Errno::EXIST) => return Err(Error::ChangedOnDisk),
            Err(error) => return Err(io::Error::from(error).into()),
        }
        pending.renamed = true;

        // After the commit point failure to sync is expressly not "no write".
        Ok(if fsync(directory).is_ok() {
            CreateOutcome::CreatedAndSynced
        } else {
            CreateOutcome::CreatedDirectorySyncUnconfirmed
        })
    }

    fn verify_writable(&self) -> Result<(), Error> {
        self.0.verify_directory()?;
        let stat = fstat(&self.0.directory).map_err(io::Error::from)?;
        if stat.st_mode & 0o7777 != 0o700 {
            return Err(Error::InvalidData(
                "bookmark directory must be owner-writable",
            ));
        }
        Ok(())
    }
}

#[derive(Default)]
struct BoundedBytes(Vec<u8>);

impl Write for BoundedBytes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_FILE_BYTES.saturating_sub(self.0.len()) {
            return Err(io::Error::other("encoded document exceeds the byte limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Pending<'a> {
    directory: &'a rustix::fd::OwnedFd,
    file: File,
    renamed: bool,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if self.renamed {
            return;
        }
        // Never remove a pre-existing or replacement entry. If we cannot
        // prove it still names our inode it remains blocked for review.
        if let (Ok(file), Ok(named)) = (
            fstat(&self.file),
            statat(self.directory, STAGING_FILE, AtFlags::SYMLINK_NOFOLLOW),
        ) && verify_same_file(&file, &named).is_ok()
        {
            let _ = unlinkat(self.directory, STAGING_FILE, AtFlags::empty());
        }
    }
}
