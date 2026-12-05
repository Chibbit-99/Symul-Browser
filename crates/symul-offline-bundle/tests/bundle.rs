use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

use symul_offline_bundle::{
    BundleError, BundleInput, BundleLimits, BundledAsset, ResourceKind, SuppliedResource,
    build_bundle,
};

static NEXT_TEMP_ID: AtomicU64 = AtomicU64::new(1);

struct TempScratch {
    root: PathBuf,
}

impl TempScratch {
    fn new(prefix: &str) -> Self {
        let base = env::temp_dir();
        let pid = process::id();
        for _ in 0..256 {
            let seq = NEXT_TEMP_ID.fetch_add(1, Ordering::Relaxed);
            let root = base.join(format!("symul-offline-bundle-{prefix}-{pid}-{seq}"));
            if fs::create_dir(&root).is_ok() {
                return Self { root };
            }
        }
        panic!("could not allocate unique temp directory");
    }

    fn path(&self) -> &Path {
        &self.root
    }
}

impl Drop for TempScratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn find_asset<'a>(assets: &'a [BundledAsset], src: &str) -> &'a BundledAsset {
    assets.iter().find(|a| a.source_url == src).unwrap()
}

fn extract_quoted_after<'a>(haystack: &'a str, prefix: &str) -> Option<&'a str> {
    let idx = haystack.find(prefix)?;
    let rest = &haystack[idx + prefix.len()..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

#[test]
fn html_base_url_resolves_references_and_removes_base_elements() {
    let doc_url = "https://viewer.example/render?id=42";
    let html = concat!(
        "<!doctype html><html><head>",
        "<meta charset=\"utf-8\">",
        "<base href=\"https://docs.example/releases/v2/guide/intro.html\">",
        "<base href=\"https://ignored.example/other/\">",
        "<link rel=\"stylesheet\" href=\"../theme/site.css?v=1&amp;mode=day\" ",
        "integrity=\"sha384-stale\" crossorigin=\"anonymous\">",
        "<style>.hero { background-image: url(\"../art/banner.svg#top\"); }</style>",
        "</head><body>",
        "<img id=\"diagram\" src=\"figures/arch.svg\" ",
        "srcset=\"figures/arch.svg 1x, https://missing.example/2x.png 2x\">",
        "<div style=\"background-image: url(&quot;figures/arch.svg&quot;)\"></div>",
        "<a id=\"same\" href=\"#summary\">Summary</a>",
        "<a id=\"self\" href=\"https://viewer.example/render?id=42#part-2\">Part 2</a>",
        "<a id=\"rel\" href=\"../api/index.html#types\">API</a>",
        "</body></html>",
    );

    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"16\" height=\"16\"></svg>";
    let resources = vec![
        SuppliedResource::css(
            "https://docs.example/releases/v2/theme/site.css?v=1&mode=day",
            "body { color: rgb(12, 34, 56); }",
        ),
        SuppliedResource::new(
            "https://docs.example/releases/v2/art/banner.svg",
            ResourceKind::Svg,
            svg.as_bytes(),
        ),
        SuppliedResource::new(
            "https://docs.example/releases/v2/guide/figures/arch.svg",
            ResourceKind::Svg,
            svg.as_bytes(),
        ),
    ];

    let input = BundleInput::new(doc_url, html, &resources);
    let bundle = build_bundle(&input).unwrap();

    let expected_base = "https://docs.example/releases/v2/guide/intro.html";
    assert_eq!(bundle.report.effective_base_url, expected_base);
    assert_eq!(bundle.report.stripped_base_tags, 2);
    assert!(!bundle.html.to_ascii_lowercase().contains("<base"));
    assert!(!bundle.html.contains("integrity="));
    assert!(!bundle.html.contains("crossorigin="));
    assert!(bundle.html.contains("href=\"assets/res-0001.css\""));
    assert!(bundle.html.contains("url(\"assets/res-0002.svg#top\")"));
    assert!(bundle.html.contains("src=\"assets/res-0003.svg\""));
    assert!(bundle.html.contains("srcset=\"assets/res-0003.svg 1x\""));
    assert!(bundle.html.contains("url('assets/res-0003.svg')"));
    assert!(bundle.html.contains("id=\"same\" href=\"#summary\""));
    assert!(bundle.html.contains("id=\"self\" href=\"#part-2\""));
    let expected_api = "id=\"rel\" href=\"https://docs.example/releases/v2/api/index.html#types\"";
    assert!(bundle.html.contains(expected_api));
    assert_eq!(bundle.assets.len(), 3);
}

#[test]
fn nested_stylesheets_resolve_relative_urls_and_break_import_cycles() {
    let doc_url = "https://docs.example/v2/pages/overview.html";
    let html = concat!(
        "<!doctype html><meta charset=utf-8>",
        "<link rel=\"stylesheet\" href=\"../css/entry/main.css\">",
        "<p id=\"target\">Styled</p>",
    );

    let main_css = concat!(
        "/* @import \"ignored-in-comment.css\"; */\n",
        "@import \"../components/card.css\" screen;\n",
        "@import url(\"./cycle-a.css\");\n",
        "@import \"https://unbundled.example/missing.css\";\n",
        ".literal { content: \"url(do-not-touch.png)\"; }\n",
        ".missing-bg { background: rgb(1, 2, 3) url(\"/uncaptured.png\") no-repeat; }\n",
    );
    let card_css = concat!(
        "@import \"deep/tokens.css\";\n",
        ".card { background-image: url(\"../../media/card-bg.svg\"); }\n",
    );
    let tokens_css = concat!(
        "#target { color: rgb(12, 34, 56); ",
        "background-image: url(\"../../../../shared/dot.svg#mark\"); }\n",
    );
    let cycle_a = "@import \"cycle-b.css\"; .a { font-weight: 600; }";
    let cycle_b = "@import \"cycle-a.css\"; .b { font-style: italic; }";
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 4 4\"></svg>";

    let resources = vec![
        SuppliedResource::css("https://docs.example/v2/css/entry/main.css", main_css),
        SuppliedResource::css("https://docs.example/v2/css/components/card.css", card_css),
        SuppliedResource::css(
            "https://docs.example/v2/css/components/deep/tokens.css",
            tokens_css,
        ),
        SuppliedResource::css("https://docs.example/v2/css/entry/cycle-a.css", cycle_a),
        SuppliedResource::css("https://docs.example/v2/css/entry/cycle-b.css", cycle_b),
        SuppliedResource::new(
            "https://docs.example/v2/media/card-bg.svg",
            ResourceKind::Svg,
            svg.as_bytes(),
        ),
        SuppliedResource::new(
            "https://docs.example/shared/dot.svg",
            ResourceKind::Svg,
            svg.as_bytes(),
        ),
    ];

    let input = BundleInput::new(doc_url, html, &resources);
    let bundle = build_bundle(&input).unwrap();

    assert_eq!(bundle.report.omitted_cyclic_imports, 1);
    assert_eq!(bundle.assets.len(), 7);

    let main_asset = find_asset(&bundle.assets, "https://docs.example/v2/css/entry/main.css");
    let card_asset = find_asset(
        &bundle.assets,
        "https://docs.example/v2/css/components/card.css",
    );
    let tokens_asset = find_asset(
        &bundle.assets,
        "https://docs.example/v2/css/components/deep/tokens.css",
    );
    let card_bg_asset = find_asset(&bundle.assets, "https://docs.example/v2/media/card-bg.svg");
    let dot_asset = find_asset(&bundle.assets, "https://docs.example/shared/dot.svg");
    let cycle_b_asset = find_asset(
        &bundle.assets,
        "https://docs.example/v2/css/entry/cycle-b.css",
    );

    let main_out = std::str::from_utf8(&main_asset.bytes).unwrap();
    let expected_card_import = format!("@import \"{}\" screen;", card_asset.file_name);
    assert!(main_out.contains(&expected_card_import));
    assert!(main_out.contains("/* @import \"ignored-in-comment.css\"; */"));
    assert!(main_out.contains("content: \"url(do-not-touch.png)\""));
    assert!(main_out.contains("url(\"data:,\")"));
    assert!(!main_out.contains("unbundled.example"));

    let card_out = std::str::from_utf8(&card_asset.bytes).unwrap();
    let expected_tokens_import = format!("@import \"{}\";", tokens_asset.file_name);
    let expected_card_bg = format!("url(\"{}\")", card_bg_asset.file_name);
    assert!(card_out.contains(&expected_tokens_import));
    assert!(card_out.contains(&expected_card_bg));

    let tokens_out = std::str::from_utf8(&tokens_asset.bytes).unwrap();
    let expected_dot = format!("url(\"{}#mark\")", dot_asset.file_name);
    assert!(tokens_out.contains(&expected_dot));

    let cycle_b_out = std::str::from_utf8(&cycle_b_asset.bytes).unwrap();
    assert!(cycle_b_out.contains("/* omitted @import */"));
}

#[test]
fn bundle_continues_to_resolve_all_local_files_after_moving_directory() {
    let scratch = TempScratch::new("move");
    let staging = scratch.path().join("staging");
    let relocated_parent = scratch.path().join("relocated").join("folder with spaces");
    fs::create_dir_all(&staging).unwrap();
    fs::create_dir_all(&relocated_parent).unwrap();

    let doc_url = "https://portal.example/view";
    let html = concat!(
        "<!doctype html><html><head>",
        "<base href=\"https://cdn.example/docs/v4/pages/article.html\">",
        "<link rel=\"stylesheet\" href=\"../styles/root.css\">",
        "</head><body>",
        "<img id=\"pic\" src=\"../img/icon.png\">",
        "<p id=\"saved-archive\">Portable archive</p>",
        "</body></html>",
    );
    let root_css = "@import \"sub/leaf.css\"; body { margin: 0; }";
    let leaf_css = concat!(
        "#saved-archive { color: rgb(12, 34, 56); ",
        "background-image: url(\"../../img/pattern.svg\"); }",
    );
    let png_bytes: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
    let svg_bytes: &[u8] = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\"/>";

    let resources = vec![
        SuppliedResource::css("https://cdn.example/docs/v4/styles/root.css", root_css),
        SuppliedResource::css("https://cdn.example/docs/v4/styles/sub/leaf.css", leaf_css),
        SuppliedResource::new(
            "https://cdn.example/docs/v4/img/icon.png",
            ResourceKind::Png,
            png_bytes,
        ),
        SuppliedResource::new(
            "https://cdn.example/docs/v4/img/pattern.svg",
            ResourceKind::Svg,
            svg_bytes,
        ),
    ];

    let input = BundleInput::new(doc_url, html, &resources);
    let bundle = build_bundle(&input).unwrap();

    let original_dir = staging.join("saved-bundle");
    let written = bundle.write_to_dir(&original_dir).unwrap();
    assert!(written.entry_html.is_file());

    let moved_dir = relocated_parent.join("moved-bundle");
    fs::rename(&written.bundle_dir, &moved_dir).unwrap();
    assert!(!written.bundle_dir.exists());

    let moved_html_path = moved_dir.join("index.html");
    let moved_html = fs::read_to_string(&moved_html_path).unwrap();
    assert!(!moved_html.contains("http://"));
    assert!(!moved_html.contains("https://"));
    assert!(!moved_html.contains("file://"));
    assert!(!moved_html.contains("staging"));

    let css_rel = extract_quoted_after(&moved_html, "href=\"").unwrap();
    let img_rel = extract_quoted_after(&moved_html, "src=\"").unwrap();
    let moved_root_css_path = moved_dir.join(css_rel);
    let moved_img_path = moved_dir.join(img_rel);
    assert!(moved_root_css_path.is_file());
    assert_eq!(fs::read(&moved_img_path).unwrap(), png_bytes);

    let moved_root_css = fs::read_to_string(&moved_root_css_path).unwrap();
    let leaf_rel = extract_quoted_after(&moved_root_css, "@import \"").unwrap();
    let css_dir = moved_root_css_path.parent().unwrap();
    let moved_leaf_css_path = css_dir.join(leaf_rel);
    assert!(moved_leaf_css_path.is_file());

    let moved_leaf_css = fs::read_to_string(&moved_leaf_css_path).unwrap();
    let pattern_rel = extract_quoted_after(&moved_leaf_css, "url(\"").unwrap();
    let leaf_dir = moved_leaf_css_path.parent().unwrap();
    let moved_pattern_path = leaf_dir.join(pattern_rel);
    assert!(moved_pattern_path.is_file());
    assert!(moved_leaf_css.contains("rgb(12, 34, 56)"));
}

#[test]
fn active_scripts_handlers_frames_and_obfuscated_urls_are_stripped() {
    let doc_url = "https://example.com/article";
    let html = concat!(
        "<!doctype html><html><head>",
        "<meta charset=\"utf-8\">",
        "<meta http-equiv=\"refresh\" content=\"0;url=https://evil.example/\">",
        "<title>1 < 2 &amp; safe <script>not-a-tag</script></title>",
        "<script>window.pwned = true;</script>",
        "<script><!--\n<script>nested()</script>\nwindow.escaped = 1;\n--></script>",
        "</head><body onload=\"evil()\" ONCLICK='bad()'>",
        "<iframe src=\"https://evil.example/frame\" srcdoc=\"<script>x()</script>\"></iframe>",
        "<object data=\"https://evil.example/plugin.swf\"><span>fallback</span></object>",
        "<embed src=\"https://evil.example/embed.swf\">",
        "<form action=\"https://evil.example/steal\"><button formaction=\"javascript:x()\">",
        "Submit</button></form>",
        "<a id=\"js1\" href=\"javascript:alert(1)\">JS1</a>",
        "<a id=\"js2\" href=\"&#106;avascript:alert(2)\">JS2</a>",
        "<a id=\"js3\" href=\"javascript&colon;alert(3)\">JS3</a>",
        "<a id=\"js4\" href=\"java&#x09;script:alert(4)\">JS4</a>",
        "<a id=\"mail\" href=\"mailto:info@example.com\" ping=\"https://track.example/p\">Mail</a>",
        "<img src=\"badge.svg\" onerror=\"alert(5)\">",
        "</body></html>",
    );

    let dirty_svg = concat!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" onload=\"svgEvil()\">",
        "<script>alert('svg')</script>",
        "<foreignObject><iframe></iframe></foreignObject>",
        "<rect width=\"10\" height=\"10\" fill=\"#123456\"/>",
        "</svg>",
    );
    let resources = vec![SuppliedResource::new(
        "https://example.com/badge.svg",
        ResourceKind::Svg,
        dirty_svg.as_bytes(),
    )];

    let input = BundleInput::new(doc_url, html, &resources);
    let bundle = build_bundle(&input).unwrap();

    assert_eq!(bundle.report.stripped_scripts, 3);
    assert!(bundle.report.stripped_active_elements >= 5);
    assert!(bundle.report.stripped_event_attributes >= 4);
    assert!(bundle.report.neutralized_urls >= 6);

    assert!(!bundle.html.contains("window.pwned"));
    assert!(!bundle.html.contains("window.escaped"));
    assert!(!bundle.html.contains("<iframe"));
    assert!(!bundle.html.contains("<object"));
    assert!(!bundle.html.contains("<embed"));
    assert!(!bundle.html.contains("http-equiv"));
    assert!(!bundle.html.to_ascii_lowercase().contains("onload="));
    assert!(!bundle.html.to_ascii_lowercase().contains("onclick="));
    assert!(!bundle.html.to_ascii_lowercase().contains("onerror="));
    assert!(!bundle.html.to_ascii_lowercase().contains("javascript"));
    assert!(!bundle.html.contains("action="));
    assert!(!bundle.html.contains("ping="));
    assert!(bundle.html.contains("<meta charset=\"utf-8\">"));
    assert!(
        bundle
            .html
            .contains("<title>1 < 2 &amp; safe <script>not-a-tag</script></title>")
    );
    assert!(bundle.html.contains("id=\"js1\">JS1</a>"));
    assert!(bundle.html.contains("id=\"js2\">JS2</a>"));
    assert!(bundle.html.contains("id=\"js3\">JS3</a>"));
    assert!(bundle.html.contains("id=\"js4\">JS4</a>"));
    assert!(bundle.html.contains("href=\"mailto:info@example.com\""));

    let cleaned_svg = std::str::from_utf8(&bundle.assets[0].bytes).unwrap();
    assert!(!cleaned_svg.to_ascii_lowercase().contains("<script"));
    assert!(!cleaned_svg.to_ascii_lowercase().contains("onload"));
    assert!(!cleaned_svg.to_ascii_lowercase().contains("foreignobject"));
    assert!(cleaned_svg.contains("<rect width=\"10\" height=\"10\""));
}

