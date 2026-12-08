#!/usr/bin/env python3
"""Extend the already staged #118 refusal DLL with an unreachable Views witness."""
import hashlib
from pathlib import Path
import sys
import tomllib

PIN = {
    "diagnostics/windows/cef_first_window.rs": "33cbdc3dbeddd9852175659c4219ec98fb40f2ea",
    "src/linux/content_deck.rs": "a71da4b4b6c01b510d0c672cb6fe56acdd6c0c86",
    "src/linux/window_lifetime.rs": "b219666c9308a2e5d7d386b39f0cb306a4d38322",
    "crates/symul-chrome/Cargo.toml": "0e354e5bddcfd6864581e2724771b59ead5808e8",
    "crates/symul-chrome/src/lib.rs": "5b82801d8681d2b6e93623fbd6decc12618ba87a",
    "crates/symul-chrome/src/address_completion.rs": "61e072c83a9c644e6242eae37fb3a2aadbc06a6c",
    "crates/symul-chrome/src/address_suggestions.rs": "8e9a47c914eaefcb6773a5c4761dd10776cb2557",
    "crates/symul-chrome/src/appearance.rs": "638cca814311b3fe52ca3d19152b84cfce3b9221",
    "crates/symul-chrome/src/tab_pins.rs": "4dd8e45fdf9dd9eb7e9a5e2e22f0e3392ba226c9",
    "crates/symul-chrome/src/work_tab_set.rs": "46fcaead1d1c4fc1d52ce8dbc155f1392f779344",
}
INERT = "9df3da4e77acb6449100022fdfe938a7e1fee1bb"
MANIFEST = "7bb5a87b2cbe89241f620aa11abe6ff26c141aff"
LOCK = "3f52e7b8ad76b6f0ef94df7336e552fc7bd24857"
WITNESS = r'''//! Compile/link witness, deliberately unreachable from the refusal export.

use cef::*;
use symul_chrome::{Chrome, TabId};

#[path = "first_window.rs"]
pub(crate) mod first_window;

#[path = "native_deck.rs"]
mod native_deck;
#[allow(dead_code)]
#[path = "native_window_lifetime.rs"]
mod native_window_lifetime;

pub(crate) type LinkWitness = fn(
    &Window, &mut Client, &mut Client, &mut BrowserViewDelegate, &mut BrowserViewDelegate,
) -> Option<(TabId, TabId)>;

#[inline(never)]
pub(crate) fn shared_views(
    window: &Window,
    left_client: &mut Client,
    right_client: &mut Client,
    left_delegate: &mut BrowserViewDelegate,
    right_delegate: &mut BrowserViewDelegate,
) -> Option<(TabId, TabId)> {
    let mut lifetime = native_window_lifetime::WindowLifetime::default();
    let owner = lifetime.reserve_primary()?;
    if !lifetime.window_created(owner) {
        return None;
    }

    let deck = native_deck::build(owner.native_view_id()?)?;
    let layout = native_deck::layout(&deck)?;
    window.add_child_view(Some(&mut View::from(&deck)));

    let mut model = Chrome::default();
    let left_id = model.open_tab("compile witness A")?;
    let left_ticket = lifetime.reserve_browser(owner)?;
    let right_id = model.open_tab("compile witness B")?;
    let right_ticket = lifetime.reserve_browser(owner)?;

    let inert = CefString::from("about:blank");
    let settings = BrowserSettings::default();
    let left = browser_view_create(
        Some(left_client), Some(&inert), Some(&settings), None, None, Some(left_delegate),
    )?;
    let right = browser_view_create(
        Some(right_client), Some(&inert), Some(&settings), None, None, Some(right_delegate),
    )?;
    native_deck::mount(&deck, &layout, &left);
    native_deck::mount(&deck, &layout, &right);
    if !lifetime.browser_created(left_ticket, left.browser()?.identifier())
        || !lifetime.browser_created(right_ticket, right.browser()?.identifier())
        || !lifetime.window_installed(owner)
        || !model.activate_tab(left_id)
    {
        return None;
    }
    View::from(&right).set_visible(0);
    Some((left_id, right_id))
}
'''

def pinned(path, digest):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"expected a regular source: {path.name}")
    with path.open("rb") as stream:
        data = stream.read(1024 * 1024 + 1)
    if len(data) > 1024 * 1024:
        raise ValueError(f"file too large: {path.name}")
    data = data.replace(b"\r\n", b"\n")
    if hashlib.sha1(b"blob %d\0" % len(data) + data).hexdigest() != digest:
        raise ValueError(f"pin differs: {path.name}")
    return data

