use cadence_presence::{
    app::{run_worker, Command, Worker},
    config::{self, Config},
    model::{PlaybackState, Player, PlayerPreference, Snapshot},
    platform::{MediaError, MediaSource},
    presence::{Activity, PresenceTransport},
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc, sync::mpsc, time::Duration};

#[cfg(target_os = "macos")]
#[test]
fn sequential_query_delays_do_not_shift_timestamps_or_trigger_false_seeks() {
    use cadence_presence::platform::macos::decode_snapshot;

    struct DelayedSource {
        clock: Rc<RefCell<i64>>,
        delays: VecDeque<[i64; 2]>,
    }
    impl MediaSource for DelayedSource {
        fn poll(&mut self) -> Vec<Result<Snapshot, MediaError>> {
            let delays = self.delays.pop_front().unwrap();
            [Player::AppleMusic, Player::Spotify]
                .into_iter()
                .zip(delays)
                .map(|(player, delay)| {
                    // Deterministic clock: earlier queries delay later observations.
                    *self.clock.borrow_mut() += delay;
                    let observed = *self.clock.borrow();
                    let duration = if player == Player::Spotify { 300_000 } else { 300 };
                    decode_snapshot(player, &format!(
                        r#"{{"running":true,"state":"playing","title":"Current","position":{},"duration":{duration},"observed_at_unix_seconds":{observed}}}"#,
                        observed - 900
                    )).map(Option::unwrap)
                })
                .collect()
        }
    }
    struct Capture(Rc<RefCell<Vec<Activity>>>);
    impl PresenceTransport for Capture {
        fn connect(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn set(&mut self, activity: &Activity) -> Result<(), String> {
            self.0.borrow_mut().push(activity.clone());
            Ok(())
        }
        fn clear(&mut self) -> Result<(), String> {
            Ok(())
        }
        fn disconnect(&mut self) {}
    }
    for preference in [PlayerPreference::AppleMusic, PlayerPreference::Spotify] {
        let directory = tempfile::tempdir().unwrap();
        let clock = Rc::new(RefCell::new(1000));
        let activities = Rc::new(RefCell::new(Vec::new()));
        let source = DelayedSource {
            clock: clock.clone(),
            delays: VecDeque::from([[1, 2], [6, 1], [0, 7]]),
        };
        let mut config = configured();
        config.player = preference;
        let mut worker = Worker::new(directory.path().join("config.toml"), config, source, |_| {
            Ok(Capture(activities.clone()))
        })
        .unwrap();
        let (_tx, rx) = mpsc::channel();
        for (elapsed, before_poll) in [(0, 1000), (2, 1010), (4, 1020)] {
            *clock.borrow_mut() = before_poll;
            assert!(
                worker
                    .tick(Duration::from_secs(elapsed), before_poll, &rx)
                    .active
            );
            let captured = activities.borrow();
            assert_eq!(captured[0].timestamps, Some((900, 1200)), "{preference:?}");
            assert_eq!(captured.len(), 1, "query delay must not simulate a seek");
        }
    }
}

#[derive(Default)]
struct Transport(
    Rc<RefCell<Vec<String>>>,
    VecDeque<&'static str>,
    Option<(mpsc::Sender<Command>, Command)>,
);
impl Transport {
    fn outcome(&mut self, operation: &'static str) -> Result<(), String> {
        if self.1.front() == Some(&operation) {
            self.1.pop_front();
            Err(format!("{operation} failed"))
        } else {
            Ok(())
        }
    }
}
impl PresenceTransport for Transport {
    fn connect(&mut self) -> Result<(), String> {
        self.0.borrow_mut().push("connect".into());
        if let Some((sender, command)) = self.2.take() {
            sender.send(command).unwrap();
        }
        self.outcome("connect")
    }
    fn set(&mut self, activity: &Activity) -> Result<(), String> {
        self.0.borrow_mut().push(format!("set:{}", activity.title));
        self.outcome("set")
    }
    fn clear(&mut self) -> Result<(), String> {
        self.0.borrow_mut().push("clear".into());
        self.outcome("clear")
    }
    fn disconnect(&mut self) {
        self.0.borrow_mut().push("disconnect".into());
    }
}

struct Source {
    after_poll: Option<mpsc::Sender<Command>>,
    quit_after_poll: bool,
    polls: Rc<RefCell<usize>>,
}
impl MediaSource for Source {
    fn poll(&mut self) -> Vec<Result<Snapshot, MediaError>> {
        *self.polls.borrow_mut() += 1;
        if let Some(tx) = self.after_poll.take() {
            tx.send(if self.quit_after_poll {
                Command::Quit
            } else {
                Command::SetSharing(false)
            })
            .unwrap();
        }
        vec![
            Ok(Snapshot {
                player: Player::AppleMusic,
                state: PlaybackState::Playing,
                title: "Current".into(),
                artist: "Artist".into(),
                album: "Album".into(),
                position_seconds: Some(10.0),
                duration_seconds: Some(100.0),
                observed_at_unix_seconds: None,
            }),
            Err(MediaError::PermissionDenied(Player::Spotify)),
        ]
    }
}

fn source() -> Source {
    Source {
        after_poll: None,
        quit_after_poll: false,
        polls: Rc::default(),
    }
}
fn configured() -> Config {
    Config {
        discord_application_id: Some("123".into()),
        ..Config::default()
    }
}

#[test]
fn disable_clears_player_change_stays_disabled_and_quit_acknowledges() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let transport = Transport::default();
    let events = transport.0.clone();
    let mut worker = Worker::new(path.clone(), configured(), source(), |_| Ok(transport)).unwrap();
    let (tx, rx) = mpsc::channel();
    let status = worker.tick(Duration::ZERO, 100, &rx);
    assert!(status.active);
    assert!(status.message.contains("Spotify"));
    tx.send(Command::SetSharing(false)).unwrap();
    assert!(!worker.tick(Duration::from_secs(1), 101, &rx).active);
    tx.send(Command::SetPlayer(PlayerPreference::Spotify))
        .unwrap();
    let status = worker.tick(Duration::from_secs(2), 102, &rx);
    assert!(!status.sharing);
    assert_eq!(status.player, PlayerPreference::Spotify);
    tx.send(Command::Quit).unwrap();
    assert!(worker.tick(Duration::from_secs(3), 103, &rx).shutdown);
    assert_eq!(
        *events.borrow(),
        ["connect", "set:Current", "clear", "disconnect"]
    );
    let saved = config::load(&path).unwrap();
    assert!(!saved.sharing_enabled);
    assert_eq!(saved.player, PlayerPreference::Spotify);
}

