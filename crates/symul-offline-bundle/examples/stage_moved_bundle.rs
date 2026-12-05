//! Stages a synthetic multi-resource bundle on disk and moves it to a new
//! directory so browser/integration tests can verify moved-bundle behavior.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use symul_offline_bundle::{BundleInput, ResourceKind, SuppliedResource, build_bundle};

fn run() -> Result<(), String> {
    let mut args = env::args_os().skip(1);
    let raw_initial = args.next().ok_or("missing initial_dir argument")?;
    let raw_moved = args.next().ok_or("missing moved_dir argument")?;
    let initial_dir = PathBuf::from(raw_initial);
    let moved_dir = PathBuf::from(raw_moved);
    if args.next().is_some() {
        return Err(String::from("expected exactly two directory arguments"));
    }

    let doc_url = "https://viewer.example/open?doc=guide";
    let html = concat!(
        "<!doctype html><html><head>",
        "<meta charset=\"utf-8\">",
        "<title>Moved offline bundle</title>",
        "<base href=\"https://docs.example/releases/v2/guide/intro.html\">",
        "<meta http-equiv=\"refresh\" content=\"0;url=https://evil.example/\">",
        "<link rel=\"stylesheet\" href=\"../styles/main.css\">",
        "<script>window.__activeScriptRan = true; document.title = 'Script ran';</script>",
        "</head><body onload=\"window.__inlineHandlerRan = true\">",
        "<p id=\"saved-archive\">Archive styled through base and nested CSS</p>",
        "<div id=\"nested-card\">Nested card subresource</div>",
        "<img id=\"bundle-img\" src=\"media/badge.svg\" alt=\"Badge\">",
        "<a id=\"js-link\" href=\"javascript:window.__jsHrefRan=true\">Inert</a>",
        "</body></html>",
    );

    let main_css = "@import \"nested/card.css\";\nbody { margin: 0; }\n";
    let card_css = concat!(
        "@import \"../tokens/palette.css\";\n",
        "#nested-card {\n",
        "  background-color: rgb(21, 43, 65);\n",
        "  background-image: url(\"../../media/tile.svg\");\n",
        "}\n",
    );
    let palette_css = "#saved-archive { color: rgb(12, 34, 56); }\n";
    let badge_svg = concat!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\" ",
        "onload=\"window.__svgScriptRan=true\">",
        "<script>window.__svgScriptRan = true;</script>",
        "<rect width=\"24\" height=\"24\" fill=\"#123456\"/>",
        "</svg>",
    );
    let tile_svg = concat!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"8\" height=\"8\">",
        "<rect width=\"8\" height=\"8\" fill=\"#214365\"/>",
        "</svg>",
    );

    let resources = vec![
        SuppliedResource::css("https://docs.example/releases/v2/styles/main.css", main_css),
        SuppliedResource::css(
            "https://docs.example/releases/v2/styles/nested/card.css",
            card_css,
        ),
        SuppliedResource::css(
            "https://docs.example/releases/v2/styles/tokens/palette.css",
            palette_css,
        ),
        SuppliedResource::new(
            "https://docs.example/releases/v2/guide/media/badge.svg",
            ResourceKind::Svg,
            badge_svg.as_bytes(),
        ),
        SuppliedResource::new(
            "https://docs.example/releases/v2/media/tile.svg",
            ResourceKind::Svg,
            tile_svg.as_bytes(),
        ),
    ];

    let input = BundleInput::new(doc_url, html, &resources);
    let bundle = build_bundle(&input).map_err(|e| e.to_string())?;
    let written = bundle
        .write_to_dir(&initial_dir)
        .map_err(|e| e.to_string())?;

    if bundle.write_to_dir(&initial_dir).is_ok() {
        return Err(String::from("expected overwrite attempt to fail"));
    }

    fs::rename(&written.bundle_dir, &moved_dir).map_err(|e| e.to_string())?;
    if written.bundle_dir.exists() {
        return Err(String::from(
            "original bundle directory still exists after move",
        ));
    }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            eprintln!("stage_moved_bundle: {msg}");
            ExitCode::FAILURE
        }
    }
}
