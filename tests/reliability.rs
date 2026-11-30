//! Opt-in synthetic load: no GUI, player, Automation or Discord discovery.
#[cfg(target_os = "macos")]
#[path = "fixtures/resources.rs"]
mod resources;

#[cfg(target_os = "macos")]
mod stress {
    use cadence_presence::{
        app::{Command, Worker},
        config::Config,
        model::{PlaybackState, Player, Snapshot},
        platform::{MediaError, MediaSource},
        presence::{Activity, PresenceTransport},
    };
    use std::{cell::Cell, rc::Rc, sync::mpsc, time::Duration};

    struct Source(Rc<Cell<usize>>);
    impl MediaSource for Source {
        fn poll(&mut self) -> Vec<Result<Snapshot, MediaError>> {
            let index = self.0.get();
            self.0.set(index + 1);
            match index % 5 {
                3 => vec![Err(MediaError::PermissionDenied(Player::Spotify))],
                4 => Vec::new(),
                _ => vec![Ok(Snapshot {
                    player: Player::Spotify,
                    state: if index % 5 == 2 {
                        PlaybackState::Paused
                    } else {
                        PlaybackState::Playing
                    },
                    title: if index % 5 == 0 {
                        "Synthetic A"
                    } else {
                        "Synthetic B"
                    }
                    .into(),
                    artist: "Synthetic".into(),
                    album: String::new(),
                    position_seconds: None,
                    duration_seconds: None,
                    observed_at_unix_seconds: None,
                })],
            }
        }
    }

    struct Transport(Rc<Cell<[usize; 4]>>, Rc<Cell<usize>>);
    impl Transport {
        fn operation(&self, index: usize, modulus: usize) -> Result<(), String> {
            let mut counts = self.0.get();
            counts[index] += 1;
            self.0.set(counts);
            if counts[index] % modulus == 0 {
                self.1.set(self.1.get() + 1);
                Err("synthetic transport error".into())
            } else {
                Ok(())
            }
        }
    }
    impl PresenceTransport for Transport {
        fn connect(&mut self) -> Result<(), String> {
            self.operation(0, 7)
        }
        fn set(&mut self, _: &Activity) -> Result<(), String> {
            self.operation(1, 11)
        }
        fn clear(&mut self) -> Result<(), String> {
            self.operation(2, 13)
        }
        fn disconnect(&mut self) {
            let mut counts = self.0.get();
            counts[3] += 1;
            self.0.set(counts);
        }
    }

    #[test]
    #[ignore = "explicit sustained headless reliability run"]
    fn sustained_worker_controller_transitions() {
        let before = super::resources::resources();
        let dir = tempfile::tempdir().unwrap();
        let polls = Rc::new(Cell::new(0));
        let counts = Rc::new(Cell::new([0; 4]));
        let failures = Rc::new(Cell::new(0));
        let config = Config {
            discord_application_id: Some("123".into()),
            ..Config::default()
        };
        let mut worker = Worker::new(
            dir.path().join("config.toml"),
            config,
            Source(polls.clone()),
            |_| Ok(Transport(counts.clone(), failures.clone())),
        )
        .unwrap();
        let (tx, rx) = mpsc::channel();
        let mut active = 0;
        for index in 0..100_000 {
            let status = worker.tick(Duration::from_secs(index * 32), 1000, &rx);
            assert!(!status.shutdown);
            assert!(status.message.len() < 1024);
            active += usize::from(status.active);
        }
        tx.send(Command::Quit).unwrap();
        assert!(
            worker
                .tick(Duration::from_secs(3_200_000), 1000, &rx)
                .shutdown
        );
        assert_eq!(polls.get(), 100_000);
        assert!(active > 0 && failures.get() > 0);
        drop(worker);
        let after = super::resources::assert_plateau(before);
        println!("worker_transitions=100000 polls={} active={active} operations={:?} injected_errors={} resources_before={before:?} resources_after={after:?}",
                 polls.get(), counts.get(), failures.get());
        assert_eq!(before, after);
    }
}