#[test]
fn writer_never_overwrites_existing_files_or_directories() {
    let scratch = TempScratch::new("no-overwrite");
    let input = BundleInput::new("https://example.com/", "<p>Hello</p>", &[]);
    let bundle = build_bundle(&input).unwrap();

    let existing_file = scratch.path().join("already-a-file");
    fs::write(&existing_file, b"keep-me").unwrap();
    let err_file = bundle.write_to_dir(&existing_file).unwrap_err();
    assert!(matches!(err_file, BundleError::DestinationExists(_)));
    assert_eq!(fs::read(&existing_file).unwrap(), b"keep-me");

    let existing_dir = scratch.path().join("already-a-dir");
    fs::create_dir(&existing_dir).unwrap();
    let sentinel = existing_dir.join("index.html");
    fs::write(&sentinel, b"original-index").unwrap();
    let err_dir = bundle.write_to_dir(&existing_dir).unwrap_err();
    assert!(matches!(err_dir, BundleError::DestinationExists(_)));
    assert_eq!(fs::read(&sentinel).unwrap(), b"original-index");

    let traversal = scratch.path().join("..").join("escaped-bundle");
    let err_trav = bundle.write_to_dir(&traversal).unwrap_err();
    assert!(matches!(err_trav, BundleError::InvalidDestination(_)));

    let missing_parent = scratch.path().join("missing-parent").join("bundle");
    let err_missing = bundle.write_to_dir(&missing_parent).unwrap_err();
    assert!(matches!(err_missing, BundleError::InvalidDestination(_)));
}

