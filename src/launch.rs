use std::{error::Error, ffi::OsStr, fmt, sync::OnceLock};

use url::Url;

const START_OPTION: &str = "--start-url";

const START_PREFIX: &str = "data:text/html;charset=utf-8,";
const WELCOME_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta http-equiv="Content-Security-Policy"
        content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
  <title>Start</title>
  <style>
    :root {
      color-scheme: light dark;
      --canvas: #f8f7fc;
      --text: #252138;
      --muted: #5d566f;
      --accent: #4c3898;
      --key: #ece9f6;
      --line: #d8d2e7;
    }
    @media (prefers-color-scheme: dark) {
      :root {
        --canvas: #1a1825;
        --text: #f3effe;
        --muted: #c1b9d5;
        --accent: #c8b7ff;
        --key: #302a43;
        --line: #50485f;
      }
    }
    * { box-sizing: border-box; }
    body {
      margin: 0;
      min-height: 100vh;
      display: grid;
      background: var(--canvas);
      color: var(--text);
      font: 1rem/1.55 system-ui, sans-serif;
    }
    main {
      width: min(100%, 34rem);
      margin: auto;
      padding: clamp(1rem, 5vw, 2.5rem);
    }
    header { text-align: center; }
    .eyebrow { margin: 0; color: var(--accent); font-weight: 600; }
    h1 { margin: 0; font-size: clamp(2.25rem, 9vw, 3.5rem); line-height: 1.2; }
    header p:last-child { margin: .65rem 0 0; color: var(--muted); }
    section { margin-block-start: 2rem; }
    h2 { margin: 0; font-size: 1rem; }
    dl { margin: .5rem 0 0; }
    dl div {
      display: flex;
      justify-content: space-between;
      align-items: baseline;
      flex-wrap: wrap;
      gap: .25rem .75rem;
      padding-block: .45rem;
      border-block-end: 1px solid var(--line);
    }
    dt { color: var(--muted); }
    dd { margin: 0; }
    kbd {
      display: inline-block;
      padding-inline: .35rem;
      border: 1px solid var(--line);
      border-radius: .3rem;
      background: var(--key);
      color: var(--text);
      font: .875rem/1.5 system-ui, sans-serif;
      white-space: nowrap;
    }
  </style>
</head>
<body>
  <main>
    <header>
      <p class="eyebrow">Start</p>
      <h1>Symul</h1>
      <p>Enter a web address in the address bar above.</p>
    </header>
    <section aria-labelledby="shortcuts">
      <h2 id="shortcuts">Browser shortcuts</h2>
      <dl>
        <div><dt>Focus the address bar</dt><dd><kbd>Ctrl + L</kbd></dd></div>
        <div><dt>Open the browser menu</dt><dd><kbd>Alt + F</kbd></dd></div>
        <div><dt>Open a new tab</dt><dd><kbd>Ctrl + T</kbd></dd></div>
        <div><dt>Find a tab</dt><dd><kbd>Ctrl + Shift + A</kbd></dd></div>
        <div><dt>Choose a tab by position while the page has focus</dt><dd><kbd>Ctrl + 1–6</kbd></dd></div>
        <div><dt>Move this tab earlier or later while the page has focus</dt><dd><kbd>Ctrl + Shift + Page Up / Page Down</kbd></dd></div>
        <div><dt>Find in this page</dt><dd><kbd>Ctrl + F</kbd></dd></div>
        <div><dt>Find matching case</dt><dd><kbd>Ctrl + Shift + F</kbd></dd></div>
        <div><dt>Mute this page until you navigate</dt><dd><kbd>Ctrl + Shift + M</kbd></dd></div>
      </dl>
    </section>
  </main>
</body>
</html>"#;

static WELCOME_ADDRESS: OnceLock<String> = OnceLock::new();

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
    WELCOME_ADDRESS.get_or_init(|| data_address(WELCOME_HTML))
}

fn data_address(document: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut address = String::from(START_PREFIX);
    for byte in document.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            address.push(char::from(byte));
        } else {
            address.push('%');
            address.push(char::from(HEX[usize::from(byte >> 4)]));
            address.push(char::from(HEX[usize::from(byte & 0xf)]));
        }
    }
    address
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
    fn built_in_address_is_canonically_escaped_and_renders_static_shortcut_hints() {
        let address = start_page();
        assert_eq!(Url::parse(address).unwrap().as_str(), address);
        assert!(address.starts_with(START_PREFIX));
        assert!(!address.contains(['#', '?', ' ', '\n']));
        assert!(address.contains("%3Ctitle%3EStart%3C%2Ftitle%3E"));
        assert!(address.contains("Browser%20shortcuts"));
        assert!(WELCOME_HTML.contains("Ctrl + Shift + Page Up / Page Down"));
        assert!(WELCOME_HTML.contains("Choose a tab by position while the page has focus"));
        assert!(WELCOME_HTML.contains("Ctrl + 1–6"));
        assert!(
            address.len() < 8 * 1024,
            "keep the built-in URL within the native main-frame observation bound"
        );
        assert_eq!(
            data_address("a b+c#?/%"),
            format!("{START_PREFIX}a%20b%2Bc%23%3F%2F%25")
        );
        assert!(WELCOME_HTML.contains("default-src 'none'"));
        for absent in ["<script", "<form", "<button", "<a ", "src=", "url("] {
            assert!(!WELCOME_HTML.contains(absent), "{absent}");
        }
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
