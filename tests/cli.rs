use std::{
    path::Path,
    process::{Command, Output},
};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_cadence-presence"))
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn help_is_non_gui_and_does_not_read_or_write_config() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("absent.toml");
    let output = run(&["--config", path.to_str().unwrap(), "--help"]);
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).unwrap();
    for text in ["Cadence Presence", "--config", "--check-config", "--help"] {
        assert!(help.contains(text), "{help}");
    }
    assert!(!path.exists());
}

#[test]
fn check_config_reports_detection_only_without_creating_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("absent.toml");
    let output = run(&["--config", path.to_str().unwrap(), "--check-config"]);
    assert!(output.status.success());
    assert!(String::from_utf8(output.stdout)
        .unwrap()
        .contains("detection only"));
    assert!(!path.exists());
}

#[test]
fn malformed_config_stops_startup_without_overwriting_or_leaking_input() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("invalid.toml");
    let contents = "private_input = [";
    std::fs::write(&path, contents).unwrap();
    for args in [
        vec!["--config", path.to_str().unwrap()],
        vec!["--check-config", "--config", path.to_str().unwrap()],
    ] {
        let output = run(&args);
        assert!(!output.status.success());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("invalid TOML"));
        assert!(error.contains("check syntax"));
        assert!(!error.contains("private_input"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
    }
}

#[test]
fn valid_config_check_does_not_echo_id_or_modify_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("valid.toml");
    let contents = "discord_application_id = '123456789'\nsharing_enabled = false\n";
    std::fs::write(&path, contents).unwrap();
    let output = run(&["--config", path.to_str().unwrap(), "--check-config"]);
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("valid"));
    assert!(!text.contains("123456789"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);
}

#[test]
fn bad_arguments_fail_actionably_before_startup() {
    for args in [
        vec!["--config"],
        vec!["--unknown"],
        vec!["--config", "a", "--config", "b"],
    ] {
        let output = run(&args);
        assert!(!output.status.success());
        assert!(String::from_utf8(output.stderr).unwrap().contains("--help"));
    }
    assert!(!Path::new("--help").exists());
}