#[test]
fn failed_save_retains_preferences_but_disable_still_clears() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    config::save(&path, &configured()).unwrap();
    let transport = Transport::default();
    let events = transport.0.clone();
    let mut worker = Worker::new(path.clone(), configured(), source(), |_| Ok(transport)).unwrap();
    let (tx, rx) = mpsc::channel();
    worker.tick(Duration::ZERO, 100, &rx);
    // Simulate an external invalid edit; save must refuse to overwrite it.
    std::fs::write(&path, "broken = [").unwrap();
    tx.send(Command::SetPlayer(PlayerPreference::Spotify))
        .unwrap();
    let status = worker.tick(Duration::from_secs(1), 101, &rx);
    assert_eq!(status.player, PlayerPreference::Automatic);
    assert!(status.message.contains("save"));
    tx.send(Command::SetSharing(false)).unwrap();
    let status = worker.tick(Duration::from_secs(2), 102, &rx);
    assert!(!status.sharing);
    assert!(!status.active);
    assert!(status.message.contains("save"));
    assert_eq!(std::fs::read_to_string(path).unwrap(), "broken = [");
    tx.send(Command::Quit).unwrap();
    assert!(worker.tick(Duration::from_secs(3), 103, &rx).shutdown);
    assert_eq!(
        *events.borrow(),
        ["connect", "set:Current", "clear", "disconnect"]
    );
}

