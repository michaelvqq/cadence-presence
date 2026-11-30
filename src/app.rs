//! UI-independent coordination. `tick` takes explicit clocks and never sleeps.
use crate::{
    config::{self, Config},
    cover::CoverSource,
    model::{Player, PlayerPreference, Snapshot},
    platform::MediaSource,
    presence::{project_with_artwork, PresenceController, PresenceTransport},
    selection::select,
};
use std::{
    path::PathBuf,
    sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const POLL_INTERVAL: Duration = Duration::from_secs(2);

/// One terminal error notification; successful shutdown already has a status ack.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn supervise_worker(
    worker: impl FnOnce() -> Result<(), String>,
    failed: impl FnOnce(String),
) {
    // This is a Rust worker-thread boundary, not an Objective-C exception
    // boundary. Abort, OOM and forced termination are deliberately not covered.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(worker))
        .unwrap_or_else(|_| Err("worker panicked; activity cleanup was not acknowledged".into()));
    if let Err(error) = result {
        failed(error);
    }
}

pub enum Command {
    SetSharing(bool),
    SetPlayer(PlayerPreference),
    Quit,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub sharing: bool,
    pub player: PlayerPreference,
    pub active: bool,
    pub message: String,
    /// Sent only after best-effort clear and disconnect have finished.
    pub shutdown: bool,
}

pub struct Worker<M: MediaSource, T: PresenceTransport> {
    path: PathBuf,
    config: Config,
    privacy_disabled: bool,
    source: M,
    controller: Option<PresenceController<T>>,
    cover: Option<Box<dyn CoverSource + Send>>,
    snapshots: Vec<Snapshot>,
    current: Option<Player>,
    next_poll: Duration,
    poll_errors: Vec<String>,
    save_error: Option<String>,
    shutdown: bool,
}

impl<M: MediaSource, T: PresenceTransport> Worker<M, T> {
    /// The factory is deliberately not called in detection-only mode.
    pub fn new(
        path: PathBuf,
        config: Config,
        source: M,
        transport: impl FnOnce(&str) -> Result<T, String>,
    ) -> Result<Self, String> {
        config.validate().map_err(|error| error.to_string())?;
        let controller = config
            .discord_application_id
            .as_deref()
            .map(transport)
            .transpose()?
            .map(PresenceController::new);
        Ok(Self {
            path,
            config,
            privacy_disabled: false,
            source,
            controller,
            cover: None,
            snapshots: Vec::new(),
            current: None,
            next_poll: Duration::ZERO,
            poll_errors: Vec::new(),
            save_error: None,
            shutdown: false,
        })
    }

    /// Optional cover lookup. Only consulted when sharing is enabled and a
    /// playing track is selected.
    pub fn with_cover(mut self, cover: Box<dyn CoverSource + Send>) -> Self {
        self.cover = Some(cover);
        self
    }

    fn command(&mut self, command: Command, now: Duration) {
        if self.shutdown {
            return;
        }
        if matches!(command, Command::Quit) {
            if let Some(controller) = &mut self.controller {
                controller.shutdown();
            }
            self.shutdown = true;
            return;
        }
        let mut candidate = self.config.clone();
        match command {
            Command::SetSharing(enabled) => {
                candidate.sharing_enabled = enabled;
                if !enabled {
                    self.privacy_disabled = true;
                    // Privacy takes effect before any filesystem operation.
                    if let Some(controller) = &mut self.controller {
                        // Failure remains in controller.last_error until a clear
                        // or subsequent publication is actually acknowledged.
                        let _ = controller.tick(None, now);
                    }
                }
            }
            Command::SetPlayer(player) => candidate.player = player,
            Command::Quit => unreachable!(),
        }
        match config::save(&self.path, &candidate) {
            Ok(()) => {
                self.config = candidate;
                if matches!(command, Command::SetSharing(_)) {
                    self.privacy_disabled = false;
                }
                self.save_error = None;
                self.next_poll = now;
            }
            Err(error) => self.save_error = Some(format!("Could not save preferences: {error}")),
        }
    }

