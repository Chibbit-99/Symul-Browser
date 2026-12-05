use std::{fs, path::PathBuf};

use symul::launch::{self, LaunchError};
use url::Url;

fn fixture_path(relative: &str) -> PathBuf {
    let mut root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for segment in relative.split('/') {
        root.push(segment);
    }
    root
}

fn read_lf(relative: &str) -> String {
    let raw = fs::read_to_string(fixture_path(relative)).unwrap();
    raw.replace("\r\n", "\n")
}

#[test]
fn offline_save_fixture_and_sibling_control_differ_only_in_stylesheet_href() {
    let http_html = read_lf("tests/fixtures/offline-save/http/index.html");
    let control_html = read_lf("tests/fixtures/offline-save/control/index.html");
    let http_css = read_lf("tests/fixtures/offline-save/http/saved.css");
    let control_css = read_lf("tests/fixtures/offline-save/control/saved.css");
    let rule = "#saved-archive { color: rgb(12, 34, 56); }";

    assert_eq!(http_css.trim(), rule);
    assert_eq!(http_css, control_css);
    assert!(http_html.contains("<link rel=stylesheet href=/saved.css>"));
    assert!(control_html.contains("<link rel=stylesheet href=\"saved.css\">"));
    let rewritten = http_html.replace("href=/saved.css", "href=\"saved.css\"");
    assert_eq!(rewritten, control_html);
    assert!(control_html.contains("Complete HTML offline"));
    assert!(control_html.contains("Complete HTML missing style"));
}

#[test]
fn product_launch_policy_rejects_direct_file_control_url() {
    let path = fixture_path("tests/fixtures/offline-save/control/index.html");
    let control = path.canonicalize().unwrap();
    let file_url = Url::from_file_path(&control).unwrap();
    assert_eq!(file_url.scheme(), "file");
    let arg = format!("--start-url={file_url}");
    let outcome = launch::destination([arg]);
    assert_eq!(outcome, Err(LaunchError::InvalidAddress));
}