#[test]
fn queued_disable_after_slow_poll_prevents_stale_publish() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = mpsc::channel();
    let mut media = source();
    media.after_poll = Some(tx.clone());
    let transport = Transport::default();
    let events = transport.0.clone();
    let mut worker = Worker::new(dir.path().join("config.toml"), configured(), media, |_| {
        Ok(transport)
    })
    .unwrap();
    assert!(!worker.tick(Duration::ZERO, 100, &rx).active);
    assert!(events.borrow().is_empty());
}

#[test]
fn detection_only_never_constructs_transport_and_uses_monotonic_poll_schedule() {
    let dir = tempfile::tempdir().unwrap();
    let media = source();
    let polls = media.polls.clone();
    let mut worker = Worker::new(
        dir.path().join("config.toml"),
        Config::default(),
        media,
        |_| -> Result<Transport, String> { panic!("no ID must not construct transport") },
    )
    .unwrap();
    let (_tx, rx) = mpsc::channel();
    let status = worker.tick(Duration::ZERO, 100, &rx);
    assert!(!status.active);
    assert!(status.message.contains("Discord"));
    worker.tick(Duration::from_secs(1), 999, &rx);
    assert_eq!(*polls.borrow(), 1);
    worker.tick(Duration::from_secs(2), 50, &rx);
    assert_eq!(*polls.borrow(), 2);
}

#[test]
fn queued_quit_after_slow_poll_acknowledges_without_publish() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = mpsc::channel();
    let mut media = source();
    media.after_poll = Some(tx.clone());
    media.quit_after_poll = true;
    let transport = Transport::default();
    let events = transport.0.clone();
    let mut worker = Worker::new(dir.path().join("config.toml"), configured(), media, |_| {
        Ok(transport)
    })
    .unwrap();
    assert!(worker.tick(Duration::ZERO, 100, &rx).shutdown);
    assert!(events.borrow().is_empty());
}

#[test]
fn unrelated_successful_save_does_not_hide_unsaved_privacy_override() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let transport = Transport::default();
    let mut worker = Worker::new(path.clone(), configured(), source(), |_| Ok(transport)).unwrap();
    let (tx, rx) = mpsc::channel();
    worker.tick(Duration::ZERO, 100, &rx);
    std::fs::write(&path, "broken = [").unwrap();
    tx.send(Command::SetSharing(false)).unwrap();
    worker.tick(Duration::from_secs(1), 101, &rx);
    std::fs::write(&path, "").unwrap();
    tx.send(Command::SetPlayer(PlayerPreference::Spotify))
        .unwrap();
    let status = worker.tick(Duration::from_secs(2), 102, &rx);
    assert!(!status.sharing);
    assert!(status.message.contains("not saved"));
    assert!(config::load(&path).unwrap().sharing_enabled);
    tx.send(Command::SetSharing(true)).unwrap();
    assert!(worker.tick(Duration::from_secs(3), 103, &rx).sharing);
}

#[test]
fn worker_driver_wakes_for_commands_and_delivers_shutdown_after_clear() {
    let dir = tempfile::tempdir().unwrap();
    let transport = Transport::default();
    let events = transport.0.clone();
    let (tx, rx) = mpsc::channel();
    let mut statuses = Vec::new();
    run_worker(
        dir.path().join("config.toml"),
        configured(),
        rx,
        |status| {
            match statuses.len() {
                0 => tx.send(Command::SetSharing(false)).unwrap(),
                1 => tx
                    .send(Command::SetPlayer(PlayerPreference::Spotify))
                    .unwrap(),
                2 => tx.send(Command::Quit).unwrap(),
                3 => assert_eq!(
                    *events.borrow(),
                    ["connect", "set:Current", "clear", "disconnect"]
                ),
                _ => panic!("worker did not exit after acknowledgement"),
            }
            statuses.push(status);
        },
        source(),
        |_| Ok(transport),
    )
    .unwrap();
    assert_eq!(statuses.len(), 4);
    assert!(statuses[0].active);
    assert!(!statuses[1].sharing);
    assert_eq!(statuses[2].player, PlayerPreference::Spotify);
    assert!(statuses[3].shutdown);
}

