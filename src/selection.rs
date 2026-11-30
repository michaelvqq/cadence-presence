use crate::model::{PlaybackState, Player, PlayerPreference, Snapshot};

/// Selects a playing source with a nonblank title without modifying its metadata.
///
/// Automatic selection retains an eligible current player, then prefers Apple
/// Music over Spotify. Explicit preferences never fall back to another player.
pub fn select(
    snapshots: &[Snapshot],
    preference: PlayerPreference,
    current: Option<Player>,
) -> Option<&Snapshot> {
    let eligible = |player| {
        snapshots.iter().find(|snapshot| {
            snapshot.player == player
                && snapshot.state == PlaybackState::Playing
                && !snapshot.title.trim().is_empty()
        })
    };

    match preference {
        PlayerPreference::Automatic => current
            .and_then(eligible)
            .or_else(|| eligible(Player::AppleMusic))
            .or_else(|| eligible(Player::Spotify)),
        PlayerPreference::AppleMusic => eligible(Player::AppleMusic),
        PlayerPreference::Spotify => eligible(Player::Spotify),
    }
}
