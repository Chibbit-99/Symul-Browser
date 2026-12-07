//! Linux-only command line separation. No CEF calls or filesystem access.

use std::{
    ffi::{CString, OsStr, OsString, c_char},
    fmt,
    os::unix::ffi::{OsStrExt as _, OsStringExt as _},
    path::PathBuf,
    ptr,
};

const FLAG: &[u8] = b"--bookmarks-dir";
const PREFIX: &[u8] = b"--bookmarks-dir=";
const CREATE_FLAG: &[u8] = b"--bookmark-create-dir";
const CREATE_PREFIX: &[u8] = b"--bookmark-create-dir=";
const MAX_DIRECTORY_BYTES: usize = 4096;
const MAX_DIRECTORY_COMPONENTS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ArgvError {
    MissingExecutable,
    TooManyArguments,
    InvalidNativeArgument,
}

impl fmt::Display for ArgvError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Could not prepare the native launch arguments.")
    }
}

impl std::error::Error for ArgvError {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum BookmarksOptionError {
    Syntax,
    Duplicate,
    InvalidDirectory,
    CreateSyntax,
    DuplicateCreate,
    InvalidCreateDirectory,
    ConflictingModes,
}

impl fmt::Display for BookmarksOptionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::CreateSyntax | Self::DuplicateCreate | Self::InvalidCreateDirectory => {
                "Give one --bookmark-create-dir with an absolute path in the equals form."
            }
            Self::ConflictingModes => {
                "Choose either --bookmarks-dir or --bookmark-create-dir, not both."
            }
            _ => "Give one --bookmarks-dir with an absolute path in the equals form.",
        })
    }
}

impl std::error::Error for BookmarksOptionError {}

// Neither this owner nor an optional PathBuf is formatted on an error route.
pub(crate) struct LaunchArguments {
    cef: CefArgv,
    bookmarks: Option<PathBuf>,
    bookmark_create: Option<PathBuf>,
    refusal: Option<BookmarksOptionError>,
}

impl LaunchArguments {
    pub(crate) fn split(args: impl IntoIterator<Item = OsString>) -> Result<Self, ArgvError> {
        let mut args = args.into_iter();
        let executable = args.next().ok_or(ArgvError::MissingExecutable)?;
        let mut native = vec![native_string(executable)?];
        let mut bookmarks = None;
        let mut bookmark_create = None;
        let mut terminated = false;
        for argument in args {
            let bytes = argument.as_os_str().as_bytes();
            let value = bytes.strip_prefix(PREFIX);
            if bytes == FLAG || value.is_some() {
                let parsed = if bookmarks.is_some() {
                    Err(BookmarksOptionError::Duplicate)
                } else {
                    match (terminated, value) {
                        (false, Some(path)) => directory_argument(path),
                        _ => Err(BookmarksOptionError::Syntax),
                    }
                };
                bookmarks = Some(parsed);
            } else if bytes == CREATE_FLAG || bytes.starts_with(CREATE_PREFIX) {
                let parsed = if bookmark_create.is_some() {
                    Err(BookmarksOptionError::DuplicateCreate)
                } else {
                    match (terminated, bytes.strip_prefix(CREATE_PREFIX)) {
                        (false, Some(path)) => directory_argument(path)
                            .map_err(|_| BookmarksOptionError::InvalidCreateDirectory),
                        _ => Err(BookmarksOptionError::CreateSyntax),
                    }
                };
                bookmark_create = Some(parsed);
            } else {
                terminated |= bytes == b"--";
                native.push(native_string(argument)?);
            }
        }
        let (bookmarks, bookmark_create, refusal) = match (bookmarks, bookmark_create) {
            (Some(_), Some(_)) => (None, None, Some(BookmarksOptionError::ConflictingModes)),
            (Some(Ok(path)), None) => (Some(path), None, None),
            (None, Some(Ok(path))) => (None, Some(path), None),
            (Some(Err(error)), None) | (None, Some(Err(error))) => (None, None, Some(error)),
            (None, None) => (None, None, None),
        };
        Ok(Self {
            cef: CefArgv::new(native)?,
            bookmarks,
            bookmark_create,
            refusal,
        })
    }