    fn drain(&mut self, commands: &Receiver<Command>, now: Duration) {
        loop {
            match commands.try_recv() {
                Ok(command) => self.command(command, now),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.command(Command::Quit, now);
                    break;
                }
            }
            if self.shutdown {
                break;
            }
        }
    }

    pub fn tick(
        &mut self,
        now: Duration,
        unix_seconds: i64,
        commands: &Receiver<Command>,
    ) -> Status {
        self.drain(commands, now);
        if !self.shutdown && now >= self.next_poll {
            let results = self.source.poll();
            self.snapshots.clear();
            self.poll_errors.clear();
            for result in results {
                match result {
                    Ok(snapshot) => self.snapshots.push(snapshot),
                    Err(error) => self.poll_errors.push(error.to_string()),
                }
            }
            self.next_poll = now.saturating_add(POLL_INTERVAL);
            // Polling can block. Never publish before honoring commands received meanwhile.
            self.drain(commands, now);
        }
        if !self.shutdown {
            let wants_activity = self.config.sharing_enabled
                && !self.privacy_disabled
                && select(&self.snapshots, self.config.player, self.current).is_some();
            if let Some(controller) = &mut self.controller {
                // Connection/handshake may block just like media polling.
                // Publication below must never initiate another connection.
                let _ = controller.prepare(wants_activity, now);
            }
            self.drain(commands, now);
        }
        let sharing = self.config.sharing_enabled && !self.privacy_disabled;
        let mut selected = select(&self.snapshots, self.config.player, self.current);
        let previous = selected.map(|snapshot| snapshot.player);
        self.current = previous;
        let mut errors = self.poll_errors.clone();
        // Cover lookup may use the network and block. Resolve only while sharing a
        // playing track, then honor commands that arrived during the lookup.
        let mut artwork = None;
        if !self.shutdown && sharing && self.controller.is_some() {
            if let (Some(cover), Some(snapshot)) = (self.cover.as_mut(), selected) {
                artwork = cover.artwork_url(snapshot);
                self.drain(commands, now);
            }
        }
        let sharing = self.config.sharing_enabled && !self.privacy_disabled;
        selected = if self.shutdown {
            None
        } else {
            select(&self.snapshots, self.config.player, self.current)
        };
        let selected = selected.filter(|_| sharing);
        if selected.map(|snapshot| snapshot.player) != previous {
            // Selection changed during a blocking lookup: never attach its cover.
            artwork = None;
        }
        if !self.shutdown {
            if let Some(controller) = &mut self.controller {
                let desired = selected
                    .map(|snapshot| project_with_artwork(snapshot, unix_seconds, artwork.clone()));
                let _ = controller.publish_prepared(desired, now);
            }
        }
        if let Some(error) = self
            .controller
            .as_ref()
            .and_then(PresenceController::last_error)
        {
            errors.push(format!("Discord: {error}"));
        }
        let active = self
            .controller
            .as_ref()
            .is_some_and(PresenceController::is_active);
        let summary = if self.shutdown {
            "Stopped"
        } else if !sharing {
            if self.privacy_disabled && self.config.sharing_enabled {
                "Sharing disabled for this session; privacy preference not saved"
            } else {
                "Sharing disabled"
            }
        } else if self.controller.is_none() {
            "Discord configuration required; detection only"
        } else if active {
            "Sharing active"
        } else {
            "No activity shared"
        };
        if let Some(error) = &self.save_error {
            errors.push(error.clone());
        }
        Status {
            sharing,
            player: self.config.player,
            active,
            message: std::iter::once(summary.to_owned())
                .chain(errors)
                .collect::<Vec<_>>()
                .join("; "),
            shutdown: self.shutdown,
        }
    }
}

/// Blocking worker driver. Native UI handles must remain on the calling UI thread.
pub fn run_worker<M: MediaSource, T: PresenceTransport>(
    path: PathBuf,
    config: Config,
    commands: Receiver<Command>,
    status: impl FnMut(Status),
    source: M,
    transport: impl FnOnce(&str) -> Result<T, String>,
) -> Result<(), String> {
    let worker = Worker::new(path, config, source, transport)?;
    drive(worker, commands, status)
}

