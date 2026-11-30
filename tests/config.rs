use cadence_presence::config::{config_path, load, save, Config};
use cadence_presence::model::PlayerPreference;

#[test]
fn config_byte_limit_and_exact_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let boundary = format!("#{}", "x".repeat(65_535));
    std::fs::write(&path, &boundary).unwrap();
    assert!(load(&path).is_ok());
    std::fs::write(&path, format!("{boundary}x")).unwrap();
    let error = load(&path).unwrap_err().to_string();
    assert!(error.contains("65536") && error.contains(path.to_str().unwrap()));
    assert!(!error.contains("xxxx"));
    assert!(save(&path, &Config::default()).is_err());
    assert_eq!(std::fs::metadata(&path).unwrap().len(), 65_537);
}

#[test]
fn zero_padded_id_representation_is_bounded() {
    for id in [
        "000000000000000000001",
        &format!("{}1", "0".repeat(100_000)),
    ] {
        let config = Config {
            discord_application_id: Some(id.into()),
            ..Config::default()
        };
        assert!(config.validate().is_err());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn transport_id_representation_is_bounded() {
    use cadence_presence::presence::discord::DiscordTransport;
    let id = "000000000000000000001";
    assert!(DiscordTransport::new(id).is_err());
    assert!(DiscordTransport::with_socket_path(
        id,
        "/unused/synthetic.sock",
        std::time::Duration::from_secs(1)
    )
    .is_err());
}

#[cfg(target_os = "macos")]
#[test]
fn fifo_probe() {
    let Some(path) = std::env::var_os("CADENCE_TEST_FIFO") else {
        return;
    };
    let path = std::path::Path::new(&path);
    let result = if std::env::var_os("CADENCE_TEST_FIFO_SAVE").is_some() {
        save(path, &Config::default()).map(|_| ())
    } else {
        load(path).map(|_| ())
    };
    let error = result.unwrap_err().to_string();
    assert!(error.contains("regular file"), "{error}");
    assert!(std::fs::symlink_metadata(path)
        .unwrap()
        .file_type()
        .is_fifo());
    use std::os::unix::fs::FileTypeExt;
}

#[cfg(target_os = "macos")]
#[test]
fn fifo_load_and_save_reject_without_writer() {
    use std::{
        ffi::CString,
        os::unix::ffi::OsStrExt,
        time::{Duration, Instant},
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    // Also model replacement of a valid startup file before preference save.
    save(&path, &Config::default()).unwrap();
    std::fs::remove_file(&path).unwrap();
    let cpath = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: cpath is a live NUL-terminated isolated temporary path.
    assert_eq!(unsafe { libc::mkfifo(cpath.as_ptr(), 0o600) }, 0);
    for saving in [false, true] {
        let mut command = std::process::Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "fifo_probe", "--nocapture"])
            .env("CADENCE_TEST_FIFO", &path)
            .env_remove("CADENCE_TEST_FIFO_SAVE");
        if saving {
            command.env("CADENCE_TEST_FIFO_SAVE", "1");
        }
        let mut child = command.spawn().unwrap();
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            if start.elapsed() > Duration::from_secs(2) {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("FIFO operation blocked (saving={saving})");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn invalid_file_is_not_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "sharing_enabled = [").unwrap();
    let error = load(&path).unwrap_err();
    assert!(error.to_string().contains(path.to_str().unwrap()));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "sharing_enabled = ["
    );
}

#[test]
fn save_rejects_existing_malformed_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let before = b"sharing_enabled = [";
    std::fs::write(&path, before).unwrap();
    let result = save(&path, &Config::default());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(result.is_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn save_rejects_existing_invalid_id() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let before = b"discord_application_id = '0'\n";
    std::fs::write(&path, before).unwrap();
    let result = save(&path, &Config::default());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(result.is_err());
}

#[test]
fn save_rejects_file_corrupted_after_startup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    save(&path, &Config::default()).unwrap();
    let mut loaded = load(&path).unwrap();
    loaded.sharing_enabled = false;
    let before = b"player = 'unknown'\n";
    std::fs::write(&path, before).unwrap();
    let result = save(&path, &loaded);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(result.is_err());
}

#[test]
fn save_rejects_existing_non_utf8_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let before = b"\xff\xfe";
    std::fs::write(&path, before).unwrap();
    let result = save(&path, &Config::default());
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(result.is_err());
}

#[cfg(unix)]
#[test]
fn save_rejects_existing_unreadable_file() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let before = b"sharing_enabled = true\n";
    std::fs::write(&path, before).unwrap();
    let permissions = std::fs::metadata(&path).unwrap().permissions();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&path).is_ok() {
        // Privileged users can bypass permissions; this case cannot be exercised.
        std::fs::set_permissions(&path, permissions).unwrap();
        return;
    }
    let result = save(&path, &Config::default());
    std::fs::set_permissions(&path, permissions).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), before);
    assert!(result.is_err());
}