#[test]
fn disable_queued_during_connect_prevents_publication() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let (tx, rx) = mpsc::channel();
    let transport = Transport(
        Rc::default(),
        VecDeque::default(),
        Some((tx.clone(), Command::SetSharing(false))),
    );
    let events = transport.0.clone();
    let mut worker = Worker::new(path.clone(), configured(), source(), |_| Ok(transport)).unwrap();
    let status = worker.tick(Duration::ZERO, 100, &rx);
    assert_eq!(*events.borrow(), ["connect"]);
    assert!(!status.sharing);
    assert!(!status.active);
    assert!(!config::load(&path).unwrap().sharing_enabled);
}

#[test]
fn quit_queued_during_connect_disconnects_and_acknowledges_without_publication() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = mpsc::channel();
    let transport = Transport(
        Rc::default(),
        VecDeque::default(),
        Some((tx.clone(), Command::Quit)),
    );
    let events = transport.0.clone();
    let mut worker = Worker::new(
        dir.path().join("config.toml"),
        configured(),
        source(),
        |_| Ok(transport),
    )
    .unwrap();
    let status = worker.tick(Duration::ZERO, 100, &rx);
    assert_eq!(*events.borrow(), ["connect", "disconnect"]);
    assert!(status.shutdown);
    assert!(!status.active);
}

#[test]
fn clear_failure_survives_backoff_until_ack_even_if_config_save_fails() {
    for fail_save in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let transport = Transport(Rc::default(), VecDeque::from(["clear", "clear"]), None);
        let events = transport.0.clone();
        let mut worker =
            Worker::new(path.clone(), configured(), source(), |_| Ok(transport)).unwrap();
        let (tx, rx) = mpsc::channel();
        assert!(worker.tick(Duration::ZERO, 100, &rx).active);
        if fail_save {
            std::fs::write(&path, "broken = [").unwrap();
        }
        tx.send(Command::SetSharing(false)).unwrap();
        for millis in [1000, 1500, 2000, 3000, 3999] {
            let status = worker.tick(Duration::from_millis(millis), 101, &rx);
            assert!(!status.sharing);
            assert!(!status.active);
            assert!(
                status.message.contains("clear failed"),
                "at {millis}ms: {}",
                status.message
            );
            assert_eq!(status.message.contains("Could not save"), fail_save);
        }
        assert_eq!(
            *events.borrow(),
            [
                "connect",
                "set:Current",
                "clear",
                "disconnect",
                "connect",
                "clear",
                "disconnect",
            ]
        );
        let status = worker.tick(Duration::from_secs(4), 104, &rx);
        assert!(!status.sharing);
        assert!(!status.active);
        assert!(
            !status.message.contains("clear failed"),
            "{}",
            status.message
        );
        assert_eq!(status.message.contains("Could not save"), fail_save);
        assert_eq!(
            *events.borrow(),
            [
                "connect",
                "set:Current",
                "clear",
                "disconnect",
                "connect",
                "clear",
                "disconnect",
                "connect",
                "clear",
            ]
        );
        if fail_save {
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken = [");
            assert!(status.message.contains("not saved"));
        } else {
            assert!(!config::load(&path).unwrap().sharing_enabled);
        }
    }
}

struct StubCover {
    calls: std::sync::Arc<std::sync::Mutex<usize>>,
    after_lookup: Option<(mpsc::Sender<Command>, Command)>,
    artwork: Option<String>,
}
impl cadence_presence::cover::CoverSource for StubCover {
    fn artwork_url(&mut self, _: &Snapshot) -> Option<String> {
        *self.calls.lock().unwrap() += 1;
        if let Some((sender, command)) = self.after_lookup.take() {
            sender.send(command).unwrap();
        }
        self.artwork.clone()
    }
}