    /// Call synchronous native entry points while the backing storage lives.
    /// Callers may wrap these fields in Linux CEF MainArgs. The returned
    /// pointers are read-only to the callee and must not be retained by it.
    /// Invalid private syntax permanently refuses native dispatch. In
    /// particular a bare flag's next positional token is never forwarded.
    pub(crate) fn with_cef_argv<T>(
        &mut self,
        invoke: impl FnOnce(i32, *mut *mut c_char) -> T,
    ) -> Result<T, BookmarksOptionError> {
        if let Some(error) = self.refusal {
            return Err(error);
        }
        Ok(self.cef.with_raw(invoke))
    }

    /// The host consumes this only after CEF identifies the browser process.
    /// A refused launch remains refused even if this method is called first.
    pub(crate) fn take_bookmarks(&mut self) -> Result<Option<PathBuf>, BookmarksOptionError> {
        if let Some(error) = self.refusal {
            return Err(error);
        }
        Ok(self.bookmarks.take())
    }

    /// Consume the distinct write-intent directory only in the browser process.
    /// Taking the value never clears a refusal or adds arguments to CEF argv.
    pub(crate) fn take_bookmark_create(&mut self) -> Result<Option<PathBuf>, BookmarksOptionError> {
        if let Some(error) = self.refusal {
            return Err(error);
        }
        Ok(self.bookmark_create.take())
    }
}

fn native_string(value: OsString) -> Result<CString, ArgvError> {
    CString::new(value.into_vec()).map_err(|_| ArgvError::InvalidNativeArgument)
}

fn directory_argument(path: &[u8]) -> Result<PathBuf, BookmarksOptionError> {
    if path.len() > MAX_DIRECTORY_BYTES
        || !path.starts_with(b"/")
        || path.iter().any(u8::is_ascii_control)
    {
        return Err(BookmarksOptionError::InvalidDirectory);
    }
    for (index, part) in path[1..].split(|&byte| byte == b'/').enumerate() {
        if index >= MAX_DIRECTORY_COMPONENTS || part.is_empty() || part == b"." || part == b".." {
            return Err(BookmarksOptionError::InvalidDirectory);
        }
    }
    Ok(PathBuf::from(OsStr::from_bytes(path)))
}

struct CefArgv {
    // Each CString allocation stays stable even if the containing Rust value moves.
    source: Vec<CString>,
    pointers: Vec<*mut c_char>,
    count: i32,
}

impl CefArgv {
    fn new(strings: Vec<CString>) -> Result<Self, ArgvError> {
        let count = i32::try_from(strings.len()).map_err(|_| ArgvError::TooManyArguments)?;
        let mut pointers: Vec<_> = strings
            .iter()
            .map(|value| value.as_ptr().cast_mut())
            .collect();
        pointers.push(ptr::null_mut());
        Ok(Self {
            source: strings,
            pointers,
            count,
        })
    }

