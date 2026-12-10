//! Local dummy payload. Its controls are only for the integration tests.

use std::{
    env, fs,
    io::{self, Read},
    path::PathBuf,
    process::{self, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use symul_launcher::{READY, platform};

fn main() -> io::Result<()> {
    platform::ordinary_user()?;
    if env::args_os().nth(1).is_some_and(|arg| arg == "--reporter") {
        let _connection = platform::send(READY)?;
        thread::sleep(Duration::from_millis(400));
        return Ok(());
    }
    let profile = env::var_os("SYMUL_DUMMY_PROFILE")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("missing disposable profile"))?;
    let version = env::current_dir()?
        .file_name()
        .expect("bundle leaf")
        .to_string_lossy()
        .into_owned();
    let mode = fs::read_to_string("mode").unwrap_or_default();
    fs::write(profile.join("fixture-data"), &version)?;
    fs::write("last-profile", profile.to_string_lossy().as_bytes())?;
    if mode == "crash" {
        process::exit(71);
    }
    if mode == "peer" {
        let mut reporter = Command::new(env::current_exe()?)
            .arg("--reporter")
            .stdin(Stdio::null())
            .spawn()?;
        reporter.wait()?;
        return Err(io::Error::other("wrong peer test finished"));
    }
    if mode == "hold" {
        return io::copy(&mut io::stdin(), &mut io::sink()).map(|_| ());
    }
    if mode == "gate" {
        let start = Instant::now();
        while !std::path::Path::new("release-ready").is_file() {
            if start.elapsed() >= Duration::from_secs(6) {
                return Err(io::Error::other("test did not release the trial"));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    let _connection = platform::send(if mode == "wrong" { b"WRONG\n" } else { READY })?;
    let mut ignored = [0];
    io::stdin().read(&mut ignored)?;
    println!("opened {version} as an ordinary user");
    Ok(())
}