#[derive(Default)]
struct ActivityTransport(Rc<RefCell<Vec<Activity>>>);
impl PresenceTransport for ActivityTransport {
    fn connect(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn set(&mut self, activity: &Activity) -> Result<(), String> {
        self.0.borrow_mut().push(activity.clone());
        Ok(())
    }
    fn clear(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn disconnect(&mut self) {}
}

#[test]
fn cover_lookup_is_sharing_only_and_attached_to_activity() {
    let dir = tempfile::tempdir().unwrap();
    let calls = std::sync::Arc::new(std::sync::Mutex::new(0));
    let activities = Rc::new(RefCell::new(Vec::new()));
    let cover = StubCover {
        calls: calls.clone(),
        after_lookup: None,
        artwork: Some("https://is1-ssl.mzstatic.com/cover/600x600bb.jpg".into()),
    };
    let mut worker = Worker::new(
        dir.path().join("config.toml"),
        configured(),
        source(),
        |_| Ok(ActivityTransport(activities.clone())),
    )
    .unwrap()
    .with_cover(Box::new(cadence_presence::cover::CachedCover::new(
        cover, 8,
    )));
    let (_tx, rx) = mpsc::channel();
    assert!(worker.tick(Duration::ZERO, 100, &rx).active);
    assert_eq!(*calls.lock().unwrap(), 1);
    assert_eq!(
        activities.borrow()[0].artwork_url.as_deref(),
        Some("https://is1-ssl.mzstatic.com/cover/600x600bb.jpg")
    );
    // Cached source is not consulted again for the same selected track.
    worker.tick(Duration::from_secs(1), 101, &rx);
    assert_eq!(*calls.lock().unwrap(), 1);
}

#[test]
fn cover_lookup_is_skipped_when_sharing_is_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let calls = std::sync::Arc::new(std::sync::Mutex::new(0));
    let cover = StubCover {
        calls: calls.clone(),
        after_lookup: None,
        artwork: None,
    };
    let mut config = configured();
    config.sharing_enabled = false;
    let mut worker = Worker::new(dir.path().join("config.toml"), config, source(), |_| {
        Ok(ActivityTransport::default())
    })
    .unwrap()
    .with_cover(Box::new(cover));
    let (_tx, rx) = mpsc::channel();
    assert!(!worker.tick(Duration::ZERO, 100, &rx).active);
    assert_eq!(*calls.lock().unwrap(), 0);
}

#[test]
fn disable_queued_during_cover_lookup_prevents_publication() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = mpsc::channel();
    let activities = Rc::new(RefCell::new(Vec::new()));
    let cover = StubCover {
        calls: std::sync::Arc::new(std::sync::Mutex::new(0)),
        after_lookup: Some((tx, Command::SetSharing(false))),
        artwork: Some("https://is1-ssl.mzstatic.com/cover/600x600bb.jpg".into()),
    };
    let mut worker = Worker::new(
        dir.path().join("config.toml"),
        configured(),
        source(),
        |_| Ok(ActivityTransport(activities.clone())),
    )
    .unwrap()
    .with_cover(Box::new(cover));
    let status = worker.tick(Duration::ZERO, 100, &rx);
    assert!(!status.sharing);
    assert!(!status.active);
    assert!(
        activities.borrow().is_empty(),
        "must not publish after Disable"
    );
}

#[test]
fn quit_queued_during_cover_lookup_does_not_publish() {
    let dir = tempfile::tempdir().unwrap();
    let (tx, rx) = mpsc::channel();
    let activities = Rc::new(RefCell::new(Vec::new()));
    let cover = StubCover {
        calls: std::sync::Arc::new(std::sync::Mutex::new(0)),
        after_lookup: Some((tx, Command::Quit)),
        artwork: Some("https://is1-ssl.mzstatic.com/cover/600x600bb.jpg".into()),
    };
    let mut worker = Worker::new(
        dir.path().join("config.toml"),
        configured(),
        source(),
        |_| Ok(ActivityTransport(activities.clone())),
    )
    .unwrap()
    .with_cover(Box::new(cover));
    let status = worker.tick(Duration::ZERO, 100, &rx);
    assert!(status.shutdown);
    assert!(
        activities.borrow().is_empty(),
        "must not publish after Quit"
    );
}
