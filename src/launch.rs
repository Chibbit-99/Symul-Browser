use std::{error::Error, ffi::OsStr, fmt, sync::OnceLock};

use url::{Host, Url};

const START_OPTION: &str = "--start-url";
const HOME_OPTION: &str = "--home-url";
const HOME_OPTION_PREFIX: &str = "--home-url=";
pub const MAX_HOME_ADDRESS_BYTES: usize = 8 * 1024;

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
      color-scheme: light;
      --canvas: #ffffff;
      --text: #202124;
      --muted: #5f6368;
      --accent: #1a73e8;
      --key: #f1f3f4;
      --line: #dadce0;
    }
    @media (prefers-color-scheme: dark) {
      :root {
        color-scheme: dark;
        --canvas: #202124;
        --text: #e8eaed;
        --muted: #9aa0a6;
        --accent: #8ab4f8;
        --key: #35363a;
        --line: #3c4043;
      }
    }
    * { box-sizing: border-box; }
    body {
      margin: 0;
      background: var(--canvas);
      color: var(--text);
      font: 16px "Segoe UI", Roboto, Arial, sans-serif;
    }
    .blank-page {
      min-block-size: 100vh;
      display: grid;
      align-content: start;
      text-align: center;
      padding-inline: 1rem;
    }
    .blank-page h1 { margin: 0 0 6px; font-size: 22px; font-weight: 400; }
    .blank-page p { margin: 0; color: var(--muted); }
    .help {
      width: min(100%, 34rem);
      margin-inline: auto;
      padding: clamp(1rem, 5vw, 2.5rem);
      line-height: 1.55;
    }
    details { margin-block-start: 1rem; }
    summary { color: var(--accent); cursor: pointer; }
    details ol { padding-inline-start: 1.5rem; }
    details li + li { margin-block-start: .4rem; }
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
    <header class="blank-page">
      <div>
        <h1>New Tab</h1>
        <p>Type a web address in the bar above</p>
      </div>
    </header>
    <div class="help">
      <details>
        <summary>Quick start</summary>
        <ol>
          <li><strong>Find an open tab.</strong> Open another tab with <kbd>Ctrl + T</kbd>,
              then press <kbd>Ctrl + Shift + A</kbd> and choose a tab from the list.</li>
          <li><strong>Find a phrase.</strong> Press <kbd>Ctrl + F</kbd> and look for
              “Browser shortcuts” on this page. Press <kbd>Esc</kbd> to close Find.</li>
        </ol>
      </details>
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
    </div>
  </main>
</body>
</html>"#;

static WELCOME_ADDRESS: OnceLock<String> = OnceLock::new();
static MINIMAL_NEW_TAB_ADDRESS: OnceLock<String> = OnceLock::new();

const MINIMAL_NEW_TAB_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<title>New Tab</title>
<style>
  :root { color-scheme: light dark; }
  body { margin: 0; font: 1rem/1.5 system-ui, sans-serif; }
  main { min-height: 100dvh; display: grid; place-items: center; text-align: center; }
  h1 { margin: 0; }
</style>
</head>
<body><main><div><h1>New Tab</h1><p>Type a web address in the bar above</p></div></main></body>
</html>"#;

/// The choice for explicit blank new tabs in one ordinary window.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NewTabPage {
    #[default]
    Guide,
    Minimal,
}

impl NewTabPage {
    pub fn toggled(self) -> Self {
        match self {
            Self::Guide => Self::Minimal,
            Self::Minimal => Self::Guide,
        }
    }

    /// Both destinations are fixed offline documents. This does not change
    /// the startup, Home, or new-window destination.
    pub fn address(self) -> &'static str {
        match self {
            Self::Guide => start_page(),
            Self::Minimal => {
                MINIMAL_NEW_TAB_ADDRESS.get_or_init(|| data_address(MINIMAL_NEW_TAB_HTML))
            }
        }
    }
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeConfigError {
    MissingAddress,
    DuplicateAddress,
    InvalidAddress,
}

impl fmt::Display for HomeConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MissingAddress => "Use --home-url=https://example.test.",
            Self::DuplicateAddress => "Give only one --home-url.",
            Self::InvalidAddress => {
                "Home requires a full HTTP or HTTPS address without credentials."
            }
        })
    }
}

impl Error for HomeConfigError {}

/// Parse only the exact home option, with no default, I/O or navigation.
/// It never interprets initial-page arguments as a Home destination.
pub fn configured_home<I, A>(args: I) -> Result<Option<Url>, HomeConfigError>
where
    I: IntoIterator<Item = A>,
    A: AsRef<OsStr>,
{
    let mut requested = None;
    for arg in args {
        let arg = arg.as_ref();
        if arg == OsStr::new(HOME_OPTION) {
            return Err(HomeConfigError::MissingAddress);
        }
        // Recognize the ASCII prefix even if the value is not a UTF-8 string.
        let bytes = arg.as_encoded_bytes();
        if !bytes.starts_with(HOME_OPTION_PREFIX.as_bytes()) {
            continue;
        }
        if requested.is_some() {
            return Err(HomeConfigError::DuplicateAddress);
        }
        if bytes.len() > HOME_OPTION_PREFIX.len() + MAX_HOME_ADDRESS_BYTES {
            return Err(HomeConfigError::InvalidAddress);
        }
        let raw = arg
            .to_str()
            .and_then(|arg| arg.strip_prefix(HOME_OPTION_PREFIX))
            .ok_or(HomeConfigError::InvalidAddress)?;
        requested = Some(home_web_url(raw).ok_or(HomeConfigError::InvalidAddress)?);
    }
    Ok(requested)
}

