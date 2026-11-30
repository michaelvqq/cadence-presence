//! Read-only player queries. Call `poll` on a worker, not the UI event loop.

use std::{
    io::{self, Read},
    os::unix::process::CommandExt,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use serde::Deserialize;
use serde_json::Value;

use super::{MediaError, MediaSource};
use crate::model::{PlaybackState, Player, Snapshot};

const HELPER_NAME: &str = "cadence-media-query";
const QUERY_TIMEOUT: Duration = Duration::from_secs(3);
const CAPTURE_LIMIT: usize = 64 * 1024;

pub struct MacMediaSource;

/// Public iTunes Search lookup for cover artwork. Read-only, no credentials.
#[cfg(target_os = "macos")]
pub struct ItunesCover;

#[cfg(target_os = "macos")]
impl crate::cover::CoverSource for ItunesCover {
    fn artwork_url(&mut self, snapshot: &Snapshot) -> Option<String> {
        let body = http_get(&crate::cover::search_url(snapshot))?;
        crate::cover::parse_artwork(&body, snapshot)
    }
}

/// Bounded HTTPS GET using the system curl; never through a shell.
#[cfg(target_os = "macos")]
fn http_get(url: &str) -> Option<String> {
    let (command, config) = curl_invocation(url);
    let output = run_bounded_with_input(
        command,
        Some(config.as_bytes()),
        Duration::from_secs(3),
        CAPTURE_LIMIT,
        |_, _| Ok(()),
    )
    .ok()?;
    if !output.success || output.stdout.exceeded || output.stderr.exceeded {
        return None;
    }
    String::from_utf8(output.stdout.bytes).ok()
}

/// `-q` must be first so a user `.curlrc` cannot weaken TLS or redirect output.
/// Passing the URL through stdin config keeps track metadata out of `ps` output.
#[cfg(target_os = "macos")]
fn curl_invocation(url: &str) -> (Command, String) {
    let mut command = Command::new("/usr/bin/curl");
    command.args([
        "-q",
        "--silent",
        "--show-error",
        "--fail",
        "--max-time",
        "2",
        "--connect-timeout",
        "1",
        "--proto",
        "=https",
        "--max-filesize",
        "262144",
        "--config",
        "-",
    ]);
    // The URL is percent-encoded ASCII with no quotes or backslashes.
    let config = format!("url = \"{url}\"\n");
    (command, config)
}

impl MediaSource for MacMediaSource {
    fn poll(&mut self) -> Vec<Result<Snapshot, MediaError>> {
        poll_with(|player| {
            let executable = std::env::current_exe().map_err(|_| {
                MediaError::QueryFailed(player, "cannot locate native media helper".into())
            })?;
            let helper = helper_path(&executable).ok_or_else(|| {
                MediaError::QueryFailed(
                    player,
                    "native media helper missing or not executable; delete it and rebuild, or reinstall the complete Cadence bundle"
                        .into(),
                )
            })?;
            let mut command = Command::new(helper);
            command.arg(match player {
                Player::AppleMusic => "music",
                Player::Spotify => "spotify",
            });
            query_output(player, run_bounded(command, QUERY_TIMEOUT, CAPTURE_LIMIT))
        })
    }
}

// Identical sibling layout for Cargo debug/release and Contents/MacOS. No
// manifest/temp/PATH fallback is embedded in the executable.
fn helper_path(executable: &std::path::Path) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let helper = executable.parent()?.join(HELPER_NAME);
    let metadata = std::fs::symlink_metadata(&helper).ok()?;
    (metadata.is_file() && metadata.permissions().mode() & 0o111 != 0).then_some(helper)
}

fn poll_with(
    mut query: impl FnMut(Player) -> Result<Option<Snapshot>, MediaError>,
) -> Vec<Result<Snapshot, MediaError>> {
    [Player::AppleMusic, Player::Spotify]
        .into_iter()
        .filter_map(|player| query(player).transpose())
        .collect()
}

#[derive(Deserialize)]
struct WireSnapshot {
    running: bool,
    state: Option<String>,
    title: Option<String>,
    #[serde(default)]
    artist: Option<String>,
    #[serde(default)]
    album: Option<String>,
    #[serde(default)]
    position: Value,
    #[serde(default)]
    duration: Value,
    #[serde(default)]
    observed_at_unix_seconds: Value,
}

