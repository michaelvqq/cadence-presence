#![cfg(target_os = "macos")]

use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    process::Command,
};

#[test]
fn approved_bundle_icon_is_required_and_copied() {
    let root = env!("CARGO_MANIFEST_DIR");
    let output = Command::new("python3")
        .args(["-c", r#"
import pathlib, plistlib, sys
root = pathlib.Path(sys.argv[1])
info = plistlib.loads((root / "packaging/macos/Info.plist").read_bytes())
assert info.get("CFBundleIconFile") == "cadence-presence-icon.icns", "missing approved icon reference"
script = (root / "scripts/build-macos.sh").read_text()
assert 'Contents/Resources' in script and 'cadence-presence-icon.icns' in script
"#, root])
        .output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn missing_python_fails_before_cargo_or_output_creation() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    fs::create_dir(root.join("scripts")).unwrap();
    fs::write(
        root.join("scripts/build-macos.sh"),
        include_str!("../scripts/build-macos.sh"),
    )
    .unwrap();
    let bin = root.join("bin");
    fs::create_dir(&bin).unwrap();
    for name in ["dirname", "uname"] {
        symlink(format!("/usr/bin/{name}"), bin.join(name)).unwrap();
    }
    let cargo = bin.join("cargo");
    fs::write(&cargo, "#!/bin/bash\necho cargo-was-called >&2\nexit 71\n").unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();
    let run = || {
        Command::new("/bin/bash")
            .arg(root.join("scripts/build-macos.sh"))
            .env("PATH", &bin)
            .output()
            .unwrap()
    };
    let output = run();
    assert!(!output.status.success());
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("Python 3"), "{error}");
    assert!(!error.contains("cargo-was-called"), "{error}");
    assert!(!root.join("target").exists());
    assert!(!root.join("dist").exists());

    // Existing output refusal remains the first actionable error.
    let bundle = root.join("dist/Cadence Presence.app");
    fs::create_dir_all(&bundle).unwrap();
    fs::write(bundle.join("keep"), "untouched").unwrap();
    let output = run();
    assert!(!output.status.success());
    assert!(String::from_utf8(output.stderr)
        .unwrap()
        .contains("Refusing to replace"));
    assert_eq!(
        fs::read_to_string(bundle.join("keep")).unwrap(),
        "untouched"
    );
}
