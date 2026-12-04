use std::process::ExitCode;

#[cfg(all(feature = "desktop", target_os = "linux"))]
mod linux;

#[cfg(all(feature = "desktop", target_os = "linux"))]
fn main() -> ExitCode {
    match linux::run() {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(error) => {
            eprintln!("Symul: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(all(feature = "desktop", target_os = "linux")))]
fn main() -> ExitCode {
    eprintln!("Symul's desktop preview currently requires Linux and the desktop feature.");
    ExitCode::FAILURE
}
