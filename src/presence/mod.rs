use crate::model::Snapshot;
use std::time::Duration;

#[cfg(target_os = "macos")]
pub mod discord;
#[cfg(target_os = "macos")]
mod wire;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub artwork_url: Option<String>,
    pub timestamps: Option<(i64, i64)>,
}

/// Discord text fields are limited to 128 bytes. Never split a UTF-8 codepoint.
pub(super) fn text(value: &str) -> String {
    let mut end = value.len().min(128);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}

pub fn project(snapshot: &Snapshot, now_seconds: i64) -> Activity {
    project_with_artwork(snapshot, now_seconds, None)
}

pub fn project_with_artwork(
    snapshot: &Snapshot,
    now_seconds: i64,
    artwork_url: Option<String>,
) -> Activity {
    Activity {
        title: text(&snapshot.title),
        artist: text(&snapshot.artist),
        album: text(&snapshot.album),
        artwork_url,
        timestamps: timestamps(snapshot, now_seconds),
    }
}

fn timestamps(snapshot: &Snapshot, now: i64) -> Option<(i64, i64)> {
    let now = snapshot.observed_at_unix_seconds.unwrap_or(now);
    let position = snapshot.position_seconds?;
    let duration = snapshot.duration_seconds?;
    if !position.is_finite()
        || !duration.is_finite()
        || position < 0.0
        || position >= duration
        || duration >= i64::MAX as f64
        || now < position.ceil() as i64
    {
        return None;
    }
    let start = now.checked_sub(position.floor() as i64)?;
    let end = start.checked_add(duration.ceil() as i64)?;
    (start >= 0 && end > start).then_some((start, end))
}

pub trait PresenceTransport {
    fn connect(&mut self) -> Result<(), String>;
    fn set(&mut self, activity: &Activity) -> Result<(), String>;
    fn clear(&mut self) -> Result<(), String>;
    fn disconnect(&mut self);
}

pub struct PresenceController<T: PresenceTransport> {
    transport: T,
    connected: bool,
    published: Option<Activity>,
    pending_clear: bool,
    last_publish: Duration,
    retry_at: Duration,
    failures: u32,
    last_error: Option<String>,
}

impl<T: PresenceTransport> PresenceController<T> {
    pub fn is_active(&self) -> bool {
        self.connected && self.published.is_some()
    }

    /// Outstanding failure, retained across no-op/backoff ticks and successful
    /// handshakes. Only an acknowledged set/clear resolves it.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn new(transport: T) -> Self {
        Self {
            transport,
            connected: false,
            published: None,
            pending_clear: false,
            last_publish: Duration::ZERO,
            retry_at: Duration::ZERO,
            failures: 0,
            last_error: None,
        }
    }

    /// `now` is monotonic elapsed time, independent of the Unix projection clock.
    /// `None` means disabled, paused, stopped, or no eligible source.
    pub fn tick(&mut self, desired: Option<Activity>, now: Duration) -> Result<(), String> {
        self.prepare(desired.is_some(), now)?;
        self.publish_prepared(desired, now)
    }

    /// May block on connection/handshake, but never publishes or caches activity.
    /// Command-owning callers must drain commands after this returns, then compute
    /// the latest desired state for `publish_prepared`.
    pub fn prepare(&mut self, wants_activity: bool, now: Duration) -> Result<(), String> {
        if !wants_activity && !self.pending_clear {
            return Ok(());
        }
        if !self.connected {
            if now < self.retry_at {
                return Ok(());
            }
            if let Err(error) = self.transport.connect() {
                let error = if self.pending_clear {
                    format!("Activity clear still unacknowledged; could not reconnect: {error}")
                } else {
                    format!("Could not connect: {error}")
                };
                return self.failed(error, now);
            }
            self.connected = true;
        }
        Ok(())
    }

    /// Publish only on an already prepared connection; never connects or retries.
    /// `None` cancels publication and clears any previously attempted activity.
    pub fn publish_prepared(
        &mut self,
        mut desired: Option<Activity>,
        now: Duration,
    ) -> Result<(), String> {
        if !self.connected || (desired.is_none() && !self.pending_clear) {
            return Ok(());
        }

        if let (Some(previous), Some(next)) = (&self.published, &mut desired) {
            if previous.title == next.title
                && previous.artist == next.artist
                && previous.album == next.album
            {
                if let (Some((a, b)), Some((c, d))) = (previous.timestamps, next.timestamps) {
                    if a.abs_diff(c) <= 3 && b.abs_diff(d) <= 3 {
                        next.timestamps = previous.timestamps;
                    }
                }
            }
        }

        let result = match &desired {
            Some(activity)
                if self.published.as_ref() != Some(activity)
                    || now.saturating_sub(self.last_publish) >= Duration::from_secs(15) =>
            {
                // Even an error can follow a successful write with a lost reply.
                self.pending_clear = true;
                self.transport.set(activity)
            }
            Some(_) => return Ok(()),
            None => self.transport.clear(),
        };
        match result {
            Ok(()) => {
                self.pending_clear = desired.is_some();
                self.published = desired;
                self.last_publish = now;
                self.failures = 0;
                self.last_error = None;
                Ok(())
            }
            Err(error) => {
                let operation = if desired.is_some() {
                    "publish"
                } else {
                    "clear"
                };
                self.failed(format!("Could not {operation} activity: {error}"), now)
            }
        }
    }

    fn failed(&mut self, error: String, now: Duration) -> Result<(), String> {
        self.transport.disconnect();
        self.connected = false;
        self.published = None;
        let delay = [1, 2, 4, 8, 16, 30][self.failures.min(5) as usize];
        self.failures = self.failures.saturating_add(1);
        self.retry_at = now.saturating_add(Duration::from_secs(delay));
        self.last_error = Some(error.clone());
        Err(error)
    }

    /// Best-effort clear on an existing connection; never reconnect during exit.
    pub fn shutdown(&mut self) {
        if self.connected {
            if self.pending_clear {
                self.last_error = match self.transport.clear() {
                    Ok(()) => None,
                    Err(error) => {
                        Some(format!("Could not clear activity during shutdown: {error}"))
                    }
                };
            }
            self.transport.disconnect();
        }
        self.connected = false;
        self.pending_clear = false;
        self.published = None;
    }
}