    fn with_raw<T>(&mut self, invoke: impl FnOnce(i32, *mut *mut c_char) -> T) -> T {
        debug_assert_eq!(self.pointers.len(), self.source.len() + 1);
        invoke(self.count, self.pointers.as_mut_ptr())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings<'a>(args: &'a [&'a str]) -> impl Iterator<Item = OsString> + 'a {
        args.iter().map(|&argument| OsString::from(argument))
    }

    fn native(launch: &LaunchArguments) -> Vec<&[u8]> {
        launch
            .cef
            .source
            .iter()
            .map(|argument| argument.as_bytes())
            .collect()
    }

    #[test]
    fn raw_path_never_joins_native_arguments_and_cef_helper_switches_keep_order() {
        let mut private = PREFIX.to_vec();
        let path = b"/tmp/synthetic \xff directory";
        private.extend_from_slice(path);
        let mut launch = LaunchArguments::split(
            ["symul", "--type=renderer"]
                .map(OsString::from)
                .into_iter()
                .chain([
                    OsString::from_vec(private),
                    OsString::from("--lang=en-US"),
                    OsString::from("--field-trial-handle=12,i,1,2"),
                    OsString::from_vec(b"unrelated-\xfe".to_vec()),
                ]),
        )
        .unwrap();
        assert_eq!(
            native(&launch),
            [
                b"symul".as_slice(),
                b"--type=renderer",
                b"--lang=en-US",
                b"--field-trial-handle=12,i,1,2",
                b"unrelated-\xfe",
            ]
        );
        assert_eq!(
            launch
                .take_bookmarks()
                .unwrap()
                .unwrap()
                .as_os_str()
                .as_bytes(),
            path
        );
        assert_eq!(launch.take_bookmarks(), Ok(None));
    }

    #[test]
    fn bare_duplicate_or_ambiguous_options_fail_without_consuming_other_arguments() {
        for (flags, error) in [
            (&["--bookmarks-dir"][..], BookmarksOptionError::Syntax),
            (
                &["--bookmarks-dir="][..],
                BookmarksOptionError::InvalidDirectory,
            ),
            (
                &[
                    "--bookmarks-dir=/tmp/fixture-one",
                    "--bookmarks-dir=/tmp/fixture-two",
                ][..],
                BookmarksOptionError::Duplicate,
            ),
            (
                &["--", "--bookmarks-dir=/tmp/fixture-one"][..],
                BookmarksOptionError::Syntax,
            ),
        ] {
            let mut launch = LaunchArguments::split(
                strings(&["symul"])
                    .chain(strings(flags))
                    .chain(strings(&["--type=gpu-process", "--lang=en-US"])),
            )
            .unwrap();
            let remaining = native(&launch);
            assert!(!remaining.iter().any(|bytes| bytes.starts_with(FLAG)));
            assert!(remaining.contains(&b"--type=gpu-process".as_slice()));
            assert!(remaining.contains(&b"--lang=en-US".as_slice()));
            let mut calls = 0;
            assert_eq!(launch.with_cef_argv(|_, _| calls += 1), Err(error));
            assert_eq!(launch.take_bookmarks(), Err(error));
            assert_eq!(launch.with_cef_argv(|_, _| calls += 1), Err(error));
            assert_eq!(calls, 0);
        }
    }

    #[test]
    fn a_bare_option_with_a_separate_private_path_never_invokes_cef_or_echoes_input() {
        let secret = "/tmp/synthetic private";
        let mut launch = LaunchArguments::split(strings(&[
            "symul",
            "--bookmarks-dir",
            secret,
            "--type=renderer",
        ]))
        .unwrap();
        // Parsing never guesses that a following argument belongs to the
        // flag. The immutable refusal prevents the entire native invocation.
        assert!(native(&launch).contains(&secret.as_bytes()));
        let mut calls = 0;
        let error = launch.with_cef_argv(|_, _| calls += 1).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Give one --bookmarks-dir with an absolute path in the equals form."
        );
        assert_eq!(launch.take_bookmarks(), Err(error));
        assert_eq!(launch.with_cef_argv(|_, _| calls += 1), Err(error));
        assert_eq!(launch.take_bookmarks(), Err(error));
        assert_eq!(calls, 0);
    }

    #[test]
    fn invalid_absolute_path_shapes_do_not_create_a_selection() {
        for flag in [
            "--bookmarks-dir=relative",
            "--bookmarks-dir=/",
            "--bookmarks-dir=/tmp/../test",
            "--bookmarks-dir=/tmp/one//test",
            "--bookmarks-dir=/tmp/in\nvalid",
        ] {
            let mut launch = LaunchArguments::split(strings(&["symul", flag])).unwrap();
            assert_eq!(native(&launch), [b"symul".as_slice()]);
            assert_eq!(
                launch.with_cef_argv(|_, _| panic!("refused launch reached CEF")),
                Err::<(), _>(BookmarksOptionError::InvalidDirectory)
            );
            assert_eq!(
                launch.take_bookmarks(),
                Err(BookmarksOptionError::InvalidDirectory)
            );
        }
        let deep = format!(
            "--bookmarks-dir={}",
            "/x".repeat(MAX_DIRECTORY_COMPONENTS + 1)
        );
        let long = format!("--bookmarks-dir=/{}", "x".repeat(MAX_DIRECTORY_BYTES));
        for flag in [deep, long] {
            let mut launch = LaunchArguments::split(strings(&["symul", &flag])).unwrap();
            assert_eq!(
                launch.take_bookmarks(),
                Err(BookmarksOptionError::InvalidDirectory)
            );
        }
    }

    #[test]
    fn default_and_lookalikes_preserve_native_args_including_argv_zero() {
        let mut launch = LaunchArguments::split(strings(&[
            "--bookmarks-dir=/argv0",
            "--start-url=https://example.invalid",
            "--home-url=https://example.invalid",
            "--bookmarks-directory=/not-the-option",
            "--Bookmarks-dir=/case-is-different",
        ]))
        .unwrap();
        assert_eq!(
            native(&launch),
            [
                b"--bookmarks-dir=/argv0".as_slice(),
                b"--start-url=https://example.invalid",
                b"--home-url=https://example.invalid",
                b"--bookmarks-directory=/not-the-option",
                b"--Bookmarks-dir=/case-is-different",
            ]
        );
        assert_eq!(launch.take_bookmarks(), Ok(None));
        assert_eq!(launch.with_cef_argv(|argc, _| argc).unwrap(), 5);
    }

    #[test]
    fn explicit_create_path_never_reaches_cef_and_does_not_confer_read_mode() {
        let path = b"/tmp/synthetic \xff write selection";
        let mut flag = CREATE_PREFIX.to_vec();
        flag.extend_from_slice(path);
        let mut launch = LaunchArguments::split(
            strings(&["symul", "--type=renderer", "--lang=en-US"])
                .into_iter()
                .chain([OsString::from_vec(flag)]),
        )
        .unwrap();
        assert_eq!(
            native(&launch),
            [b"symul".as_slice(), b"--type=renderer", b"--lang=en-US"]
        );
        assert_eq!(launch.take_bookmarks(), Ok(None));
        let supplied = launch.take_bookmark_create().unwrap().unwrap();
        assert_eq!(supplied.as_os_str().as_bytes(), path);
        assert_eq!(launch.take_bookmark_create(), Ok(None));
        for _ in 0..2 {
            assert_eq!(launch.with_cef_argv(|argc, _| argc), Ok(3));
        }
        let mut read =
            LaunchArguments::split(strings(&["symul", "--bookmarks-dir=/tmp/read-only"])).unwrap();
        assert_eq!(read.take_bookmark_create(), Ok(None));
        assert_eq!(
            read.take_bookmarks(),
            Ok(Some(PathBuf::from("/tmp/read-only")))
        );
    }

    #[test]
    fn malformed_create_and_conflicting_modes_refuse_before_both_cef_calls() {
        for (arguments, error) in [
            (
                &["--bookmark-create-dir", "/tmp/synthetic separate token"][..],
                BookmarksOptionError::CreateSyntax,
            ),
            (
                &["--bookmark-create-dir=relative"][..],
                BookmarksOptionError::InvalidCreateDirectory,
            ),
            (
                &["--", "--bookmark-create-dir=/tmp/synthetic"][..],
                BookmarksOptionError::CreateSyntax,
            ),
            (
                &[
                    "--bookmark-create-dir=/tmp/a",
                    "--bookmark-create-dir=/tmp/b",
                ][..],
                BookmarksOptionError::DuplicateCreate,
            ),
            (
                &[
                    "--bookmarks-dir=/tmp/read",
                    "--bookmark-create-dir=/tmp/write",
                ][..],
                BookmarksOptionError::ConflictingModes,
            ),
            (
                &[
                    "--bookmark-create-dir=/tmp/same",
                    "--bookmarks-dir=/tmp/same",
                ][..],
                BookmarksOptionError::ConflictingModes,
            ),
        ] {
            let mut launch = LaunchArguments::split(
                strings(&["symul", "--type=renderer"])
                    .into_iter()
                    .chain(strings(arguments)),
            )
            .unwrap();
            assert_eq!(launch.take_bookmark_create(), Err(error));
            assert_eq!(launch.take_bookmarks(), Err(error));
            let mut calls = 0;
            for _ in 0..2 {
                assert_eq!(launch.with_cef_argv(|_, _| calls += 1), Err(error));
            }
            assert_eq!(calls, 0);
            assert!(!error.to_string().contains("/tmp/"));
        }
    }

    #[test]
    fn native_argument_storage_is_stable_and_nul_terminated_across_two_callbacks() {
        let start = LaunchArguments::split(strings(&[
            "symul",
            "--bookmarks-dir=/tmp/fixture",
            "--type=renderer",
        ]))
        .unwrap();
        let mut moved = start;
        let expected: Vec<_> = moved
            .cef
            .source
            .iter()
            .map(|arg| arg.as_ptr().cast_mut())
            .collect();
        assert_eq!(&moved.cef.pointers[..2], expected.as_slice());
        assert!(moved.cef.pointers[2].is_null());
        let argv = moved.cef.pointers.as_mut_ptr();
        for _ in 0..2 {
            moved
                .with_cef_argv(|argc, actual| {
                    assert_eq!(argc, 2);
                    assert_eq!(actual, argv);
                })
                .unwrap();
        }
        assert!(matches!(
            LaunchArguments::split([]),
            Err(ArgvError::MissingExecutable)
        ));
        assert!(matches!(
            LaunchArguments::split([OsString::from_vec(b"symul\0invalid".to_vec())]),
            Err(ArgvError::InvalidNativeArgument)
        ));
    }
}
