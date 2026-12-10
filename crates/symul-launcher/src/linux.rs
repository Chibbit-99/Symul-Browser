use std::{
    env, fs, io,
    io::{Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::Command,
};

use rustix::{
    net::sockopt::socket_peercred,
    process::{geteuid, getuid},
};
use tempfile::TempDir;

const SOCKET: &str = "SYMUL_TRIAL_SOCKET";

pub fn ordinary_user() -> io::Result<()> {
    if getuid().is_root() || getuid() != geteuid() {
        return Err(io::Error::other(
            "launcher requires an ordinary non-root session",
        ));
    }
    Ok(())
}

pub fn plain_directory(path: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(path)?.is_dir() {
        return Err(io::Error::other("expected an ordinary directory"));
    }
    Ok(())
}

pub fn plain_file(path: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::other("expected an ordinary file"));
    }
    Ok(())
}

pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
    fs::rename(from, to)
}

pub struct Receiver {
    _directory: TempDir,
    path: PathBuf,
    listener: UnixListener,
    stream: Option<UnixStream>,
}

impl Receiver {
    pub fn new() -> io::Result<Self> {
        let directory = tempfile::Builder::new()
            .prefix("symul-ready-")
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()?;
        let path = directory.path().join("ready");
        let listener = UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            _directory: directory,
            path,
            listener,
            stream: None,
        })
    }

    pub fn configure(&self, command: &mut Command) {
        command.env(SOCKET, &self.path);
    }

    pub fn read(&mut self, expected_pid: u32, bytes: &mut [u8]) -> io::Result<usize> {
        if self.stream.is_none() {
            let (stream, _) = self.listener.accept()?;
            let peer = socket_peercred(&stream)?;
            if peer.pid.as_raw_nonzero().get() as u32 != expected_pid || peer.uid != geteuid() {
                return Err(io::Error::other("readiness came from the wrong process"));
            }
            stream.set_nonblocking(true)?;
            self.stream = Some(stream);
        }
        self.stream
            .as_mut()
            .expect("authenticated connection")
            .read(bytes)
    }
}

pub fn send(bytes: &[u8]) -> io::Result<UnixStream> {
    let socket =
        env::var_os(SOCKET).ok_or_else(|| io::Error::other("missing readiness endpoint"))?;
    let mut stream = UnixStream::connect(socket)?;
    stream.write_all(bytes)?;
    Ok(stream)
}
