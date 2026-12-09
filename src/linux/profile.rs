use std::{
    fs::Permissions,
    io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use rustix::{
    fd::OwnedFd,
    fs::{FlockOperation, Mode, OFlags, flock, fstat, open},
    io::Errno,
    process::geteuid,
};

pub(super) enum Profile {
    Temporary(tempfile::TempDir),
    Persistent(PersistentProfile),
}

impl Profile {
    pub(super) fn open(path: Option<&Path>) -> io::Result<Self> {
        match path {
            Some(path) => PersistentProfile::open(path).map(Self::Persistent),
            None => tempfile::Builder::new()
                .prefix("symul-profile-")
                .permissions(Permissions::from_mode(0o700))
                .tempdir()
                .map(Self::Temporary),
        }
    }

    pub(super) fn root(&self) -> &Path {
        match self {
            Self::Temporary(directory) => directory.path(),
            Self::Persistent(profile) => &profile.path,
        }
    }

    pub(super) fn cache(&self) -> Option<&Path> {
        match self {
            Self::Temporary(_) => None,
            Self::Persistent(profile) => Some(&profile.path),
        }
    }
}

pub(super) struct PersistentProfile {
    path: PathBuf,
    _directory_lock: OwnedFd,
}

impl PersistentProfile {
    fn open(path: &Path) -> io::Result<Self> {
        if !path.is_absolute() || path.to_str().is_none() || path.canonicalize()? != path {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "SYMUL_PROFILE_DIR must be an existing canonical, absolute UTF-8 directory",
            ));
        }

        let directory = open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?;
        let stat = fstat(&directory)?;
        if stat.st_uid != geteuid().as_raw() || stat.st_mode & 0o7777 != 0o700 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "SYMUL_PROFILE_DIR must be owned by the browser user with mode 0700",
            ));
        }

        // Lock the directory itself so there is no lock file to copy into a snapshot
        // or unlink during shutdown. Keep the descriptor until CEF has shut down.
        flock(&directory, FlockOperation::NonBlockingLockExclusive).map_err(|error| {
            if error == Errno::WOULDBLOCK {
                io::Error::new(io::ErrorKind::WouldBlock, "Symul profile is already in use")
            } else {
                error.into()
            }
        })?;
        match path.join("Default").symlink_metadata() {
            Ok(metadata) if metadata.is_dir() => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "The CEF Default profile must be a directory inside SYMUL_PROFILE_DIR",
                ));
            }
        }

        Ok(Self {
            path: path.to_owned(),
            _directory_lock: directory,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{MetadataExt, symlink},
    };

    #[test]
    fn temporary_profile_is_private_and_removed_on_drop() {
        let profile = Profile::open(None).unwrap();
        assert!(profile.cache().is_none());
        let path = profile.root().to_owned();
        let metadata = path.symlink_metadata().unwrap();
        assert!(metadata.is_dir());
        assert_eq!(metadata.uid(), geteuid().as_raw());
        assert_eq!(metadata.mode() & 0o077, 0);

        fs::write(path.join("fixture"), b"synthetic").unwrap();
        drop(profile);
        assert_eq!(
            path.symlink_metadata().unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    }

    #[test]
    fn persistent_profile_is_exclusive_and_survives_reopen() {
        let fixture = tempfile::tempdir().unwrap();
        let path = fixture.path().canonicalize().unwrap().join("profile");
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o700)).unwrap();
        let profile = Profile::open(Some(&path)).unwrap();
        assert_eq!(profile.root(), path);
        assert_eq!(profile.cache(), Some(path.as_path()));
        assert_eq!(
            Profile::open(Some(&path)).err().unwrap().kind(),
            io::ErrorKind::WouldBlock
        );
        fs::write(path.join("fixture"), b"synthetic").unwrap();

        drop(profile);
        let reopened = Profile::open(Some(&path)).unwrap();
        assert_eq!(
            fs::read(reopened.root().join("fixture")).unwrap(),
            b"synthetic"
        );
    }

    #[test]
    fn invalid_persistent_profile_does_not_fall_back_to_a_temporary_one() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let shared = root.join("shared");
        fs::create_dir(&shared).unwrap();
        fs::set_permissions(&shared, Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            Profile::open(Some(&shared)).err().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );

        let alias = root.join("alias");
        symlink(&shared, &alias).unwrap();
        for path in [&alias, Path::new("relative")] {
            assert_eq!(
                Profile::open(Some(path)).err().unwrap().kind(),
                io::ErrorKind::InvalidInput
            );
        }
        let missing = root.join("missing");
        assert_eq!(
            Profile::open(Some(&missing)).err().unwrap().kind(),
            io::ErrorKind::NotFound
        );

        let redirected = root.join("redirected");
        fs::create_dir(&redirected).unwrap();
        fs::set_permissions(&redirected, Permissions::from_mode(0o700)).unwrap();
        symlink(&shared, redirected.join("Default")).unwrap();
        assert_eq!(
            Profile::open(Some(&redirected)).err().unwrap().kind(),
            io::ErrorKind::InvalidInput
        );
    }
}
