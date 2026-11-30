#![cfg(target_os = "macos")]

use cadence_presence::{
    cover::CoverSource,
    model::{PlaybackState, Player, Snapshot},
    platform::macos::ItunesCover,
};

/// Opt-in network check against the public iTunes Search API. Uses a fixed,
/// non-personal query and never prints track metadata or the full URL.
#[test]
#[ignore = "explicit live iTunes artwork lookup"]
fn live_itunes_cover_lookup_returns_https_cdn_url() {
    let snapshot = Snapshot {
        player: Player::AppleMusic,
        state: PlaybackState::Playing,
        title: "Dancing Queen".into(),
        artist: "ABBA".into(),
        album: "Arrival".into(),
        position_seconds: None,
        duration_seconds: None,
        observed_at_unix_seconds: None,
    };
    let url = ItunesCover.artwork_url(&snapshot).expect("lookup failed");
    assert!(url.starts_with("https://"), "not https");
    assert!(url.contains("600x600bb"), "cover was not upgraded");
    println!("live cover lookup resolved a 600px HTTPS CDN asset");
}
