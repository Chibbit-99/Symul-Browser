//! Dedicated two-window lifetime witness; CEF starts on the main thread.

use std::process::ExitCode;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
mod linux;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
fn main() -> ExitCode {
    use linux::window_lifetime_fixture::{Exit, run};

    match run(linux::run) {
        Exit::Helper(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Exit::Verified => {
            println!("Symul multiwindow fixture: both drained and CEF returned");
            ExitCode::SUCCESS
        }
        Exit::Failed => {
            eprintln!("Symul multiwindow fixture did not verify.");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(all(test, target_os = "linux", feature = "desktop")))]
fn main() -> ExitCode {
    ExitCode::FAILURE
}
