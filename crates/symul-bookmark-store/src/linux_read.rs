//! Explicit descriptor-bound Linux bookmark access. The reader never writes.

mod create;
pub use create::{CreateOutcome, FirstBookmarkWriter};

use std::{ffi::OsStr, fs::File, io, os::unix::ffi::OsStrExt, path::Path};

use rustix::{
    fd::OwnedFd,
    fs::{AtFlags, CWD, FileType, Mode, OFlags, Stat, fstat, openat, statat},
    io::Errno,
    process::geteuid,
};

use super::{DATA_FILE, Error, MAX_FILE_BYTES, Snapshot, decode, read_bounded};

const MAX_PATH_BYTES: usize = 4096;
const MAX_COMPONENTS: usize = 64;
const DIRECTORY_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
const FILE_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK)
    .union(OFlags::NOCTTY)
    .union(OFlags::CLOEXEC);

/// Read-only access to an explicitly chosen, existing Linux directory. It
/// never grants a path-based store handle or discovers a browser profile.
pub struct OwnedBookmarkDirectory {
    directory: OwnedFd,
    uid: u32,
}

impl OwnedBookmarkDirectory {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let raw = path.as_os_str().as_bytes();
        if raw.len() > MAX_PATH_BYTES || !raw.starts_with(b"/") {
            return Err(Error::InvalidData("expected a bounded absolute directory"));
        }
        let parts: Vec<_> = raw[1..].split(|&byte| byte == b'/').collect();
        if parts.len() > MAX_COMPONENTS
            || parts
                .iter()
                .any(|&part| part.is_empty() || part == b"." || part == b".." || part.contains(&0))
        {
            return Err(Error::InvalidData("invalid directory path component"));
        }

        let uid = geteuid().as_raw();
        let mut directory =
            openat(CWD, "/", DIRECTORY_FLAGS, Mode::empty()).map_err(io::Error::from)?;
        verify_ancestor(&fstat(&directory).map_err(io::Error::from)?, uid)?;
        for (index, part) in parts.iter().enumerate() {
            let next = openat(
                &directory,
                OsStr::from_bytes(part),
                DIRECTORY_FLAGS,
                Mode::empty(),
            )
            .map_err(io::Error::from)?;
            if index + 1 < parts.len() {
                verify_ancestor(&fstat(&next).map_err(io::Error::from)?, uid)?;
            }
            directory = next;
        }
        let reader = Self { directory, uid };
        reader.verify_directory()?;
        Ok(reader)
    }

    /// Re-read the committed file; only an absent entry means an empty tree.
    pub fn read(&self) -> Result<Snapshot, Error> {
        self.verify_directory()?;
        let before = match self.data_stat() {
            Ok(stat) => stat,
            Err(Errno::NOENT) => {
                self.verify_directory()?;
                return Ok(Snapshot::default());
            }
            Err(error) => return Err(io::Error::from(error).into()),
        };
        let file = self.open_confirmed(&before)?;
        let bytes = read_bounded(&file)?;
        self.verify_directory()?;
        let after = fstat(&file).map_err(io::Error::from)?;
        verify_file(&after, self.uid)?;
        verify_same_file(&before, &after)?;
        let named = self.data_stat().map_err(io::Error::from)?;
        verify_file(&named, self.uid)?;
        verify_same_file(&after, &named)?;
        decode(&bytes)
    }

    fn verify_directory(&self) -> Result<(), Error> {
        let stat = fstat(&self.directory).map_err(io::Error::from)?;
        if geteuid().as_raw() != self.uid
            || stat.st_uid != self.uid
            || FileType::from_raw_mode(stat.st_mode) != FileType::Directory
            || stat.st_nlink == 0
            || stat.st_mode & 0o7077 != 0
            || stat.st_mode & 0o500 != 0o500
        {
            return Err(Error::InvalidData("bookmark directory is not owner-only"));
        }
        Ok(())
    }

    fn data_stat(&self) -> Result<Stat, Errno> {
        statat(&self.directory, DATA_FILE, AtFlags::SYMLINK_NOFOLLOW)
    }

    fn open_confirmed(&self, before: &Stat) -> Result<File, Error> {
        verify_file(before, self.uid)?;
        let fd = openat(&self.directory, DATA_FILE, FILE_FLAGS, Mode::empty())
            .map_err(io::Error::from)?;
        let stat = fstat(&fd).map_err(io::Error::from)?;
        verify_file(&stat, self.uid)?;
        verify_same_file(before, &stat)?;
        Ok(File::from(fd))
    }
}

fn verify_ancestor(stat: &Stat, uid: u32) -> Result<(), Error> {
    let writable_by_others = stat.st_mode & 0o022 != 0;
    let root_sticky = stat.st_uid == 0 && stat.st_mode & 0o1000 != 0;
    if FileType::from_raw_mode(stat.st_mode) != FileType::Directory
        || stat.st_nlink == 0
        || (stat.st_uid != uid && stat.st_uid != 0)
        || (writable_by_others && !root_sticky)
    {
        return Err(Error::InvalidData(
            "bookmark directory ancestor is not trusted",
        ));
    }
    Ok(())
}

fn verify_file(stat: &Stat, uid: u32) -> Result<(), Error> {
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
        || stat.st_uid != uid
        || stat.st_nlink != 1
        || stat.st_mode & 0o7177 != 0
        || stat.st_mode & 0o400 == 0
    {
        return Err(Error::InvalidData(
            "bookmark file is not owner-only and regular",
        ));
    }
    if stat.st_size < 0 || stat.st_size as u64 > MAX_FILE_BYTES as u64 {
        return Err(Error::InvalidData("document exceeds the byte limit"));
    }
    Ok(())
}

fn verify_same_file(expected: &Stat, actual: &Stat) -> Result<(), Error> {
    if expected.st_dev != actual.st_dev
        || expected.st_ino != actual.st_ino
        || expected.st_size != actual.st_size
        || expected.st_mtime != actual.st_mtime
        || expected.st_mtime_nsec != actual.st_mtime_nsec
        || expected.st_ctime != actual.st_ctime
        || expected.st_ctime_nsec != actual.st_ctime_nsec
    {
        return Err(Error::ChangedOnDisk);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    use super::*;

    #[test]
    fn replacement_after_preflight_cannot_return_a_readable_handle() {
        let directory = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()
            .unwrap();
        let data = directory.path().join(DATA_FILE);
        fs::write(&data, b"original").unwrap();
        fs::set_permissions(&data, fs::Permissions::from_mode(0o600)).unwrap();
        let replacement = directory.path().join("replacement");
        fs::write(&replacement, b"changed!").unwrap();
        fs::set_permissions(&replacement, fs::Permissions::from_mode(0o600)).unwrap();
        let reader = OwnedBookmarkDirectory::open(directory.path()).unwrap();
        let before = reader.data_stat().unwrap();
        fs::rename(replacement, data).unwrap();
        assert!(matches!(
            reader.open_confirmed(&before),
            Err(Error::ChangedOnDisk)
        ));
    }
}
