//! Dedicated synthetic test. CEF runs on the process main thread.

use std::process::ExitCode;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
mod linux;

#[cfg(all(test, target_os = "linux", feature = "desktop"))]
fn main() -> ExitCode {
    use linux::offline_save_fixture::{Exit, run};

    let outcome = run();
    match &outcome {
        Exit::Helper(_) => {}
        Exit::Verified => println!("Symul offline save fixture verified after normal close."),
        Exit::Failed => eprintln!("Symul offline save fixture did not verify."),
    }
    ExitCode::from(outcome.status())
}

#[cfg(not(all(test, target_os = "linux", feature = "desktop")))]
fn main() -> ExitCode {
    ExitCode::FAILURE
}