/// Decode one player's JSON, normalizing Spotify milliseconds at the boundary.
pub fn decode_snapshot(player: Player, json: &str) -> Result<Option<Snapshot>, MediaError> {
    let invalid = |message: &str| MediaError::InvalidOutput(player, message.to_owned());
    let wire: WireSnapshot =
        serde_json::from_str(json).map_err(|_| invalid("malformed player JSON"))?;
    if !wire.running {
        return Ok(None);
    }
    let state = match wire.state.as_deref() {
        Some("playing") => PlaybackState::Playing,
        Some("paused") => PlaybackState::Paused,
        Some("stopped") => return Ok(None),
        _ => return Err(invalid("missing or unknown playback state")),
    };
    let title = wire.title.ok_or_else(|| invalid("missing track title"))?;
    let timing = |value: &Value| value.as_f64().filter(|n| n.is_finite() && *n >= 0.0);
    let duration_seconds = timing(&wire.duration).map(|duration| match player {
        Player::Spotify => duration / 1000.0,
        Player::AppleMusic => duration,
    });
    Ok(Some(Snapshot {
        player,
        state,
        title,
        artist: wire.artist.unwrap_or_default(),
        album: wire.album.unwrap_or_default(),
        position_seconds: timing(&wire.position),
        duration_seconds,
        observed_at_unix_seconds: timing(&wire.observed_at_unix_seconds)
            .filter(|seconds| *seconds < i64::MAX as f64)
            .map(|seconds| seconds.floor() as i64),
    }))
}

#[derive(Debug)]
struct Capture {
    bytes: Vec<u8>,
    exceeded: bool,
}