def exactly(text, before, after):
    if text.count(before) != 1:
        raise ValueError("expected one audited insertion site")
    return text.replace(before, after, 1)

def transform(manifest, lock, root):
    original_lock = tomllib.loads(lock)
    manifest = exactly(manifest, 'tempfile = "=3.27.0"\n',
                       'tempfile = "=3.27.0"\nsymul-chrome = { path = "../symul-chrome" }\n')
    root = exactly(root, 'mod preview {',
                   'mod compile_views;\n\n#[cfg(all(target_os = "windows", target_arch = "x86_64", target_env = "msvc"))]\nmod preview {')
    anchor = '        let _ = std::hint::black_box(delay_link_fixture_body as *const ());\n        74'
    extra = ('        let _ = std::hint::black_box(\n'
             '            crate::compile_views::shared_views as crate::compile_views::LinkWitness,\n'
             '        );\n'
             '        let _ = std::hint::black_box(\n'
             '            crate::compile_views::first_window::create_app as crate::compile_views::first_window::AppWitness,\n'
             '        );\n')
    root = exactly(root, anchor, anchor[:-len("        74")] + extra + "        74")
    stanza = '[[package]]\nname = "symul-windows-preview"\n'
    lock = exactly(lock, stanza, '[[package]]\nname = "symul-chrome"\nversion = "0.1.0"\n\n' + stanza)
    start = lock.index(stanza)
    end = lock.find('\n[[package]]', start + len(stanza))
    end = len(lock) if end < 0 else end
    lock = lock[:start] + exactly(lock[start:end], ' "tempfile",\n', ' "symul-chrome",\n "tempfile",\n') + lock[end:]
    updated_lock = tomllib.loads(lock)
    root_package = next(p for p in original_lock["package"] if p["name"] == "symul-windows-preview")
    root_package["dependencies"].insert(root_package["dependencies"].index("tempfile"), "symul-chrome")
    packages = original_lock["package"]
    packages.insert(packages.index(root_package), {"name": "symul-chrome", "version": "0.1.0"})
    if original_lock != updated_lock:
        raise ValueError("unexpected registry package or lock edge change")
    return manifest, lock, root

def main(checkout, candidate):
    if checkout.is_symlink() or candidate.is_symlink() or candidate.parent.is_symlink():
        raise ValueError("use separate, ordinary owned checkout and scratch parents")
    checkout, candidate = checkout.resolve(strict=True), candidate.resolve(strict=True)
    if checkout == candidate or checkout in candidate.parents or candidate.name != "symul-windows-preview":
        raise ValueError("candidate must be a separate #118 scratch symul-windows-preview")
    peer = candidate.parent / "symul-chrome"
    if peer.exists() or peer.is_symlink() or (candidate / "src").is_symlink():
        raise ValueError("unexpected preexisting peer or linked scratch source")
    inputs = {path: pinned(checkout / path, digest) for path, digest in PIN.items()}
    manifest, lock, lib = (candidate / "Cargo.toml", candidate / "Cargo.lock", candidate / "src/lib.rs")
    updated = transform(pinned(manifest, MANIFEST).decode(), pinned(lock, LOCK).decode(),
                        pinned(lib, INERT).decode())
    new = {
        candidate / "src/compile_views.rs": WITNESS.encode(),
        candidate / "src/first_window.rs": inputs["diagnostics/windows/cef_first_window.rs"],
        candidate / "src/native_deck.rs": inputs["src/linux/content_deck.rs"],
        candidate / "src/native_window_lifetime.rs": inputs["src/linux/window_lifetime.rs"],
    }
    new.update({peer / path.removeprefix("crates/symul-chrome/"): data
                for path, data in inputs.items() if path.startswith("crates/symul-chrome/")})
    if any(path.exists() or path.is_symlink() for path in new):
        raise ValueError("candidate already augmented")
    for path, content in new.items():
        path.parent.mkdir(exist_ok=True, parents=True)
        with path.open("xb") as stream:
            stream.write(content)
    for path, content in zip((manifest, lock, lib), updated):
        path.write_bytes(content.encode())
    print("Prepared compile-only Views witness; sole entry still refuses all execution.")

if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: stage-views.py PINNED_SYMUL_CHECKOUT AUDITED_SCRATCH/symul-windows-preview")
    try:
        main(Path(sys.argv[1]), Path(sys.argv[2]))
    except (OSError, ValueError) as error:
        raise SystemExit(str(error)) from None
