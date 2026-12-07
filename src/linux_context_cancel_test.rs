//! Real CEF explicit pending-context cancellation witness; test only.

use std::process::ExitCode;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
mod linux;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
fn main() -> ExitCode {
    use linux::private_context_cancel_fixture::{Exit, run};

    match run(linux::run) {
        Exit::Helper(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Exit::Verified => {
            println!("Symul context cancel fixture: normal owner drained and CEF returned");
            ExitCode::SUCCESS
        }
        Exit::Failed => {
            eprintln!("Symul context cancel fixture did not verify.");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(all(test, target_os = "linux", feature = "desktop")))]
fn main() -> ExitCode {
    ExitCode::FAILURE
}
