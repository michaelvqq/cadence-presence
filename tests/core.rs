use cadence_presence::model::{PlaybackState, Player, PlayerPreference, Snapshot};
use cadence_presence::selection::select;

fn playing(player: Player) -> Snapshot {
    Snapshot {
        player,
        state: PlaybackState::Playing,
        title: "Example".into(),
        artist: "Artist".into(),
        album: "Album".into(),
        position_seconds: Some(30.0),
        duration_seconds: Some(180.0),
        observed_at_unix_seconds: None,
    }
}

#[test]
fn auto_retains_current_playing_source() {
    let tracks = [playing(Player::AppleMusic), playing(Player::Spotify)];
    assert_eq!(
        select(&tracks, PlayerPreference::Automatic, Some(Player::Spotify))
            .map(|track| track.player),
        Some(Player::Spotify),
    );
}

#[test]
fn explicit_choice_does_not_fall_back() {
    let tracks = [playing(Player::Spotify)];
    assert!(select(&tracks, PlayerPreference::AppleMusic, None).is_none());
}

#[test]
fn empty_input_has_no_selection() {
    for preference in [
        PlayerPreference::Automatic,
        PlayerPreference::AppleMusic,
        PlayerPreference::Spotify,
    ] {
        assert!(select(&[], preference, Some(Player::AppleMusic)).is_none());
    }
}

#[test]
fn paused_and_stopped_sources_are_ineligible() {
    for state in [PlaybackState::Paused, PlaybackState::Stopped] {
        for player in [Player::AppleMusic, Player::Spotify] {
            let tracks = [Snapshot {
                state,
                ..playing(player)
            }];
            for preference in [
                PlayerPreference::Automatic,
                PlayerPreference::AppleMusic,
                PlayerPreference::Spotify,
            ] {
                assert!(select(&tracks, preference, Some(player)).is_none());
            }
        }
    }
}

#[test]
fn blank_titles_are_ineligible() {
    for title in ["", " \t\n", "\u{2003}"] {
        let tracks = [Snapshot {
            title: title.into(),
            ..playing(Player::AppleMusic)
        }];
        for preference in [PlayerPreference::Automatic, PlayerPreference::AppleMusic] {
            assert!(select(&tracks, preference, Some(Player::AppleMusic)).is_none());
        }
    }
}

#[test]
fn auto_prefers_apple_music_regardless_of_input_order() {
    for tracks in [
        [playing(Player::AppleMusic), playing(Player::Spotify)],
        [playing(Player::Spotify), playing(Player::AppleMusic)],
    ] {
        assert_eq!(
            select(&tracks, PlayerPreference::default(), None).map(|track| track.player),
            Some(Player::AppleMusic),
        );
    }
}

#[test]
fn auto_switches_when_current_player_pauses() {
    let tracks = [
        Snapshot {
            state: PlaybackState::Paused,
            ..playing(Player::AppleMusic)
        },
        playing(Player::Spotify),
    ];
    assert_eq!(
        select(
            &tracks,
            PlayerPreference::Automatic,
            Some(Player::AppleMusic)
        )
        .map(|track| track.player),
        Some(Player::Spotify),
    );
}

#[test]
fn auto_uses_available_source_when_current_is_missing_or_blank() {
    let spotify = playing(Player::Spotify);
    assert_eq!(
        select(
            std::slice::from_ref(&spotify),
            PlayerPreference::Automatic,
            Some(Player::AppleMusic),
        ),
        Some(&spotify),
    );
    let tracks = [
        Snapshot {
            title: " ".into(),
            ..playing(Player::AppleMusic)
        },
        spotify,
    ];
    assert_eq!(
        select(
            &tracks,
            PlayerPreference::Automatic,
            Some(Player::AppleMusic)
        ),
        Some(&tracks[1]),
    );
}

#[test]
fn explicit_preference_overrides_current_and_automatic_priority() {
    let tracks = [playing(Player::Spotify), playing(Player::AppleMusic)];
    assert_eq!(
        select(&tracks, PlayerPreference::Spotify, Some(Player::AppleMusic)),
        Some(&tracks[0]),
    );
    assert_eq!(
        select(&tracks, PlayerPreference::AppleMusic, Some(Player::Spotify)),
        Some(&tracks[1]),
    );
    assert!(select(
        &tracks[1..],
        PlayerPreference::Spotify,
        Some(Player::AppleMusic)
    )
    .is_none());
}

#[test]
fn nonblank_title_does_not_require_other_metadata() {
    let tracks = [Snapshot {
        title: "  Example  ".into(),
        artist: String::new(),
        album: String::new(),
        position_seconds: None,
        duration_seconds: None,
        observed_at_unix_seconds: None,
        ..playing(Player::Spotify)
    }];
    let selected = select(&tracks, PlayerPreference::Automatic, None).unwrap();
    assert!(std::ptr::eq(selected, &tracks[0]));
    assert_eq!(selected.title, "  Example  ");
}