/// The same strict full-address policy used by native launch and Home settings.
pub fn home_web_url(raw: &str) -> Option<Url> {
    // A deliberately narrow first policy: plain ASCII; encode any path/query
    // Unicode explicitly. Do not normalize a lookalike authority into a host.
    if raw.len() > MAX_HOME_ADDRESS_BYTES
        || raw.contains('\\')
        || !raw.bytes().all(|byte| byte.is_ascii_graphic())
        || !valid_home_escapes(raw.as_bytes())
    {
        return None;
    }
    let (_, after_scheme) = raw.split_once("://")?;
    let authority = after_scheme.split(['/', '?', '#']).next()?;
    let raw_host = home_authority_host(authority)?;
    let url = web_url(raw).ok()?;
    let unambiguous_host = match url.host()? {
        Host::Domain(host) => {
            host.len() <= 253
                && raw_host.eq_ignore_ascii_case(host)
                && host.split('.').all(|label| {
                    !label.starts_with("xn--")
                        && label.len() <= 63
                        && label
                            .as_bytes()
                            .first()
                            .is_some_and(u8::is_ascii_alphanumeric)
                        && label
                            .as_bytes()
                            .last()
                            .is_some_and(u8::is_ascii_alphanumeric)
                        && label
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
                })
        }
        Host::Ipv4(host) => raw_host.parse::<std::net::Ipv4Addr>().ok() == Some(host),
        Host::Ipv6(host) => {
            raw_host
                .strip_prefix('[')
                .and_then(|host| host.strip_suffix(']'))
                .and_then(|host| host.parse::<std::net::Ipv6Addr>().ok())
                == Some(host)
        }
    };
    (unambiguous_host && url.as_str().len() <= MAX_HOME_ADDRESS_BYTES).then_some(url)
}

fn home_authority_host(authority: &str) -> Option<&str> {
    // Reject any userinfo (even empty), escapes in the host and URL parser
    // fix-up such as a missing host after an extra slash.
    if authority.is_empty() || authority.contains(['@', '%']) {
        return None;
    }
    let (host, port) = if authority.starts_with('[') {
        let end = authority.find(']')? + 1;
        let (host, rest) = authority.split_at(end);
        let port = if rest.is_empty() {
            None
        } else {
            Some(rest.strip_prefix(':')?)
        };
        (host, port)
    } else if let Some((host, port)) = authority.split_once(':') {
        (host, Some(port))
    } else {
        (authority, None)
    };
    if let Some(port) = port {
        let value = port.parse::<u16>().ok()?;
        if value == 0 || value.to_string() != port {
            return None;
        }
    }
    (!host.is_empty()).then_some(host)
}

fn valid_home_escapes(raw: &[u8]) -> bool {
    let mut bytes = raw.iter().copied();
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            let Some(hi) = bytes.next().and_then(|byte| char::from(byte).to_digit(16)) else {
                return false;
            };
            let Some(lo) = bytes.next().and_then(|byte| char::from(byte).to_digit(16)) else {
                return false;
            };
            let byte = (hi << 4) | lo;
            if byte < 0x20 || byte == 0x7f {
                return false;
            }
        }
    }
    true
}

fn web_address(raw: &str) -> Result<String, LaunchError> {
    web_url(raw).map(|url| url.to_string())
}

fn web_url(raw: &str) -> Result<Url, LaunchError> {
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
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_new_tab_has_only_the_fixed_offline_document() {
        let minimal = NewTabPage::Minimal.address();
        assert_eq!(NewTabPage::default().address(), start_page());
        assert_eq!(NewTabPage::Guide.toggled().toggled(), NewTabPage::Guide);
        assert_ne!(minimal, start_page());
        assert_eq!(minimal, data_address(MINIMAL_NEW_TAB_HTML));
        for absent in ["<script", "<a ", "href=", "src=", "<form", "Quick start"] {
            assert!(!MINIMAL_NEW_TAB_HTML.contains(absent));
        }
        for required in [
            "<title>New Tab</title>",
            "default-src 'none'",
            "Type a web address",
        ] {
            assert!(MINIMAL_NEW_TAB_HTML.contains(required));
        }
        assert_eq!(destination([] as [&str; 0]).unwrap(), start_page());
        assert_eq!(home_destination(Some(minimal)), Some(start_page()));
    }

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
    fn quick_start_is_a_closed_disclosure_with_local_tasks() {
        let (intro, guide) = WELCOME_HTML.split_once("<details>").unwrap();
        let (guide, shortcuts) = guide.split_once("</details>").unwrap();
        let (resting, help) = intro.split_once("<div class=\"help\">").unwrap();
        assert!(resting.contains("<h1>New Tab</h1>"));
        assert!(resting.contains("Type a web address in the bar above"));
        assert!(resting.contains("min-block-size: 100vh"));
        assert!(resting.contains("align-content: start"));
        assert!(help.trim().is_empty());
        assert!(
            guide
                .trim_start()
                .starts_with("<summary>Quick start</summary>")
        );
        assert!(guide.contains("Find an open tab."));
        assert!(guide.contains("Find a phrase."));
        assert!(!guide.contains("<details"));
        assert!(!WELCOME_HTML.contains("Type a search or"));
        assert!(shortcuts.contains("<h2 id=\"shortcuts\">Browser shortcuts</h2>"));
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
