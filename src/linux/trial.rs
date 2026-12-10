//! Browser side of the per-user launcher's Linux trial connection.

use std::{
    cell::Cell,
    fs::{self, File},
    io::{self, BufRead, BufReader, Write},
    net::Shutdown,
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::{Path, PathBuf},
    time::Duration,
};

use cef::{CefString, ImplRequestContext, request_context_get_global_context, sys};
use rustix::fs::{major, minor};

const STOPPED: &[u8] = b"SYMUL-TRIAL/1 STOPPED\n";

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Pending,
    Ready,
    Failed,
}

pub(super) struct Trial {
    connection: UnixStream,
    profile: PathBuf,
    state: Cell<State>,
    build: &'static str,
}

impl Trial {
    pub(super) fn connect(
        socket: &Path,
        runtime: &Path,
        profile: Option<&Path>,
    ) -> io::Result<Self> {
        if !socket.is_absolute() {
            return Err(io::Error::other(
                "The Symul trial socket path must be absolute",
            ));
        }
        let profile = profile
            .ok_or_else(|| io::Error::other("A Symul trial requires a persistent profile"))?;
        let build = option_env!("SYMUL_BUILD_COMMIT")
            .filter(|value| value.len() == 40 && value.bytes().all(|c| c.is_ascii_hexdigit()))
            .ok_or_else(|| io::Error::other("This browser lacks an installed build identity"))?;
        verify_runtime(runtime)?;
        let connection = UnixStream::connect(socket)?;
        connection.set_write_timeout(Some(Duration::from_secs(1)))?;
        Ok(Self {
            connection,
            profile: profile.to_owned(),
            state: Cell::new(State::Pending),
            build,
        })
    }

    pub(super) fn ready(&self) -> io::Result<()> {
        if self.state.get() != State::Pending {
            return Ok(());
        }
        let result = self
            .verify_profile()
            .and_then(|()| writeln!(&self.connection, "SYMUL-TRIAL/2 READY {}", self.build));
        if result.is_err() {
            self.state.set(State::Failed);
            let _ = self.connection.shutdown(Shutdown::Both);
        } else {
            self.state.set(State::Ready);
        }
        result
    }

    pub(super) fn stopped(&self) -> io::Result<()> {
        if self.state.get() != State::Ready {
            return Err(io::Error::other("Symul trial ended before readiness"));
        }
        (&self.connection).write_all(STOPPED)
    }

    fn verify_profile(&self) -> io::Result<()> {
        let context = request_context_get_global_context()
            .ok_or_else(|| io::Error::other("CEF did not open a global profile"))?;
        let actual = CefString::from(&context.cache_path()).to_string();
        let expected = self.profile.join("Default");
        if context.is_global() == 0
            || Path::new(&actual) != expected
            || expected.canonicalize()? != expected
        {
            return Err(io::Error::other("CEF opened an unexpected profile"));
        }
        Ok(())
    }
}

fn verify_runtime(runtime: &Path) -> io::Result<()> {
    let expected = runtime.join("libcef.so");
    let file = fs::symlink_metadata(&expected)?;
    if !file.is_file() {
        return Err(io::Error::other(
            "The bundled CEF library must be a regular file",
        ));
    }
    let address = sys::cef_initialize as *const () as usize;
    for line in BufReader::new(File::open("/proc/self/maps")?).split(b'\n') {
        let line = line?;
        if mapping_matches(
            &String::from_utf8_lossy(&line),
            address,
            file.dev(),
            file.ino(),
        ) {
            return Ok(());
        }
    }
    Err(io::Error::other(
        "The browser did not load the expected bundled CEF library",
    ))
}

fn mapping_matches(line: &str, address: usize, device: u64, inode: u64) -> bool {
    let mut fields = line.split_ascii_whitespace();
    let Some((start, end)) = fields.next().and_then(|range| range.split_once('-')) else {
        return false;
    };
    let (Ok(start), Ok(end)) = (
        usize::from_str_radix(start, 16),
        usize::from_str_radix(end, 16),
    ) else {
        return false;
    };
    if !(start..end).contains(&address)
        || !fields
            .next()
            .is_some_and(|perms| perms.as_bytes().get(2) == Some(&b'x'))
    {
        return false;
    }
    let Some((map_major, map_minor)) = fields.nth(1).and_then(|value| value.split_once(':')) else {
        return false;
    };
    u32::from_str_radix(map_major, 16) == Ok(major(device))
        && u32::from_str_radix(map_minor, 16) == Ok(minor(device))
        && fields.next().and_then(|value| value.parse().ok()) == Some(inode)
        && !line.ends_with(" (deleted)")
}

/// Identify only per-user windows on X11 so desktop shells match the installed entry.
pub(super) fn set_x11_class(window: std::ffi::c_ulong) {
    use std::{
        ffi::{c_char, c_int, c_void},
        ptr,
    };

    #[link(name = "libX11.so.6", kind = "dylib", modifiers = "+verbatim")]
    unsafe extern "C" {
        fn XOpenDisplay(display: *const c_char) -> *mut c_void;
        fn XChangeProperty(
            display: *mut c_void,
            window: std::ffi::c_ulong,
            property: std::ffi::c_ulong,
            kind: std::ffi::c_ulong,
            format: c_int,
            mode: c_int,
            bytes: *const u8,
            length: c_int,
        ) -> c_int;
        fn XCloseDisplay(display: *mut c_void) -> c_int;
    }

    if window == 0 {
        return;
    }
    let class = b"org.symul.BrowserUser\0org.symul.BrowserUser\0";
    // The CEF handle is an XID on X11. This connection is opened and closed
    // on the UI thread. The property data remains live throughout the call.
    unsafe {
        let display = XOpenDisplay(ptr::null());
        if !display.is_null() {
            const XA_WM_CLASS: std::ffi::c_ulong = 67;
            const XA_STRING: std::ffi::c_ulong = 31;
            XChangeProperty(
                display,
                window,
                XA_WM_CLASS,
                XA_STRING,
                8,
                0,
                class.as_ptr(),
                class.len() as c_int,
            );
            XCloseDisplay(display);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mapping_matches;
    use rustix::fs::makedev;

    #[test]
    fn runtime_mapping_binds_the_native_entry_point_to_a_live_file() {
        let mapping = "1000-2000 r-xp 0000 08:01 42 /bundle path/libcef.so";
        let dev = makedev(8, 1);
        assert!(mapping_matches(mapping, 0x1000, dev, 42));
        assert!(!mapping_matches(mapping, 0x2000, dev, 42));
        assert!(!mapping_matches(mapping, 0x1000, dev, 43));
        assert!(!mapping_matches(mapping, 0x1000, makedev(8, 2), 42));
        assert!(!mapping_matches(
            &mapping.replace("r-xp", "r--p"),
            0x1000,
            dev,
            42
        ));
        assert!(!mapping_matches(
            &format!("{mapping} (deleted)"),
            0x1000,
            dev,
            42
        ));
    }
}
