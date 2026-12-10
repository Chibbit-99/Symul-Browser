//! Shared protocol for an offline per-user launcher and its local dummy payload.

use std::{env, io, path::PathBuf};

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
pub mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
pub mod platform;

pub const READY: &[u8] = b"SYMUL-TRIAL/1 READY\n";
pub const BROWSER: &str = if cfg!(windows) {
    "symul-dummy.exe"
} else {
    "symul-dummy"
};
pub const LAUNCHER: &str = if cfg!(windows) {
    "symul-launcher.exe"
} else {
    "symul-launcher"
};

pub fn user_root() -> io::Result<PathBuf> {
    let absolute = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    #[cfg(target_os = "linux")]
    let base = absolute("XDG_DATA_HOME")
        .or_else(|| absolute("HOME").map(|home| home.join(".local/share")));
    #[cfg(windows)]
    let base = absolute("LOCALAPPDATA");
    base.map(|base| base.join("symul-launcher-fixture"))
        .ok_or_else(|| io::Error::other("user data directory unavailable"))
}
