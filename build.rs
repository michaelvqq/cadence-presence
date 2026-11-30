use std::{env, fs, path::PathBuf, process::Command};

fn executable_regular(path: &std::path::Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::symlink_metadata(path)
            .map(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        false
    }
}

fn main() {
    println!("cargo:rerun-if-changed=src/platform/media_query.m");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let target = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
    let arch = match target.as_str() {
        "aarch64" => "arm64",
        "x86_64" => "x86_64",
        _ => panic!("unsupported macOS native helper architecture"),
    };
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Cargo's OUT_DIR is <profile>/build/<package>/out, including target triples.
    let profile = out.ancestors().nth(3).unwrap();
    let helper = profile.join("cadence-media-query");
    // The sibling is a required Cargo output too: recover if a partial copy or
    // cleanup removed it while Cargo's OUT_DIR fingerprint remained cached.
    println!("cargo:rerun-if-changed={}", helper.display());
    let compiled = out.join("cadence-media-query");
    let mut command = Command::new("/usr/bin/clang");
    command.args([
        "-fobjc-arc",
        "-O2",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-arch",
        arch,
        "-framework",
        "Foundation",
        "-framework",
        "AppKit",
    ]);
    if let Ok(version) = env::var("MACOSX_DEPLOYMENT_TARGET") {
        command.arg(format!("-mmacosx-version-min={version}"));
    }
    println!("cargo:rerun-if-env-changed=MACOSX_DEPLOYMENT_TARGET");
    let status = command
        .arg("src/platform/media_query.m")
        .arg("-o")
        .arg(&compiled)
        .status()
        .expect("clang is required to build the macOS media helper");
    assert!(
        status.success(),
        "native macOS media helper compilation failed"
    );
    // Compile in OUT_DIR and preserve the sibling's mtime when bytes are equal.
    // A non-executable or symlinked sibling must also be repaired: the runtime
    // resolver rejects it, and a byte-identical copy would otherwise never fix it.
    let bytes = fs::read(&compiled).expect("read compiled native media helper");
    if !executable_regular(&helper) {
        match fs::remove_file(&helper) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => panic!(
                "cannot replace non-executable native media helper {}: {error}",
                helper.display()
            ),
        }
    }
    if fs::read(&helper).ok().as_deref() != Some(bytes.as_slice()) {
        fs::copy(&compiled, &helper).expect("place native media helper beside Cargo executable");
    }
}
