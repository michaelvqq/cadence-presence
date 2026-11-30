#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Player {
    AppleMusic,
    Spotify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaybackState {
    Playing,
    Paused,
    Stopped,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayerPreference {
    #[default]
    Automatic,
    AppleMusic,
    Spotify,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub player: Player,
    pub state: PlaybackState,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub position_seconds: Option<f64>,
    pub duration_seconds: Option<f64>,
    /// Unix seconds sampled beside the position read, truncated to whole seconds.
    /// Sources without an observation clock may omit this and use the caller's clock.
    pub observed_at_unix_seconds: Option<i64>,
}
