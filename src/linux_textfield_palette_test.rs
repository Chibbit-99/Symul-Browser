//! Dedicated synthetic CEF Textfield palette witness. Not a Symul launch mode.

use std::process::ExitCode;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
#[path = "linux/textfield_palette_fixture.rs"]
mod textfield_palette_fixture;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
fn main() -> ExitCode {
    ExitCode::from(textfield_palette_fixture::run())
}

#[cfg(not(all(test, target_os = "linux", feature = "desktop")))]
fn main() -> ExitCode {
    ExitCode::FAILURE
}
