use symul::launch::{HomeConfigError, configured_home, destination, home_destination, start_page};

fn option(raw: &str) -> String {
    format!("--home-url={raw}")
}

#[test]
fn only_the_exact_option_configures_home_and_startup_stays_independent() {
    let configured = "--home-url=HTTPS://Example.test/home?q=1";
    let initial = "--start-url=http://127.0.0.1:4321/first";
    assert_eq!(configured_home([] as [&str; 0]).unwrap(), None);
    assert_eq!(
        configured_home([initial, "--homepage=https://ignored.test/"]).unwrap(),
        None
    );
    let args = [configured, initial];
    assert_eq!(
        configured_home(args).unwrap().unwrap().as_str(),
        "https://example.test/home?q=1"
    );
    assert_eq!(destination(args).unwrap(), "http://127.0.0.1:4321/first");
    assert_eq!(destination([configured]).unwrap(), start_page());
    assert_eq!(home_destination(Some(start_page())), None);
    assert_eq!(
        home_destination(Some("https://current.test/")),
        Some(start_page())
    );
}

#[test]
fn canonicalizes_ordinary_addresses_without_touching_valid_escaped_suffixes() {
    for (raw, expected) in [
        (
            "https://EXAMPLE.test:443/a%20b?q=%E2%82%AC#part",
            "https://example.test/a%20b?q=%E2%82%AC#part",
        ),
        ("http://127.0.0.1:4242/local", "http://127.0.0.1:4242/local"),
        ("http://[0:0:0:0:0:0:0:1]:4242", "http://[::1]:4242/"),
        ("http://localhost:4242/?n=1", "http://localhost:4242/?n=1"),
    ] {
        let address = configured_home([option(raw)]).unwrap().unwrap();
        assert_eq!(address.as_str(), expected);
    }
}

#[test]
fn rejects_missing_duplicate_and_redacts_error_values() {
    assert_eq!(
        configured_home(["--home-url"]),
        Err(HomeConfigError::MissingAddress)
    );
    assert_eq!(
        configured_home(["--home-url="]),
        Err(HomeConfigError::InvalidAddress)
    );
    assert_eq!(
        configured_home([
            "--home-url=https://one.test/",
            "--home-url=https://two.test/"
        ]),
        Err(HomeConfigError::DuplicateAddress)
    );
    let error = configured_home(["--home-url=https://login:secret@example.test/"]).unwrap_err();
    assert_eq!(error, HomeConfigError::InvalidAddress);
    assert!(!error.to_string().contains("secret"));
    assert!(!format!("{error:?}").contains("secret"));
}

#[test]
fn rejects_invalid_or_ambiguous_input_before_any_home_can_be_set() {
    for raw in [
        "example.test",
        "https:example.test",
        "https:///example.test",
        "https://",
        "file:///example",
        "data:text/plain,example",
        "blob:https://example.test/opaque",
        " http://example.test/",
        "https://exam\tple.test/",
        "https://example.test/a b",
        "https://example.test\\path",
        "https://example.test:0/",
        "https://example.test:65536/",
        "https://example.test:0443/",
        "https://example.test:/",
        "https://@example.test/",
        "https://login@example.test/",
        "https://%65xample.test/",
        "https://ｅxample.test/",
        "https://example．test/",
        "https://xn--e1afmkfd.test/",
        "https://example..test/",
        "https://-example.test/",
        "http://127.1/",
        "http://0177.0.0.1/",
        "http://0x7f000001/",
        "http://[::1]junk/",
        "https://example.test/%0a",
        "https://example.test/?q=%7F",
        "https://example.test/a%2",
        "https://example.test/a%gg",
    ] {
        assert_eq!(
            configured_home([option(raw)]),
            Err(HomeConfigError::InvalidAddress),
            "{raw:?}"
        );
    }
}

#[test]
fn bounds_both_input_and_canonical_output() {
    const LIMIT: usize = 8 * 1024;
    let root = "https://example.test/";
    let at_limit = format!("{root}{}", "x".repeat(LIMIT - root.len()));
    assert_eq!(
        configured_home([option(&at_limit)])
            .unwrap()
            .unwrap()
            .as_str()
            .len(),
        LIMIT
    );
    assert_eq!(
        configured_home([option(&format!("{at_limit}x"))]),
        Err(HomeConfigError::InvalidAddress)
    );
    let expanding = format!("https://example.test/?q={}", "'".repeat(LIMIT / 3));
    assert!(expanding.len() < LIMIT);
    assert!(url::Url::parse(&expanding).unwrap().as_str().len() > LIMIT);
    assert_eq!(
        configured_home([option(&expanding)]),
        Err(HomeConfigError::InvalidAddress)
    );
}

#[cfg(unix)]
#[test]
fn invalid_os_text_is_rejected_for_the_recognized_option_only() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    assert_eq!(
        configured_home([OsString::from_vec(
            b"--home-url=https://example.test/\xff".to_vec()
        )]),
        Err(HomeConfigError::InvalidAddress)
    );
    assert_eq!(
        configured_home([OsString::from_vec(b"--unrelated=\xff".to_vec())]).unwrap(),
        None
    );
}

#[cfg(windows)]
#[test]
fn rejects_unpaired_wide_surrogate_for_the_recognized_option() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;

    let mut malformed: Vec<u16> = "--home-url=https://example.test/".encode_utf16().collect();
    malformed.push(0xd800);
    assert_eq!(
        configured_home([OsString::from_wide(&malformed)]),
        Err(HomeConfigError::InvalidAddress)
    );
}
