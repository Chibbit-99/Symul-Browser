use std::{error::Error, ffi::OsStr, fmt};

use url::Url;

const START_OPTION: &str = "--start-url";

const WELCOME: &str = concat!(
    "data:text/html;charset=utf-8,",
    "%3C!doctype%20html%3E%3Chtml%20lang%3Den%3E%3Cmeta%20charset%3Dutf-8%3E",
    "%3Cmeta%20name%3Dviewport%20content%3D%22width%3Ddevice-width%22%3E",
    "%3Ctitle%3EStart%3C%2Ftitle%3E%3Ch1%3ESymul%3C%2Fh1%3E",
    "%3Cp%3EA%20small%20start%20for%20a%20new%20browser.%3C%2Fp%3E",
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaunchError {
    MissingAddress,
    DuplicateAddress,
    InvalidAddress,
}

impl fmt::Display for LaunchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MissingAddress => "Use --start-url=https://example.test.",
            Self::DuplicateAddress => "Give only one --start-url.",
            Self::InvalidAddress => "Use a full HTTP or HTTPS address without credentials.",
        })
    }
}

impl Error for LaunchError {}

/// The built-in offline destination for launch and the native Home control.
pub fn start_page() -> &'static str {
    WELCOME
}

/// A Home action needs a live frame and never uses its URL as the destination.
pub fn home_destination(current: Option<&str>) -> Option<&'static str> {
    let start = start_page();
    (current? != start).then_some(start)
}

/// The application only consumes its own option. CEF subprocess options are
/// passed through to CEF before the browser process calls this function.
pub fn destination<I, A>(args: I) -> Result<String, LaunchError>
where
    I: IntoIterator<Item = A>,
    A: AsRef<OsStr>,
{
    let mut requested = None;
    for arg in args {
        let arg = arg.as_ref();
        if arg == OsStr::new(START_OPTION) {
            return Err(LaunchError::MissingAddress);
        }
        if let Some(value) = arg
            .to_str()
            .and_then(|arg| arg.strip_prefix("--start-url="))
        {
            if requested.is_some() {
                return Err(LaunchError::DuplicateAddress);
            }
            requested = Some(web_address(value)?);
        }
    }
    Ok(requested.unwrap_or_else(|| start_page().to_owned()))
}

fn web_address(raw: &str) -> Result<String, LaunchError> {
    if raw.is_empty()
        || raw.trim() != raw
        || raw.chars().any(char::is_control)
        || !raw.contains("://")
    {
        return Err(LaunchError::InvalidAddress);
    }
    let url = Url::parse(raw).map_err(|_| LaunchError::InvalidAddress)?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(LaunchError::InvalidAddress);
    }
    Ok(url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_page_is_static_without_an_explicit_destination() {
        assert_eq!(destination([] as [&str; 0]).unwrap(), start_page());
        assert_eq!(destination(["--other=value"]).unwrap(), start_page());
        // The built-in destination does not relax validation of external input.
        let typed = format!("--start-url={}", start_page());
        assert_eq!(destination([typed]), Err(LaunchError::InvalidAddress));
    }

    #[test]
    fn home_requires_a_current_frame_and_does_not_reload_the_start_page() {
        assert_eq!(home_destination(None), None);
        assert_eq!(home_destination(Some(start_page())), None);
        assert_eq!(
            home_destination(Some("http://127.0.0.1:4321/fixture")),
            Some(start_page())
        );
        assert_eq!(
            home_destination(Some("data:text/html,not-the-built-in-page")),
            Some(start_page())
        );
    }

    #[test]
    fn takes_a_loopback_fixture_and_normalizes_https() {
        assert_eq!(
            destination(["--start-url=http://127.0.0.1:4321/fixture?seed=1"]).unwrap(),
            "http://127.0.0.1:4321/fixture?seed=1"
        );
        assert_eq!(
            destination(["--start-url=HTTPS://Example.test"]).unwrap(),
            "https://example.test/"
        );
    }

    #[test]
    fn rejects_invalid_addresses_without_echoing_them() {
        for raw in [
            "",
            " javascript:alert(1)",
            "file:///tmp/example",
            "data:text/html,example",
            "https://name:secret@example.test/",
            "https://example.test/\ncontent",
            "https://",
            "example.test",
            "https:example.test",
        ] {
            assert_eq!(
                destination([format!("--start-url={raw}")]),
                Err(LaunchError::InvalidAddress)
            );
        }
        assert_eq!(
            destination(["--start-url"]),
            Err(LaunchError::MissingAddress)
        );
        assert_eq!(
            destination([
                "--start-url=https://one.test",
                "--start-url=https://two.test"
            ]),
            Err(LaunchError::DuplicateAddress)
        );
    }
}
