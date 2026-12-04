//! Dedicated Cargo test target. CEF starts on the process main thread.

use std::process::ExitCode;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
mod linux;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
fn main() -> ExitCode {
    use linux::history_fixture::{Exit, run};

    // Only the primary process reads fixture configuration, after CEF's
    // subprocess dispatch in the shared Linux entry.
    let outcome = run();
    match &outcome {
        Exit::Helper(_) => {}
        Exit::Verified => println!("Symul native history fixture verified after normal close."),
        Exit::Failed => eprintln!("Symul native history fixture did not verify."),
    }
    ExitCode::from(outcome.status())
}

#[cfg(not(all(test, target_os = "linux", feature = "desktop")))]
fn main() -> ExitCode {
    ExitCode::FAILURE
}
