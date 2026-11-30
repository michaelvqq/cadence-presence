use cadence_presence::{
    model::{PlaybackState, Player, PlayerPreference, Snapshot},
    presence::{project, project_with_artwork, Activity, PresenceController, PresenceTransport},
    selection::select,
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc, time::Duration};

#[cfg(target_os = "macos")]
#[path = "presence/ipc.rs"]
mod ipc;

fn playing() -> Snapshot {
    Snapshot {
        player: Player::Spotify,
        state: PlaybackState::Playing,
        title: "Track".into(),
        artist: "Artist".into(),
        album: "Album".into(),
        position_seconds: Some(30.0),
        duration_seconds: Some(180.0),
        observed_at_unix_seconds: None,
    }
}

#[test]
fn timestamp_projection_uses_position() {
    assert_eq!(project(&playing(), 1000).timestamps, Some((970, 1150)));
}

#[test]
fn observation_anchor_is_range_checked_and_end_addition_cannot_overflow() {
    let mut track = playing();
    for anchor in [-1, 0, 29, i64::MAX] {
        track.observed_at_unix_seconds = Some(anchor);
        assert_eq!(project(&track, 1000).timestamps, None, "{anchor}");
    }
    track.observed_at_unix_seconds = Some(1000);
    assert_eq!(project(&track, i64::MAX).timestamps, Some((970, 1150)));
}

#[test]
fn invalid_or_overflowing_timing_is_omitted() {
    for (position, duration, now) in [
        (None, Some(180.0), 1000),
        (Some(0.0), None, 1000),
        (Some(f64::NAN), Some(180.0), 1000),
        (Some(0.0), Some(f64::INFINITY), 1000),
        (Some(-1.0), Some(180.0), 1000),
        (Some(180.0), Some(180.0), 1000),
        (Some(181.0), Some(180.0), 1000),
        (Some(0.0), Some(0.0), 1000),
        (Some(30.0), Some(180.0), 29),
        (Some(0.5), Some(180.0), 0),
        (Some(0.0), Some(180.0), -1),
        (Some(0.0), Some(180.0), i64::MAX),
        (Some(0.0), Some(i64::MAX as f64), 1000),
    ] {
        let mut track = playing();
        track.position_seconds = position;
        track.duration_seconds = duration;
        assert_eq!(project(&track, now).timestamps, None, "{track:?} {now}");
    }
}

#[test]
fn projection_clamps_text_at_utf8_boundaries() {
    let mut track = playing();
    track.title = "🎵".repeat(40);
    track.artist = "é".repeat(100);
    track.album = "x".repeat(200);
    let activity = project(&track, 1000);
    assert_eq!(activity.title, "🎵".repeat(32));
    assert_eq!(activity.artist, "é".repeat(64));
    assert_eq!(activity.album.len(), 128);
}

#[derive(Default)]
struct Calls {
    events: Vec<&'static str>,
    activities: Vec<Activity>,
    failures: VecDeque<&'static str>,
}

struct Fake(Rc<RefCell<Calls>>);
impl Fake {
    fn call(&self, name: &'static str) -> Result<(), String> {
        let mut calls = self.0.borrow_mut();
        calls.events.push(name);
        if calls.failures.front() == Some(&name) {
            calls.failures.pop_front();
            Err(format!("{name} failed"))
        } else {
            Ok(())
        }
    }
}
impl PresenceTransport for Fake {
    fn connect(&mut self) -> Result<(), String> {
        self.call("connect")
    }
    fn set(&mut self, activity: &Activity) -> Result<(), String> {
        self.0.borrow_mut().activities.push(activity.clone());
        self.call("set")
    }
    fn clear(&mut self) -> Result<(), String> {
        self.call("clear")
    }
    fn disconnect(&mut self) {
        let _ = self.call("disconnect");
    }
}

fn controller() -> (PresenceController<Fake>, Rc<RefCell<Calls>>) {
    let calls = Rc::new(RefCell::new(Calls::default()));
    (PresenceController::new(Fake(calls.clone())), calls)
}

