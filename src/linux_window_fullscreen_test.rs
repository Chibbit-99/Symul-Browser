//! Dedicated synthetic fullscreen acceptance target.

use std::process::ExitCode;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
mod linux;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
fn main() -> ExitCode {
    match linux::window_fullscreen_fixture::run(linux::run) {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(error) => {
            eprintln!("Fullscreen fixture: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(all(test, target_os = "linux", feature = "desktop")))]
fn main() -> ExitCode {
    ExitCode::FAILURE
}
