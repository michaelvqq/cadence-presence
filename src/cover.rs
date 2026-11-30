//! Track cover lookup. Kept independent of transport so tests never touch the network.
use crate::model::Snapshot;
use std::collections::{HashMap, VecDeque};

pub trait CoverSource {
    /// Resolve a public HTTPS image URL for this track. `None` means no cover.
    fn artwork_url(&mut self, snapshot: &Snapshot) -> Option<String>;
}

/// Bounded FIFO cache, including negative results: a failed lookup must not be
/// retried on every poll for the same track.
pub struct CachedCover<S> {
    source: S,
    entries: HashMap<String, Option<String>>,
    order: VecDeque<String>,
    capacity: usize,
}

impl<S: CoverSource> CachedCover<S> {
    pub fn new(source: S, capacity: usize) -> Self {
        Self {
            source,
            entries: HashMap::new(),
            order: VecDeque::new(),
            capacity: capacity.max(1),
        }
    }
}

impl<S: CoverSource> CoverSource for CachedCover<S> {
    fn artwork_url(&mut self, snapshot: &Snapshot) -> Option<String> {
        let key = key(snapshot);
        if let Some(cached) = self.entries.get(&key) {
            return cached.clone();
        }
        let value = self.source.artwork_url(snapshot);
        if self.order.len() >= self.capacity {
            if let Some(old) = self.order.pop_front() {
                self.entries.remove(&old);
            }
        }
        self.entries.insert(key.clone(), value.clone());
        self.order.push_back(key);
        value
    }
}

fn key(snapshot: &Snapshot) -> String {
    format!(
        "{}\u{1f}{}\u{1f}{}",
        snapshot.title, snapshot.artist, snapshot.album
    )
}

/// Public iTunes Search API request; no account, token, or app secret.
/// A small result set lets a tribute/karaoke top hit be skipped in favour of a
/// later exact match without a second request.
pub fn search_url(snapshot: &Snapshot) -> String {
    format!(
        "https://itunes.apple.com/search?media=music&entity=song&limit=5&term={}",
        encode(&format!("{} {}", snapshot.artist, snapshot.title))
    )
}

/// Parse the first exactly matching result. Require the track name to match so a
/// fuzzy search cannot attach an unrelated cover; artists are matched when present.
pub fn parse_artwork(json: &str, snapshot: &Snapshot) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    value
        .get("results")?
        .as_array()?
        .iter()
        .find_map(|result| match_result(result, snapshot))
}

fn match_result(result: &serde_json::Value, snapshot: &Snapshot) -> Option<String> {
    let track = result.get("trackName")?.as_str()?;
    if !same(track, &snapshot.title) {
        return None;
    }
    if let Some(artist) = result.get("artistName").and_then(|value| value.as_str()) {
        if !snapshot.artist.is_empty() && !same(artist, &snapshot.artist) {
            return None;
        }
    }
    upgrade(result.get("artworkUrl100")?.as_str()?)
}

fn same(left: &str, right: &str) -> bool {
    left.trim().to_lowercase() == right.trim().to_lowercase()
}

/// Discord needs a public HTTPS image. Apple's CDN uses `/100x100bb.` variants;
/// request the 600px rendition rather than the thumbnail.
fn upgrade(url: &str) -> Option<String> {
    let url = url.trim();
    if !url.starts_with("https://") {
        return None;
    }
    Some(url.replacen("100x100bb", "600x600bb", 1))
}

fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 3);
    for byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(*byte as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{PlaybackState, Player};

    fn track(title: &str, artist: &str, album: &str) -> Snapshot {
        Snapshot {
            player: Player::AppleMusic,
            state: PlaybackState::Playing,
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            position_seconds: None,
            duration_seconds: None,
            observed_at_unix_seconds: None,
        }
    }

    struct Fixed {
        calls: usize,
    }

    impl CoverSource for Fixed {
        fn artwork_url(&mut self, _: &Snapshot) -> Option<String> {
            self.calls += 1;
            None
        }
    }

    #[test]
    fn repeated_tracks_hit_the_cache_even_when_negative() {
        let mut cover = CachedCover::new(Fixed { calls: 0 }, 4);
        assert_eq!(cover.artwork_url(&track("A", "B", "C")), None);
        assert_eq!(cover.artwork_url(&track("A", "B", "C")), None);
        assert_eq!(cover.artwork_url(&track("A", "B", "C")), None);
        assert_eq!(cover.source.calls, 1);
    }

    struct Positive {
        calls: usize,
    }

    impl CoverSource for Positive {
        fn artwork_url(&mut self, _: &Snapshot) -> Option<String> {
            self.calls += 1;
            Some("https://example.invalid/one.jpg".into())
        }
    }

    #[test]
    fn positive_results_are_cached_too() {
        let mut cover = CachedCover::new(Positive { calls: 0 }, 4);
        assert!(cover.artwork_url(&track("A", "B", "C")).is_some());
        assert!(cover.artwork_url(&track("A", "B", "C")).is_some());
        assert_eq!(cover.source.calls, 1);
    }

    #[test]
    fn cache_evicts_oldest_entries_at_capacity() {
        let mut cover = CachedCover::new(Fixed { calls: 0 }, 1);
        assert_eq!(cover.artwork_url(&track("A", "B", "C")), None);
        assert_eq!(cover.artwork_url(&track("D", "E", "F")), None);
        assert_eq!(cover.source.calls, 2);
        assert_eq!(cover.entries.len(), 1);
        // The evicted key is looked up again rather than served from the cache.
        assert_eq!(cover.artwork_url(&track("A", "B", "C")), None);
        assert_eq!(cover.source.calls, 3);
    }

    #[test]
    fn search_url_encodes_metadata() {
        let url = search_url(&track("Dancing Queen", "ABBA & friends", "Arrival"));
        assert!(url.starts_with("https://itunes.apple.com/search?"));
        assert!(url.contains("term=ABBA%20%26%20friends%20Dancing%20Queen"));
    }

    #[test]
    fn artwork_is_upgraded_and_must_be_https() {
        let json = r#"{"results":[{"trackName":"Dancing Queen","artistName":"ABBA",
            "artworkUrl100":"https://is1-ssl.mzstatic.com/image/thumb/a/100x100bb.jpg"}]}"#;
        assert_eq!(
            parse_artwork(json, &track("Dancing Queen", "ABBA", "Arrival")).as_deref(),
            Some("https://is1-ssl.mzstatic.com/image/thumb/a/600x600bb.jpg")
        );
    }

    #[test]
    fn mismatched_or_untrusted_results_are_rejected() {
        let wrong = r#"{"results":[{"trackName":"Other Song","artistName":"ABBA",
            "artworkUrl100":"https://is1-ssl.mzstatic.com/100x100bb.jpg"}]}"#;
        assert_eq!(
            parse_artwork(wrong, &track("Dancing Queen", "ABBA", "Arrival")),
            None
        );
        let insecure = r#"{"results":[{"trackName":"Dancing Queen","artistName":"ABBA",
            "artworkUrl100":"http://example.invalid/100x100bb.jpg"}]}"#;
        assert_eq!(
            parse_artwork(insecure, &track("Dancing Queen", "ABBA", "Arrival")),
            None
        );
        assert_eq!(
            parse_artwork("not json", &track("Dancing Queen", "ABBA", "Arrival")),
            None
        );
    }

    #[test]
    fn a_mismatched_top_hit_does_not_hide_a_later_exact_match() {
        let json = r#"{"results":[
            {"trackName":"Dancing Queen (Karaoke)","artistName":"Cover Band",
             "artworkUrl100":"https://is1-ssl.mzstatic.com/wrong/100x100bb.jpg"},
            {"trackName":"Dancing Queen","artistName":"ABBA",
             "artworkUrl100":"https://is1-ssl.mzstatic.com/right/100x100bb.jpg"}
        ]}"#;
        assert_eq!(
            parse_artwork(json, &track("Dancing Queen", "ABBA", "Arrival")).as_deref(),
            Some("https://is1-ssl.mzstatic.com/right/600x600bb.jpg")
        );
    }
}
