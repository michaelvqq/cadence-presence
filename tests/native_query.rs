#![cfg(target_os = "macos")]

use std::process::Command;

#[test]
fn native_real_send_and_synthetic_regressions() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(
        root.join("src/platform/media_query.m").exists(),
        "native query boundary is missing"
    );
    let temp = tempfile::tempdir().unwrap();
    let binary = temp.path().join("native-query-tests");
    let compiled = Command::new("/usr/bin/clang")
        .args([
            "-fobjc-arc",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-framework",
            "Foundation",
            "-framework",
            "AppKit",
        ])
        .arg(root.join("tests/fixtures/native_query_tests.m"))
        .arg("-o")
        .arg(&binary)
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    // Test executable has a process-local alarm; it never discovers installed players.
    let result = Command::new(binary).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        String::from_utf8(result.stdout).unwrap().trim(),
        "native synthetic regressions passed"
    );
}