#[test]
fn limits_and_url_policy_reject_invalid_inputs() {
    let file_doc = BundleInput::new("file:///tmp/index.html", "<p>x</p>", &[]);
    let file_err = build_bundle(&file_doc).unwrap_err();
    assert!(matches!(file_err, BundleError::InvalidDocumentUrl));

    let cred_doc = BundleInput::new("https://user:secret@example.com/", "<p>x</p>", &[]);
    let cred_err = build_bundle(&cred_doc).unwrap_err();
    assert!(matches!(cred_err, BundleError::InvalidDocumentUrl));

    let dup = vec![
        SuppliedResource::css("https://example.com:443/a.css", "p {}"),
        SuppliedResource::css("https://EXAMPLE.com/a.css", "p {}"),
    ];
    let dup_input = BundleInput::new("https://example.com/", "<p>x</p>", &dup);
    let dup_err = build_bundle(&dup_input).unwrap_err();
    assert!(matches!(dup_err, BundleError::DuplicateResourceUrl(_)));

    let bad_utf8 = vec![SuppliedResource::new(
        "https://example.com/bad.css",
        ResourceKind::Css,
        vec![0xff, 0xfe],
    )];
    let bad_html = "<link rel=\"stylesheet\" href=\"/bad.css\">";
    let bad_input = BundleInput::new("https://example.com/", bad_html, &bad_utf8);
    let bad_err = build_bundle(&bad_input).unwrap_err();
    assert!(matches!(bad_err, BundleError::InvalidUtf8Resource(_)));

    let mut small_limits = BundleInput::new("https://example.com/", "<p>0123456789</p>", &[]);
    small_limits.limits = BundleLimits {
        max_html_bytes: 5,
        ..BundleLimits::default()
    };
    let limit_err = build_bundle(&small_limits).unwrap_err();
    assert!(matches!(
        limit_err,
        BundleError::LimitExceeded("HTML byte size")
    ));
}