fn capture(mut stream: impl Read, limit: usize) -> io::Result<Capture> {
    let mut bytes = Vec::new();
    let mut exceeded = false;
    let mut chunk = [0; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => return Ok(Capture { bytes, exceeded }),
            Ok(count) => {
                let remaining = limit.saturating_sub(bytes.len());
                bytes.extend_from_slice(&chunk[..count.min(remaining)]);
                exceeded |= count > remaining;
                // Discard overflow but keep draining both pipes until EOF.
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

#[derive(Debug)]
enum RunError {
    Timeout,
    Io(io::Error),
}

impl From<io::Error> for RunError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Debug)]
struct RunOutput {
    success: bool,
    stdout: Capture,
    stderr: Capture,
}

/// Own immediately after spawn. Move into the scope closure so unwinding drops
/// this guard before `thread::scope` performs its implicit reader joins.
struct ChildCleanup(Option<Child>);

impl ChildCleanup {
    fn child(&mut self) -> &mut Child {
        self.0.as_mut().expect("child cleanup has not finished")
    }

    fn terminate(&mut self) -> io::Result<ExitStatus> {
        let mut child = self.0.take().expect("child cleanup runs once");
        // Kill ordinary descendants even if the direct child already exited.
        // SAFETY: process_group(0) created a dedicated group with ID = child PID.
        unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
        // Child::kill does not signal a PID already reaped by try_wait.
        let _ = child.kill();
        child.wait()
    }
}

impl Drop for ChildCleanup {
    fn drop(&mut self) {
        if self.0.is_some() {
            let _ = self.terminate();
        }
    }
}

fn run_bounded(command: Command, timeout: Duration, limit: usize) -> Result<RunOutput, RunError> {
    run_bounded_with_input(command, None, timeout, limit, |_, _| Ok(()))
}

fn run_bounded_with_input(
    command: Command,
    stdin_payload: Option<&[u8]>,
    timeout: Duration,
    limit: usize,
    before_reader: impl FnMut(usize, u32) -> io::Result<()>,
) -> Result<RunOutput, RunError> {
    run_bounded_with_readers(command, stdin_payload, timeout, limit, before_reader)
}

fn run_bounded_with_readers(
    mut command: Command,
    stdin_payload: Option<&[u8]>,
    timeout: Duration,
    limit: usize,
    mut before_reader: impl FnMut(usize, u32) -> io::Result<()>,
) -> Result<RunOutput, RunError> {
    let started = Instant::now();
    command
        .process_group(0)
        .stdin(if stdin_payload.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let child = ChildCleanup(Some(command.spawn()?));
    thread::scope(move |scope| {
        let mut child = child;
        if let Some(payload) = stdin_payload {
            use std::io::Write;
            if let Some(mut stdin) = child.child().stdin.take() {
                // Small, bounded config payload; EOF follows when this drops.
                let _ = stdin.write_all(payload);
            }
        }
        let stdout = child
            .child()
            .stdout
            .take()
            .expect("stdout was configured as piped");
        let stderr = child
            .child()
            .stderr
            .take()
            .expect("stderr was configured as piped");
        before_reader(1, child.child().id())?;
        let stdout_task = thread::Builder::new()
            .name("cadence-stdout".into())
            .spawn_scoped(scope, move || capture(stdout, limit))?;
        let stderr_task = match before_reader(2, child.child().id()).and_then(|()| {
            thread::Builder::new()
                .name("cadence-stderr".into())
                .spawn_scoped(scope, move || capture(stderr, limit))
        }) {
            Ok(task) => task,
            Err(error) => {
                // Explicitly terminate before returning to scope's implicit join.
                let _ = child.terminate();
                return Err(error.into());
            }
        };
        let outcome = loop {
            match child.child().try_wait() {
                Ok(Some(status)) => break Ok(status),
                Err(error) => break Err(RunError::Io(error)),
                Ok(None) => {
                    let remaining = timeout.saturating_sub(started.elapsed());
                    if remaining.is_zero() {
                        break Err(RunError::Timeout);
                    }
                    thread::sleep(remaining.min(Duration::from_millis(5)));
                }
            }
        };
        let waited = child.terminate();
        // Join both readers on every return path, after killing/waiting.
        let stdout = stdout_task.join();
        let stderr = stderr_task.join();
        let status = outcome?;
        waited?;
        let stdout = stdout.map_err(|_| io::Error::other("stdout reader panicked"))??;
        let stderr = stderr.map_err(|_| io::Error::other("stderr reader panicked"))??;
        Ok(RunOutput {
            success: status.success(),
            stdout,
            stderr,
        })
    })
}

fn query_output(
    player: Player,
    result: Result<RunOutput, RunError>,
) -> Result<Option<Snapshot>, MediaError> {
    let output = match result {
        Ok(output) => output,
        Err(RunError::Timeout) => return Err(MediaError::Timeout(player)),
        Err(RunError::Io(_error)) => {
            return Err(MediaError::QueryFailed(
                player,
                "native media helper could not run; rebuild or reinstall the complete bundle"
                    .into(),
            ));
        }
    };
    if output.stdout.exceeded || output.stderr.exceeded {
        return Err(MediaError::InvalidOutput(
            player,
            "query output exceeded capture limit".into(),
        ));
    }
    let json = std::str::from_utf8(&output.stdout.bytes)
        .map_err(|_| MediaError::InvalidOutput(player, "output is not UTF-8".into()))?;
    if !output.success {
        return Err(native_failure(player, json));
    }
    // Error envelopes are never treated as successful snapshots, even if a
    // damaged helper returned the wrong process exit status.
    if serde_json::from_str::<Value>(json)
        .ok()
        .is_some_and(|value| value.get("error").is_some())
    {
        return Err(native_failure(player, json));
    }
    decode_snapshot(player, json)
}

fn native_failure(player: Player, json: &str) -> MediaError {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Envelope {
        error: Failure,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Failure {
        code: i32,
        stage: String,
    }
    let Ok(Envelope { error }) = serde_json::from_str(json) else {
        return MediaError::QueryFailed(player, "malformed native helper failure output".into());
    };
    if ![
        "state",
        "title",
        "artist",
        "album",
        "duration",
        "position",
        "serialization",
        "lookup",
    ]
    .contains(&error.stage.as_str())
    {
        return MediaError::QueryFailed(player, "malformed native helper failure stage".into());
    }
    let action = match error.code {
        -1743 => {
            "Automation denied; allow Cadence in System Settings > Privacy & Security > Automation"
        }
        -1744 => "Automation consent needed; authorize Cadence during normal polling",
        -1712 => "AppleEvent reply timed out",
        -600 | -609 => "pinned player process disappeared; awaiting the next poll",
        _ => "native AppleEvent query failed",
    };
    MediaError::QueryFailed(
        player,
        format!("{action} (code {}, stage {})", error.code, error.stage),
    )
}
#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn curl_ignores_user_config_and_keeps_query_off_argv() {
        let (command, config) = curl_invocation("https://itunes.apple.com/search?term=A%20B");
        let args: Vec<String> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(args.first().map(String::as_str), Some("-q"));
        assert!(args.iter().all(|arg| !arg.contains("itunes.apple.com")));
        assert!(args.iter().all(|arg| !arg.contains("A%20B")));
        assert_eq!(
            config,
            "url = \"https://itunes.apple.com/search?term=A%20B\"\n"
        );
    }

    #[test]
    fn native_failure_envelopes_preserve_only_numeric_code_and_allowlisted_stage() {
        for stage in [
            "state",
            "title",
            "artist",
            "album",
            "duration",
            "position",
            "serialization",
            "lookup",
        ] {
            for (code, label) in [
                (-1743, "denied"),
                (-1744, "consent"),
                (-1712, "reply timed out"),
                (-600, "disappeared"),
                (-609, "disappeared"),
            ] {
                let output = run(&format!(
                    "printf '%s' '{{\"error\":{{\"code\":{code},\"stage\":\"{stage}\"}}}}'; exit 1"
                ));
                let error = query_output(Player::AppleMusic, output)
                    .unwrap_err()
                    .to_string();
                assert!(error.contains(&code.to_string()), "{error}");
                assert!(error.contains(stage), "{error}");
                assert!(error.contains(label), "{error}");
            }
        }
        for json in [
            r#"{"error":{"code":-1743,"stage":"secret track"}}"#,
            r#"{"error":{"code":"secret","stage":"state"}}"#,
            r#"{"error":{"code":-1743,"stage":"state","metadata":"secret"}}"#,
            r#"{"error":{"code":-1743,"stage":"state"}"#,
        ] {
            let output = run(&format!("printf '%s' '{json}'; exit 1"));
            let error = query_output(Player::AppleMusic, output)
                .unwrap_err()
                .to_string();
            assert!(!error.contains("secret"));
            assert!(error.contains("malformed"), "{error}");
        }
    }

    #[test]
    fn cargo_places_native_helper_beside_binary() {
        let binary = std::env::current_exe().unwrap();
        let profile = binary.parent().unwrap().parent().unwrap();
        assert!(
            profile.join("cadence-media-query").is_file(),
            "missing native Cargo helper"
        );
    }

    #[test]
    fn helper_resolution_is_relocatable_and_rejects_nonexecutables_and_symlinks() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let temp = tempfile::tempdir().unwrap();
        let macos = temp.path().join("Relocated.app/Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        let executable = macos.join("cadence-presence");
        assert!(helper_path(&executable).is_none());
        let helper = macos.join(HELPER_NAME);
        std::fs::write(&helper, "fixture").unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(
            helper_path(&executable).is_none(),
            "non-executable helper accepted"
        );
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(helper_path(&executable).unwrap(), helper);
        std::fs::rename(&helper, macos.join("other")).unwrap();
        symlink("other", &helper).unwrap();
        assert!(
            helper_path(&executable).is_none(),
            "helper symlink accepted"
        );
    }

    #[test]
    fn malformed_and_truncated_native_outputs_never_expose_payloads() {
        for script in [
            "printf 'secret'; exit 0",
            r#"printf '%s' '{"running":true,"title":"secret"'; exit 0"#,
            "printf '\\377secret'; exit 1",
            r#"printf 'secret (-1743)' >&2; exit 1"#,
        ] {
            let error = query_output(Player::AppleMusic, run(script))
                .unwrap_err()
                .to_string();
            assert!(!error.contains("secret"));
        }
        let mut output =
            run(r#"printf '%s' '{"error":{"code":-1743,"stage":"state"}}'; exit 1"#).unwrap();
        output.stderr.exceeded = true;
        assert!(matches!(
            query_output(Player::AppleMusic, Ok(output)),
            Err(MediaError::InvalidOutput(_, _))
        ));
    }

    mod resources {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/resources.rs"
        ));
    }

    #[test]
    #[ignore = "explicit sustained headless subprocess cleanup run"]
    fn sustained_subprocess_cleanup_resources() {
        let before = resources::resources();
        for _ in 0..128 {
            reader_failure(1, false);
            reader_failure(2, false);
        }
        for _ in 0..64 {
            assert!(matches!(
                run_bounded(shell("exec /bin/sleep 10"), Duration::from_millis(5), 1024),
                Err(RunError::Timeout)
            ));
            assert!(
                run("sleep 10 & printf 'bounded'; printf 'stderr' >&2")
                    .unwrap()
                    .success
            );
        }
        let after = resources::assert_plateau(before);
        println!("subprocess_runs=384 injected_reader_failures=256 timeouts=64 descendant_cleanups=64 resources_before={before:?} resources_after={after:?}");
        assert_eq!(before, after);
    }

    fn reader_failure(fail_at: usize, unwind: bool) {
        let mut pid = 0;
        let started = Instant::now();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_bounded_with_readers(
                shell("exec /bin/sleep 0.6"),
                None,
                Duration::from_secs(2),
                1024,
                |reader, child| {
                    pid = child as libc::pid_t;
                    if reader == fail_at && unwind {
                        panic!("synthetic reader unwind");
                    }
                    if reader == fail_at {
                        Err(io::Error::other("synthetic reader creation failure"))
                    } else {
                        Ok(())
                    }
                },
            )
        }));
        let elapsed = started.elapsed();
        assert!(
            pid > 0,
            "synthetic child was not created; do not signal PID 0"
        );
        // Inspect before fallback cleanup so RED never abandons a child/zombie.
        // SAFETY: signal 0 only probes our own synthetic child's PID.
        let gone = unsafe { libc::kill(pid, 0) } == -1
            && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        let mut status = 0;
        // SAFETY: only the recorded direct child PID/group, never a broad kill.
        let waited = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        let reaped =
            waited == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD);
        // A positive wait result already reaped the old child; do not signal a
        // potentially reused PID. Zero means this still-running child is ours.
        if waited == 0 {
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
                libc::kill(pid, libc::SIGKILL);
                libc::waitpid(pid, &mut status, 0);
            }
        }
        if unwind {
            assert!(result.is_err());
        } else {
            assert!(matches!(result, Ok(Err(RunError::Io(_)))));
        }
        assert!(gone && reaped, "reader {fail_at}: child not killed/reaped");
        assert!(
            elapsed < Duration::from_millis(250),
            "reader {fail_at}: blocked {elapsed:?}"
        );
    }

    #[test]
    fn first_reader_creation_failure_cleans_child() {
        reader_failure(1, false);
    }

    #[test]
    fn second_reader_creation_failure_cleans_child_before_join() {
        reader_failure(2, false);
    }

    #[test]
    fn reader_creation_unwind_cleans_before_scope_join() {
        for reader in [1, 2] {
            reader_failure(reader, true);
        }
    }

    #[test]
    fn native_source_has_only_pid_addressed_get_transport() {
        let source = include_str!("media_query.m");
        for forbidden in [
            "NSWorkspace",
            "launchApplication",
            "openApplication",
            "descriptorWithBundleIdentifier",
            "descriptorWithApplicationURL",
            "typeProcessSerialNumber",
            "NSAppleScript",
        ] {
            assert!(!source.contains(forbidden), "{forbidden}");
        }
        assert_eq!(source.matches("sendEventWithOptions:").count(), 1);
        assert_eq!(
            source.matches("descriptorWithProcessIdentifier:").count(),
            1
        );
        assert_eq!(
            source
                .matches("runningApplicationsWithBundleIdentifier:")
                .count(),
            1
        );
        assert!(source.contains("timeout:1.0"));
        assert!(source.contains("kAutoGenerateReturnID"));
        assert!(source.contains("kAEDoNotPromptForUserConsent"));
    }

    fn shell(script: &str) -> Command {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", script]);
        command
    }

    fn run(script: &str) -> Result<RunOutput, RunError> {
        run_bounded(shell(script), Duration::from_secs(2), 1024)
    }

    #[test]
    fn subprocess_successful_json() {
        let output = run(r#"printf '{"running":true,"state":"playing","title":"fixture"}'"#);
        let track = query_output(Player::Spotify, output).unwrap().unwrap();
        assert_eq!(track.title, "fixture");
    }

    #[test]
    fn subprocess_nonzero_exit_is_not_absent() {
        let output = run("exit 7").unwrap();
        assert!(!output.success);
        assert!(matches!(
            query_output(Player::Spotify, Ok(output)),
            Err(MediaError::QueryFailed(Player::Spotify, _))
        ));
    }

    #[test]
    fn subprocess_permission_denial_is_distinct() {
        let error = query_output(
            Player::AppleMusic,
            run(r#"printf '%s' '{"error":{"code":-1743,"stage":"state"}}'; exit 1"#),
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("Automation denied") && error.contains("-1743"));
    }

    #[test]
    fn subprocess_timeout_kills_and_reaps() {
        let directory = tempfile::tempdir().unwrap();
        let pid_file = directory.path().join("child.pid");
        let mut command = shell("printf '%s' \"$$\" > \"$1\"; exec /bin/sleep 10");
        command.arg("fixture").arg(&pid_file);
        let start = Instant::now();
        assert!(matches!(
            query_output(
                Player::Spotify,
                run_bounded(command, Duration::from_millis(200), 1024)
            ),
            Err(MediaError::Timeout(Player::Spotify))
        ));
        assert!(start.elapsed() < Duration::from_secs(2));
        let pid = std::fs::read_to_string(pid_file)
            .unwrap()
            .parse::<libc::pid_t>()
            .unwrap();
        // SAFETY: signal 0 only checks existence; it does not send a signal.
        assert_eq!(unsafe { libc::kill(pid, 0) }, -1);
        assert_eq!(io::Error::last_os_error().raw_os_error(), Some(libc::ESRCH));
    }

    #[test]
    fn subprocess_bounds_both_pipes_without_deadlock() {
        let output = run(
            "i=0; while [ \"$i\" -lt 2000 ]; do printf '0123456789'; printf 'abcdefghij' >&2; i=$((i+1)); done",
        )
        .unwrap();
        assert!(output.success);
        assert_eq!(output.stdout.bytes.len(), 1024);
        assert_eq!(output.stderr.bytes.len(), 1024);
        assert!(output.stdout.exceeded);
        assert!(output.stderr.exceeded);
        assert!(matches!(
            query_output(Player::Spotify, Ok(output)),
            Err(MediaError::InvalidOutput(Player::Spotify, _))
        ));
    }

    #[test]
    fn subprocess_descendant_cannot_hold_pipes_open() {
        let start = Instant::now();
        assert!(
            run("sleep 10 & printf '{\"running\":false}'")
                .unwrap()
                .success
        );
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn subprocess_spawn_failure_is_query_error() {
        let result = run_bounded(
            Command::new("/nonexistent/synthetic-media-fixture"),
            Duration::from_millis(200),
            1024,
        );
        assert!(
            matches!(&result, Err(RunError::Io(error)) if error.kind() == io::ErrorKind::NotFound)
        );
        assert!(matches!(
            query_output(Player::Spotify, result),
            Err(MediaError::QueryFailed(Player::Spotify, _))
        ));
    }

    #[test]
    fn per_player_error_does_not_hide_other_snapshot() {
        let results = poll_with(|player| match player {
            Player::AppleMusic => Err(MediaError::PermissionDenied(player)),
            Player::Spotify => decode_snapshot(
                player,
                r#"{"running":true,"state":"playing","title":"fixture"}"#,
            ),
        });
        assert_eq!(results.len(), 2);
        assert!(matches!(
            results[0],
            Err(MediaError::PermissionDenied(Player::AppleMusic))
        ));
        assert_eq!(results[1].as_ref().unwrap().player, Player::Spotify);
    }

    #[test]
    fn absent_players_are_omitted_independently() {
        let results = poll_with(|player| match player {
            Player::AppleMusic => Ok(None),
            Player::Spotify => Err(MediaError::Timeout(player)),
        });
        assert_eq!(results.len(), 1);
        assert!(matches!(
            results[0],
            Err(MediaError::Timeout(Player::Spotify))
        ));
    }
}
