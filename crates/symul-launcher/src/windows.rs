use std::{
    env,
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    mem::size_of,
    os::windows::{
        ffi::OsStrExt,
        fs::MetadataExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::Path,
    process::Command,
    ptr,
};

use tempfile::TempDir;
use windows_sys::Win32::{
    Foundation::{
        ERROR_NO_DATA, ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING, HANDLE, INVALID_HANDLE_VALUE,
    },
    Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation, TokenElevationType,
        TokenElevationTypeDefault,
    },
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        MoveFileExW, PIPE_ACCESS_INBOUND, ReadFile,
    },
    System::{
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_NOWAIT,
            PIPE_REJECT_REMOTE_CLIENTS,
        },
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};

const PIPE: &str = "SYMUL_TRIAL_PIPE";

pub fn ordinary_user() -> io::Result<()> {
    let mut token: HANDLE = ptr::null_mut();
    // Both Windows calls concern only the current process and owned output buffers.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(io::Error::last_os_error());
        }
        let token = File::from_raw_handle(token);
        let mut elevated = TOKEN_ELEVATION::default();
        let mut kind = 0i32;
        let mut returned = 0;
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            (&raw mut elevated).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned,
        ) == 0
            || GetTokenInformation(
                token.as_raw_handle(),
                TokenElevationType,
                (&raw mut kind).cast(),
                size_of::<i32>() as u32,
                &mut returned,
            ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        if elevated.TokenIsElevated != 0 || kind != TokenElevationTypeDefault {
            return Err(io::Error::other(
                "launcher requires a standard non-elevated Windows account",
            ));
        }
    }
    Ok(())
}

fn plain_metadata(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_attributes() & 0x400 != 0 {
        return Err(io::Error::other("reparse point in launcher layout"));
    }
    Ok(metadata)
}

pub fn plain_directory(path: &Path) -> io::Result<()> {
    if !plain_metadata(path)?.is_dir() {
        return Err(io::Error::other("expected an ordinary directory"));
    }
    Ok(())
}

pub fn plain_file(path: &Path) -> io::Result<()> {
    if !plain_metadata(path)?.is_file() {
        return Err(io::Error::other("expected an ordinary file"));
    }
    Ok(())
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

pub fn replace(from: &Path, to: &Path) -> io::Result<()> {
    let from = wide(from.as_os_str());
    let to = wide(to.as_os_str());
    // Both NUL-terminated filenames are alive and on the same volume.
    if unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub struct Receiver {
    _directory: TempDir,
    name: String,
    pipe: File,
    connected: bool,
}

impl Receiver {
    pub fn new() -> io::Result<Self> {
        let directory = tempfile::Builder::new().prefix("symul-ready-").tempdir()?;
        let name = format!(
            r"\\.\pipe\{}-{}",
            directory
                .path()
                .file_name()
                .expect("temporary leaf")
                .to_string_lossy(),
            std::process::id()
        );
        let path = wide(OsStr::new(&name));
        // The name is unique to this attempt. Remote clients, additional
        // instances and blocking reads are disabled.
        let pipe = unsafe {
            CreateNamedPipeW(
                path.as_ptr(),
                PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                0,
                128,
                0,
                ptr::null(),
            )
        };
        if pipe == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // The returned handle is owned and closed once by File.
        Ok(Self {
            _directory: directory,
            name,
            pipe: unsafe { File::from_raw_handle(pipe) },
            connected: false,
        })
    }

    pub fn configure(&self, command: &mut Command) {
        command.env(PIPE, &self.name);
    }

    pub fn read(&mut self, expected_pid: u32, bytes: &mut [u8]) -> io::Result<usize> {
        let handle = self.pipe.as_raw_handle();
        // This pipe is synchronous and nonblocking. Its output buffers live through the calls.
        unsafe {
            if !self.connected {
                if ConnectNamedPipe(handle, ptr::null_mut()) == 0 {
                    let error = io::Error::last_os_error();
                    match error.raw_os_error().map(|code| code as u32) {
                        Some(ERROR_PIPE_LISTENING) => return Err(io::ErrorKind::WouldBlock.into()),
                        Some(ERROR_PIPE_CONNECTED) => {}
                        _ => return Err(error),
                    }
                }
                let mut pid = 0;
                if GetNamedPipeClientProcessId(handle, &mut pid) == 0 || pid != expected_pid {
                    return Err(io::Error::other("readiness came from the wrong process"));
                }
                self.connected = true;
            }
            let mut count = 0;
            if ReadFile(
                handle,
                bytes.as_mut_ptr(),
                bytes.len() as u32,
                &mut count,
                ptr::null_mut(),
            ) == 0
            {
                let error = io::Error::last_os_error();
                if error.raw_os_error().map(|code| code as u32) == Some(ERROR_NO_DATA) {
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                return Err(error);
            }
            Ok(count as usize)
        }
    }
}

pub fn send(bytes: &[u8]) -> io::Result<File> {
    let name = env::var_os(PIPE).ok_or_else(|| io::Error::other("missing readiness endpoint"))?;
    let mut pipe = OpenOptions::new().write(true).open(name)?;
    pipe.write_all(bytes)?;
    Ok(pipe)
}
