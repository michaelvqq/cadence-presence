#![cfg(target_os = "macos")]

use cadence_presence::{
    model::{PlaybackState, Player},
    platform::{macos::decode_snapshot, MediaError},
    presence::project,
};

#[test]
fn observation_anchor_is_used_instead_of_poll_entry_clock() {
    let track = decode_snapshot(
        Player::AppleMusic,
        r#"{"running":true,"state":"playing","title":"x","position":30,"duration":180,"observed_at_unix_seconds":1000.75}"#,
    ).unwrap().unwrap();
    assert_eq!(project(&track, 990).timestamps, Some((970, 1150)));
    assert_eq!(track.observed_at_unix_seconds, Some(1000));
}

#[test]
fn invalid_or_absent_observation_anchors_are_unavailable() {
    for anchor in [
        "null",
        "-1",
        r#""NaN""#,
        r#""Infinity""#,
        "true",
        "1e400",
        "9223372036854775808",
        "1e30",
    ] {
        let json = format!(
            r#"{{"running":true,"state":"playing","title":"x","position":30,"duration":180,"observed_at_unix_seconds":{anchor}}}"#
        );
        let track = decode_snapshot(Player::AppleMusic, &json).unwrap().unwrap();
        assert_eq!(track.observed_at_unix_seconds, None, "{anchor}");
        assert_eq!(
            project(&track, 1000).timestamps,
            Some((970, 1150)),
            "{anchor}"
        );
    }
    let track = decode_snapshot(Player::AppleMusic, include_str!("fixtures/music.json"))
        .unwrap()
        .unwrap();
    assert_eq!(track.observed_at_unix_seconds, None);
}

#[test]
fn spotify_duration_is_milliseconds() {
    let track = decode_snapshot(Player::Spotify, include_str!("fixtures/spotify.json"))
        .unwrap()
        .unwrap();
    assert_eq!(track.duration_seconds, Some(180.0));
    assert_eq!(track.position_seconds, Some(30.5));
    assert_eq!(track.observed_at_unix_seconds, Some(1000));
}

#[test]
fn music_duration_is_seconds() {
    let track = decode_snapshot(Player::AppleMusic, include_str!("fixtures/music.json"))
        .unwrap()
        .unwrap();
    assert_eq!(track.duration_seconds, Some(180.0));
    // Legacy/synthetic sources may omit the observation clock.
    assert_eq!(track.observed_at_unix_seconds, None);
}

#[test]
fn metadata_survives_json_and_optional_fields_default() {
    let track = decode_snapshot(
        Player::AppleMusic,
        r#"{"running":true,"state":"paused","title":"\"雪\"\n| 🎵"}"#,
    )
    .unwrap()
    .unwrap();
    assert_eq!(track.title, "\"雪\"\n| 🎵");
    assert_eq!(track.artist, "");
    assert_eq!(track.album, "");
    assert_eq!(track.state, PlaybackState::Paused);
    assert_eq!(track.position_seconds, None);
    assert_eq!(track.duration_seconds, None);
}

#[test]
fn absent_and_stopped_players_have_no_snapshot() {
    for json in [
        r#"{"running":false}"#,
        r#"{"running":true,"state":"stopped"}"#,
    ] {
        assert!(decode_snapshot(Player::Spotify, json).unwrap().is_none());
    }
}

#[test]
fn rejects_malformed_required_fields() {
    for json in [
        "not json",
        "{}",
        r#"{"running":"true"}"#,
        r#"{"running":true}"#,
        r#"{"running":true,"state":"unknown","title":"x"}"#,
        r#"{"running":true,"state":"playing"}"#,
        r#"{"running":true,"state":"playing","title":42}"#,
        r#"{"running":true,"state":"playing","title":"x","artist":42}"#,
    ] {
        assert!(matches!(
            decode_snapshot(Player::Spotify, json),
            Err(MediaError::InvalidOutput(Player::Spotify, _))
        ));
    }
}

#[test]
fn invalid_timing_is_unavailable() {
    for timing in ["null", "-1", r#""NaN""#, r#""Infinity""#, "true", "1e400"] {
        let json = format!(
            r#"{{"running":true,"state":"playing","title":"x","position":{timing},"duration":{timing}}}"#
        );
        let track = decode_snapshot(Player::Spotify, &json).unwrap().unwrap();
        assert_eq!(track.position_seconds, None);
        assert_eq!(track.duration_seconds, None);
    }
}
