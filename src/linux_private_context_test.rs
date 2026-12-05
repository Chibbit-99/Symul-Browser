//! Dedicated Linux test target. This is not a private-browsing entry point.

use std::process::ExitCode;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
mod private_context_fixture;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
fn main() -> ExitCode {
    match private_context_fixture::run() {
        private_context_fixture::Exit::Helper(status) => {
            ExitCode::from(u8::try_from(status).unwrap_or(1))
        }
        private_context_fixture::Exit::Verified => {
            println!("Symul synthetic web storage contexts verified after normal close.");
            ExitCode::SUCCESS
        }
        private_context_fixture::Exit::Failed => ExitCode::FAILURE,
    }
}

#[cfg(not(all(test, target_os = "linux", feature = "desktop")))]
fn main() -> ExitCode {
    ExitCode::FAILURE
}