fn at(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

#[test]
fn idle_never_connects_and_identical_ticks_only_publish_once() {
    let (mut controller, calls) = controller();
    controller.tick(None, at(0)).unwrap();
    let activity = project(&playing(), 1000);
    controller.tick(Some(activity.clone()), at(1)).unwrap();
    controller.tick(Some(activity), at(2)).unwrap();
    assert_eq!(calls.borrow().events, ["connect", "set"]);
}

#[test]
fn preparation_never_publishes_and_prepared_publication_uses_latest_desired() {
    let (mut controller, calls) = controller();
    let old = project(&playing(), 1000);
    controller
        .publish_prepared(Some(old.clone()), at(0))
        .unwrap();
    assert!(
        calls.borrow().events.is_empty(),
        "publication must never connect"
    );
    controller.prepare(true, at(1)).unwrap();
    assert_eq!(calls.borrow().events, ["connect"]);
    let mut latest = old;
    latest.title = "Latest".into();
    controller
        .publish_prepared(Some(latest.clone()), at(1))
        .unwrap();
    assert_eq!(calls.borrow().events, ["connect", "set"]);
    assert_eq!(calls.borrow().activities, [latest]);
    controller.publish_prepared(None, at(2)).unwrap();
    assert_eq!(calls.borrow().events, ["connect", "set", "clear"]);
}

#[test]
fn pause_stop_disable_or_missing_source_clear_once() {
    for reason in ["pause", "stop", "disable", "missing"] {
        let (mut controller, calls) = controller();
        controller
            .tick(Some(project(&playing(), 1000)), at(0))
            .unwrap();
        let mut track = playing();
        track.state = match reason {
            "pause" => PlaybackState::Paused,
            "stop" => PlaybackState::Stopped,
            _ => PlaybackState::Playing,
        };
        let snapshots = if reason == "missing" {
            vec![]
        } else {
            vec![track]
        };
        let desired = if reason == "disable" {
            None
        } else {
            select(&snapshots, PlayerPreference::Automatic, None).map(|s| project(s, 1001))
        };
        controller.tick(desired, at(1)).unwrap();
        controller.tick(None, at(2)).unwrap();
        assert_eq!(
            calls.borrow().events,
            ["connect", "set", "clear"],
            "{reason}"
        );
    }
}

#[test]
fn timestamp_jitter_is_retained_but_seek_and_metadata_changes_publish() {
    let (mut controller, calls) = controller();
    let original = project(&playing(), 1000);
    controller.tick(Some(original.clone()), at(0)).unwrap();
    let mut jitter = original.clone();
    jitter.timestamps = Some((973, 1153));
    controller.tick(Some(jitter), at(1)).unwrap();
    assert_eq!(calls.borrow().activities, std::slice::from_ref(&original));
    let mut seek = original.clone();
    seek.timestamps = Some((966, 1146));
    controller.tick(Some(seek.clone()), at(2)).unwrap();
    let mut changed = seek.clone();
    changed.album = "New album".into();
    controller.tick(Some(changed.clone()), at(3)).unwrap();
    assert_eq!(calls.borrow().activities, [original, seek, changed]);
}

#[test]
fn reconnect_retries_latest_track_and_refreshes_unchanged_activity() {
    let (mut controller, calls) = controller();
    let old = project(&playing(), 1000);
    controller.tick(Some(old.clone()), at(0)).unwrap();
    controller.tick(Some(old.clone()), at(14)).unwrap();
    calls.borrow_mut().failures.push_back("set");
    assert!(controller.tick(Some(old.clone()), at(15)).is_err());
    let mut latest = old;
    latest.title = "Latest".into();
    controller
        .tick(Some(latest.clone()), Duration::from_millis(15999))
        .unwrap();
    controller.tick(Some(latest.clone()), at(16)).unwrap();
    assert_eq!(
        calls.borrow().events,
        ["connect", "set", "set", "disconnect", "connect", "set"]
    );
    assert_eq!(calls.borrow().activities.last(), Some(&latest));
}

#[test]
fn failed_clear_reconnects_even_when_idle() {
    let (mut controller, calls) = controller();
    controller
        .tick(Some(project(&playing(), 1000)), at(0))
        .unwrap();
    calls.borrow_mut().failures.push_back("clear");
    assert!(controller.tick(None, at(1)).is_err());
    controller.tick(None, at(2)).unwrap();
    controller.tick(None, at(3)).unwrap();
    assert_eq!(
        calls.borrow().events,
        ["connect", "set", "clear", "disconnect", "connect", "clear"]
    );
}

#[test]
fn clear_error_survives_backoff_and_reconnection_until_clear_acknowledgement() {
    let (mut controller, calls) = controller();
    controller
        .tick(Some(project(&playing(), 1000)), at(0))
        .unwrap();
    calls.borrow_mut().failures.push_back("clear");
    assert!(controller.tick(None, at(1)).is_err());
    assert!(controller
        .last_error()
        .is_some_and(|error| error.contains("clear failed")));
    controller.tick(None, Duration::from_millis(1500)).unwrap();
    assert!(controller
        .last_error()
        .is_some_and(|error| error.contains("clear failed")));
    controller.prepare(false, at(2)).unwrap();
    assert_eq!(
        calls.borrow().events,
        ["connect", "set", "clear", "disconnect", "connect"]
    );
    assert!(
        controller
            .last_error()
            .is_some_and(|error| error.contains("clear failed")),
        "a successful handshake is not a clear acknowledgement"
    );
    controller.publish_prepared(None, at(2)).unwrap();
    assert!(controller.last_error().is_none());
}

#[test]
fn failed_set_may_have_published_so_idle_reconnect_clears() {
    let (mut controller, calls) = controller();
    calls.borrow_mut().failures.push_back("set");
    assert!(controller
        .tick(Some(project(&playing(), 1000)), at(0))
        .is_err());
    controller.tick(None, at(1)).unwrap();
    assert_eq!(
        calls.borrow().events,
        ["connect", "set", "disconnect", "connect", "clear"]
    );
}

#[test]
fn reconnect_backoff_caps_at_thirty_seconds_and_resets_after_success() {
    let (mut controller, calls) = controller();
    calls.borrow_mut().failures = VecDeque::from(["connect"; 7]);
    let activity = project(&playing(), 1000);
    for second in [0, 1, 3, 7, 15, 31, 61] {
        assert!(controller.tick(Some(activity.clone()), at(second)).is_err());
        controller
            .tick(
                Some(activity.clone()),
                at(second) + Duration::from_millis(999),
            )
            .unwrap();
    }
    assert_eq!(
        calls
            .borrow()
            .events
            .iter()
            .filter(|&&s| s == "connect")
            .count(),
        7
    );
    controller.tick(Some(activity.clone()), at(91)).unwrap();
    calls.borrow_mut().failures.push_back("set");
    assert!(controller.tick(Some(activity.clone()), at(106)).is_err());
    controller.tick(Some(activity), at(107)).unwrap();
    assert_eq!(
        &calls.borrow().events[calls.borrow().events.len() - 4..],
        ["set", "disconnect", "connect", "set"]
    );
}

#[test]
fn shutdown_clears_and_disconnects_without_creating_idle_connection() {
    let (mut controller, calls) = controller();
    controller.shutdown();
    assert!(calls.borrow().events.is_empty());
    controller
        .tick(Some(project(&playing(), 1000)), at(0))
        .unwrap();
    calls.borrow_mut().failures.push_back("clear");
    controller.shutdown();
    assert!(controller
        .last_error()
        .is_some_and(|error| error.contains("clear failed")));
    controller.shutdown();
    assert!(controller
        .last_error()
        .is_some_and(|error| error.contains("clear failed")));
    assert_eq!(
        calls.borrow().events,
        ["connect", "set", "clear", "disconnect"]
    );
}