/// Same driver with an optional cover resolver (used by the native app).
pub fn run_worker_with_cover<M: MediaSource, T: PresenceTransport>(
    path: PathBuf,
    config: Config,
    commands: Receiver<Command>,
    status: impl FnMut(Status),
    source: M,
    transport: impl FnOnce(&str) -> Result<T, String>,
    cover: Box<dyn CoverSource + Send>,
) -> Result<(), String> {
    let worker = Worker::new(path, config, source, transport)?.with_cover(cover);
    drive(worker, commands, status)
}

fn drive<M: MediaSource, T: PresenceTransport>(
    mut worker: Worker<M, T>,
    commands: Receiver<Command>,
    mut status: impl FnMut(Status),
) -> Result<(), String> {
    let start = Instant::now();
    loop {
        let now = start.elapsed();
        let unix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs()
            .min(i64::MAX as u64) as i64;
        let update = worker.tick(now, unix, &commands);
        let shutdown = update.shutdown;
        status(update);
        if shutdown {
            return Ok(());
        }
        let timeout = worker.next_poll.saturating_sub(start.elapsed());
        match commands.recv_timeout(timeout) {
            Ok(command) => worker.command(command, start.elapsed()),
            Err(RecvTimeoutError::Disconnected) => worker.command(Command::Quit, start.elapsed()),
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(test)]
mod supervision_tests {
    use super::*;
    use std::{sync::mpsc, thread};

    #[test]
    fn worker_panic_notifies_once_and_thread_completes() {
        let (tx, rx) = mpsc::channel();
        let task = thread::spawn(move || {
            supervise_worker(
                || panic!("private track/config payload"),
                |error| {
                    tx.send(error).unwrap();
                },
            );
        });
        assert!(task.join().is_ok(), "supervisor let worker unwind escape");
        let error = rx.recv_timeout(Duration::from_secs(1)).unwrap();
        assert_eq!(
            error,
            "worker panicked; activity cleanup was not acknowledged"
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn worker_result_and_orderly_ack_are_not_double_notified() {
        let mut failures = Vec::new();
        supervise_worker(
            || Err("existing failure".into()),
            |error| failures.push(error),
        );
        assert_eq!(failures, ["existing failure"]);
        let mut acknowledged = 0;
        supervise_worker(
            || {
                acknowledged += 1;
                Ok(())
            },
            |error| failures.push(error),
        );
        assert_eq!(acknowledged, 1);
        assert_eq!(failures, ["existing failure"]);
    }

    #[test]
    fn supervised_orderly_worker_preserves_shutdown_ack() {
        struct NoMedia;
        impl MediaSource for NoMedia {
            fn poll(&mut self) -> Vec<Result<Snapshot, crate::platform::MediaError>> {
                panic!("quit must precede polling")
            }
        }
        struct NoTransport;
        impl PresenceTransport for NoTransport {
            fn connect(&mut self) -> Result<(), String> {
                unreachable!()
            }
            fn set(&mut self, _: &crate::presence::Activity) -> Result<(), String> {
                unreachable!()
            }
            fn clear(&mut self) -> Result<(), String> {
                unreachable!()
            }
            fn disconnect(&mut self) {
                unreachable!()
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let (commands, receiver) = mpsc::channel();
        commands.send(Command::Quit).unwrap();
        let mut acknowledgments = 0;
        let mut failures = 0;
        supervise_worker(
            || {
                run_worker(
                    dir.path().join("unused.toml"),
                    Config::default(),
                    receiver,
                    |status| {
                        assert!(status.shutdown);
                        acknowledgments += 1;
                    },
                    NoMedia,
                    |_| -> Result<NoTransport, String> { unreachable!() },
                )
            },
            |_| failures += 1,
        );
        assert_eq!((acknowledgments, failures), (1, 0));
    }
}