#[test]
fn default_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nested/config.toml");
    save(&path, &Config::default()).unwrap();
    let config = load(&path).unwrap();
    assert!(config.sharing_enabled);
    assert_eq!(config.player, PlayerPreference::Automatic);
    assert!(config.discord_application_id.is_none());
}

#[test]
fn missing_file_returns_defaults_without_creating_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("absent/config.toml");
    let config = load(&path).unwrap();
    assert!(config.sharing_enabled);
    assert_eq!(config.player, PlayerPreference::Automatic);
    assert!(config.discord_application_id.is_none());
    assert!(!path.parent().unwrap().exists());
}

#[test]
fn omitted_fields_use_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "sharing_enabled = false\n").unwrap();
    let config = load(&path).unwrap();
    assert!(!config.sharing_enabled);
    assert_eq!(config.player, PlayerPreference::Automatic);
    assert!(config.discord_application_id.is_none());
}

#[test]
fn invalid_ids_are_rejected_before_creating_directories() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("absent/config.toml");
    for id in [
        "",
        "0",
        "000",
        "-1",
        "+1",
        " 1",
        "1 ",
        "1a",
        "１２",
        "18446744073709551616",
    ] {
        let config = Config {
            discord_application_id: Some(id.into()),
            ..Config::default()
        };
        assert!(config.validate().is_err(), "accepted {id:?}");
        assert!(save(&path, &config).is_err(), "saved {id:?}");
        assert!(!path.parent().unwrap().exists());
    }
}

#[test]
fn valid_ids_include_nonzero_u64_boundaries_and_leading_zeroes() {
    for id in ["1", "0001", "18446744073709551615"] {
        assert!(Config {
            discord_application_id: Some(id.into()),
            ..Config::default()
        }
        .validate()
        .is_ok());
    }
    assert!(Config::default().validate().is_ok());
}

#[test]
fn invalid_values_and_unknown_fields_are_not_replaced_or_exposed_in_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    for text in [
        "unexpected_secret = 'do-not-log-this'",
        "discord_application_id = 'do-not-log-this'",
        "sharing_enabled = 'do-not-log-this'",
        "player = 'do-not-log-this'",
    ] {
        std::fs::write(&path, text).unwrap();
        let error = load(&path).unwrap_err();
        let diagnostic = format!("{error} {error:?}");
        assert!(diagnostic.contains(path.to_str().unwrap()));
        assert!(!diagnostic.contains("do-not-log-this"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    }
}

#[test]
fn player_values_are_snake_case_and_existing_file_is_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    save(&path, &Config::default()).unwrap();
    for (player, value) in [
        (PlayerPreference::Automatic, "automatic"),
        (PlayerPreference::AppleMusic, "apple_music"),
        (PlayerPreference::Spotify, "spotify"),
    ] {
        let config = Config {
            discord_application_id: Some("123456789".into()),
            sharing_enabled: false,
            player,
        };
        save(&path, &config).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(&format!("player = \"{value}\"")));
        let actual = load(&path).unwrap();
        assert_eq!(actual.player, player);
        assert!(!actual.sharing_enabled);
        assert_eq!(actual.discord_application_id.as_deref(), Some("123456789"));
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn invalid_save_preserves_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    save(&path, &Config::default()).unwrap();
    let before = std::fs::read(&path).unwrap();
    let config = Config {
        discord_application_id: Some("0".into()),
        ..Config::default()
    };
    assert!(save(&path, &config).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn blocked_parent_returns_contextual_errors_without_modification() {
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("blocked");
    std::fs::write(&parent, "keep").unwrap();
    let path = parent.join("config.toml");
    for error in [
        load(&path).unwrap_err(),
        save(&path, &Config::default()).unwrap_err(),
    ] {
        assert!(error.to_string().contains(path.to_str().unwrap()));
    }
    assert_eq!(std::fs::read_to_string(parent).unwrap(), "keep");
}

#[test]
fn directory_target_is_rejected_without_leaving_tempfiles() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::create_dir(&path).unwrap();
    assert!(load(&path).is_err());
    let error = save(&path, &Config::default()).unwrap_err();
    assert!(error.to_string().contains(path.to_str().unwrap()));
    assert!(path.is_dir());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn default_path_is_absolute_and_names_the_config_file() {
    let path = config_path().unwrap();
    assert!(path.is_absolute());
    assert_eq!(path.file_name().unwrap(), "config.toml");
}
