//! macOS Discord desktop IPC. No token, hard-coded application ID, or player APIs.
use super::{text, wire::Channel, Activity, PresenceTransport};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub struct DiscordTransport {
    application_id: String,
    paths: Vec<PathBuf>,
    timeout: Duration,
    channel: Option<Channel>,
    nonce: u64,
}

impl DiscordTransport {
    /// Construct without connecting. Discovery is limited to local IPC sockets.
    pub fn new(application_id: &str) -> Result<Self, String> {
        Self::build(application_id, socket_paths(), Duration::from_secs(1))
    }

    /// Use exactly this endpoint, with no discovery fallback (also useful for tests).
    pub fn with_socket_path(
        application_id: &str,
        path: impl AsRef<Path>,
        timeout: Duration,
    ) -> Result<Self, String> {
        Self::build(application_id, vec![path.as_ref().to_owned()], timeout)
    }

    fn build(application_id: &str, paths: Vec<PathBuf>, timeout: Duration) -> Result<Self, String> {
        if !crate::config::valid_application_id(application_id) {
            return Err(crate::config::ConfigError::InvalidApplicationId.to_string());
        }
        if timeout.is_zero() || Instant::now().checked_add(timeout).is_none() {
            return Err("Discord IPC timeout must be positive and representable".into());
        }
        Ok(Self {
            application_id: application_id.to_owned(),
            paths,
            timeout,
            channel: None,
            nonce: 0,
        })
    }

    fn command(&mut self, activity: Value) -> Result<(), String> {
        self.nonce = self.nonce.wrapping_add(1);
        let nonce = self.nonce.to_string();
        let deadline = Instant::now() + self.timeout;
        let result = (|| {
            let channel = self
                .channel
                .as_mut()
                .ok_or("Discord IPC is not connected")?;
            channel.send(
                1,
                &json!({
                    "cmd":"SET_ACTIVITY",
                    "args":{"pid":std::process::id(), "activity":activity},
                    "nonce":nonce,
                }),
                deadline,
            )?;
            loop {
                let response = channel.frame(deadline)?;
                if response["nonce"] != nonce {
                    continue;
                }
                if response["evt"] == "ERROR" {
                    return Err("Discord rejected activity command".into());
                }
                if response["cmd"] != "SET_ACTIVITY" {
                    return Err("Discord returned an unexpected command".into());
                }
                return Ok(());
            }
        })();
        if result.is_err() {
            self.disconnect();
        }
        result
    }
}

impl PresenceTransport for DiscordTransport {
    fn connect(&mut self) -> Result<(), String> {
        self.disconnect();
        let deadline = Instant::now() + self.timeout;
        for path in &self.paths {
            let Ok(mut channel) = Channel::connect(path, deadline) else {
                continue;
            };
            let result: Result<(), String> = (|| {
                channel.send(0, &json!({"v":1,"client_id":self.application_id}), deadline)?;
                let response = channel.frame(deadline)?;
                if response["cmd"] != "DISPATCH" || response["evt"] != "READY" {
                    return Err("Discord IPC handshake was not READY".into());
                }
                Ok(())
            })();
            result?;
            self.channel = Some(channel);
            return Ok(());
        }
        Err("Discord desktop IPC is unavailable".into())
    }

    fn set(&mut self, activity: &Activity) -> Result<(), String> {
        self.command(payload(activity))
    }

    fn clear(&mut self) -> Result<(), String> {
        self.command(Value::Null)
    }

    fn disconnect(&mut self) {
        // Dropping the socket cannot wait for a remote close acknowledgment.
        self.channel = None;
    }
}

fn payload(activity: &Activity) -> Value {
    let mut value = json!({"type":2});
    // Discord's compact status line shows a single field, so the title line
    // carries the artist too ("Track — Artist"); the album goes underneath.
    let (title, state) = match (
        activity.title.is_empty(),
        activity.artist.is_empty(),
        activity.album.is_empty(),
    ) {
        (false, false, _) => (
            text(&format!("{} — {}", activity.title, activity.artist)),
            text(&activity.album),
        ),
        (false, true, _) => (text(&activity.title), text(&activity.album)),
        (true, false, false) => (
            String::new(),
            format!("{} — {}", text(&activity.artist), text(&activity.album)),
        ),
        (true, false, true) => (String::new(), text(&activity.artist)),
        (true, true, _) => (String::new(), text(&activity.album)),
    };
    if !title.is_empty() {
        value["details"] = title.clone().into();
    }
    if !state.is_empty() {
        value["state"] = text(&state).into();
    }
    // Without this, Discord's compact status line ("Listening to …" in the
    // member list) shows the application name instead of the track.
    // 2 = details (title), 1 = state (artist/album).
    if !title.is_empty() {
        value["status_display_type"] = 2.into();
    } else if !state.is_empty() {
        value["status_display_type"] = 1.into();
    }
    if let Some((start, end)) = activity.timestamps {
        if start >= 0 && end > start {
            value["timestamps"] = json!({"start":start,"end":end});
        }
    }
    if let Some(url) = activity
        .artwork_url
        .as_deref()
        .filter(|url| url.starts_with("https://") && url.len() <= 256)
    {
        value["assets"] = json!({"large_image": url});
    }
    value
}

fn socket_paths() -> Vec<PathBuf> {
    let mut roots = vec![std::env::temp_dir(), PathBuf::from("/tmp")];
    for key in ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"] {
        if let Some(root) = std::env::var_os(key).filter(|root| !root.is_empty()) {
            roots.push(root.into());
        }
    }
    let mut paths = Vec::new();
    for root in roots {
        for index in 0..10 {
            let path = root.join(format!("discord-ipc-{index}"));
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    paths
}
