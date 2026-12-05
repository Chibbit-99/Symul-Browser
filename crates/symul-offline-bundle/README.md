# Synthetic offline bundle fixture

This standalone, unpublished crate is for trusted synthetic test data only.
Do not register it in the application's dependency graph, expose it as a
user-facing Save action, or use it for live pages, browser cache/profile data,
or user-supplied archives. It is not an HTML sanitizer or a no-network viewer.

The fixture caller supplies the HTML, source labels and every resource byte.
The crate makes no network requests and uses no browser storage. Source URLs
in reports are test data; they are not redacted or governed by cache,
authentication, or private-browsing policies. Some links may still leave the
bundle if followed. The fixture's removal rules cover selected synthetic
markup; they do not prove that arbitrary markup is inactive or cannot fetch.

Use only a fresh directory under a test-owned private scratch parent. The
writer refuses existing destinations but is not atomic, can leave partial
output on failure, and does not protect against concurrent filesystem changes
outside that trusted parent.

The Ubuntu Xvfb receiver stages fixed synthetic HTML, CSS and images, verifies
that reusing its output directory is rejected, then moves the bundle. Only
after the loopback fixture server is stopped does it open the bundle with the
dedicated CEF test executable. It checks the moved document URL, exact fixture
text and computed colors, the nested image reference, decoded image and selected
active-markup negative controls. This tests relocation and those controls, not
network isolation or production archive safety.

Rust 1.100.1 is the verified baseline for the standalone crate. The syntax used
includes Edition 2024 let chains; lower compiler versions are not declared.
The core crate has no dependencies and requires no CEF runtime. Standalone
tests can be run with `cargo +1.100.1 test --offline` in this directory.
