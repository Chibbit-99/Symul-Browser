use std::{env, fs, path::PathBuf, process::Command};

fn main() {
    for path in [
        "native/entry.cc",
        "native/runtime_pin.h",
        "native/cef_export_table_abi.c",
        "native/installer_config.json",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    println!("cargo:rerun-if-env-changed=CEF_PATH");
    println!("cargo:rerun-if-env-changed=SYMUL_BUILD_COMMIT");
    println!("cargo:rerun-if-env-changed=SYMUL_WINDOWS_PUBLISHER_SHA1");
    if env::var("TARGET").as_deref() != Ok("x86_64-pc-windows-msvc") {
        return;
    }
    if env::var_os("CARGO_FEATURE_TYPECHECK").is_some() {
        // No native object is linked in the source-only cross-check.
        return;
    }
    assert_eq!(
        env::var("PROFILE").as_deref(),
        Ok("release"),
        "use a Release CEF build"
    );
    let features = env::var("CARGO_CFG_TARGET_FEATURE").unwrap_or_default();
    assert!(
        features.split(',').any(|feature| feature == "crt-static"),
        "use -C target-feature=+crt-static"
    );
    let sdk =
        PathBuf::from(env::var_os("CEF_PATH").expect("set CEF_PATH to the pinned Windows SDK"));
    assert!(
        sdk.is_absolute() && sdk.join("include/cef_sandbox_win.h").is_file(),
        "set CEF_PATH to the exact staged SDK directory"
    );
    let publisher = env::var("SYMUL_WINDOWS_PUBLISHER_SHA1")
        .expect("set the approved publisher certificate SHA-1 thumbprint");
    assert!(
        publisher.len() == 40
            && publisher
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b)),
        "use exactly 40 uppercase hexadecimal characters for the publisher thumbprint"
    );
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo output directory"));
    fs::write(
        out.join("publisher.h"),
        format!("constexpr char kPublisherThumbprint[] = \"{publisher}\";\n"),
    )
    .expect("write generated publisher pin");
    cc::Build::new()
        .cpp(true)
        .std("c++20")
        .static_crt(true)
        .define("CEF_API_VERSION", "15800")
        .include(&sdk)
        .include(&out)
        .file("native/entry.cc")
        .compile("symul_cef_entry");
    cc::Build::new()
        .std("c11")
        .static_crt(true)
        .define("CEF_API_VERSION", "15800")
        .include(&sdk)
        .file("native/cef_export_table_abi.c")
        .compile("symul_cef_abi");
    let input = out.join("installer_config.rc");
    fs::copy(
        "native/installer_config.json",
        out.join("installer_config.json"),
    )
    .expect("stage CEF configuration");
    fs::write(
        &input,
        "CEF_INSTALLER_CONFIG RCDATA \"installer_config.json\"\r\n",
    )
    .expect("write CEF resource definition");
    let resource = out.join("installer_config.res");
    let status = Command::new("rc.exe")
        .current_dir(&out)
        .arg("/nologo")
        .arg("/fo")
        .arg(&resource)
        .arg(&input)
        .status()
        .expect("run rc.exe from the x64 Visual Studio developer shell");
    assert!(
        status.success(),
        "could not embed CEF installer configuration"
    );
    println!("cargo:rustc-link-arg={}", resource.display());
    println!("cargo:rustc-link-arg=/DELAYLOAD:libcef.dll");
    for library in ["wintrust", "crypt32", "bcrypt", "shell32", "delayimp"] {
        println!("cargo:rustc-link-lib={library}");
    }
}
