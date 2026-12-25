//! Home/browse over `ytmusic-rs`: live `get_home` wrappers + offline mocks.
//!
//! Every entry point calls `super::check_gate` before touching data. The
//! `live_*` entry points additionally restore the keyring session into an
//! ephemeral client (see [`super::live_client`]) and return Rust-decided
//! status lines for the status labels — failures are explicit, never
//! silent mocks. `*_mock` entry points are offline-test-only.

use crate::models::{Album, Artist, Track};
#[cfg(test)]
use crate::models::mock_tracks;
use crate::models::{albums_from_shelves, artists_from_shelves, tracks_from_shelves};

use super::{FetchError, fetch_error_message, live_client};

/// Rows per live home fetch (shelf count passed to `get_home`).
pub const HOME_LIMIT: usize = 10;

/// The last home shelves, shared by the songs, albums and artists so that they
/// cost one request together.
static HOME_CACHE: std::sync::Mutex<Option<Vec<serde_json::Value>>> = std::sync::Mutex::new(None);

/// Drop the cached home shelves (account switch / logout).
pub fn clear_home_cache() {
    if let Ok(mut cache) = HOME_CACHE.lock() {
        *cache = None;
    }
    crate::disk_cache::remove("home");
}

fn store_home_cache(shelves: Vec<serde_json::Value>) {
    crate::disk_cache::write("home", &serde_json::Value::Array(shelves.clone()));
    if let Ok(mut cache) = HOME_CACHE.lock() {
        *cache = Some(shelves);
    }
}

/// Fetch the live shelves WITHOUT touching the cache (background thread).
fn fetch_home_shelves(gate_status: &str) -> Result<Vec<serde_json::Value>, String> {
    let gate = super::gate_from_status_str(gate_status);
    super::check_gate(&gate).map_err(fetch_error_message)?;
    let (yt, _gate) = live_client(gate_status)?;
    let rt = live_runtime()?;
    rt.block_on(fetch_shelves(&yt, HOME_LIMIT))
        .map_err(|_| fetch_error_message(FetchError::Transport))
}

/// Where a home response keeps its section list: the first page, then the
/// continuation pages.
const FIRST_PAGE: &str =
    "/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer";
const NEXT_PAGE: &str = "/continuationContents/sectionListContinuation";

/// Same rows as `YTMusic::get_home`, which copies every page several times
/// while paging (25 MB at once for a 0.4 MB result). Here one page is in
/// memory at a time, since the allocator keeps whatever the peak needed.
async fn fetch_shelves(
    yt: &ytmusicapi::YTMusic,
    limit: usize,
) -> ytmusicapi::Result<Vec<serde_json::Value>> {
    let request = |key: &str, value: String| {
        let mut body = serde_json::Map::new();
        body.insert(key.to_string(), value.into());
        yt.debug_send_request("browse", body)
    };
    let page = request("browseId", "FEmusic_home".to_string()).await?;
    let Some((rows, mut next)) = take_page(page, FIRST_PAGE) else {
        return Err(ytmusicapi::Error::Navigation("home has no section list".into()));
    };
    let mut shelves = ytmusicapi::parsers::browsing::parse_mixed_content(&rows);
    drop(rows);
    while let Some(token) = next.take().filter(|_| shelves.len() < limit) {
        let page = request("continuation", token).await?;
        let Some((rows, after)) = take_page(page, NEXT_PAGE) else {
            break;
        };
        let more = ytmusicapi::parsers::browsing::parse_mixed_content(&rows);
        if more.is_empty() {
            break;
        }
        shelves.extend(more);
        next = after;
    }
    Ok(shelves)
}

/// Move the rows of the section list at `path` out of `page`, with the token
/// of the page after it, if any.
fn take_page(
    mut page: serde_json::Value,
    path: &str,
) -> Option<(Vec<serde_json::Value>, Option<String>)> {
    let list = page.pointer_mut(path)?;
    let next = list
        .pointer("/continuations/0/nextContinuationData/continuation")
        .and_then(serde_json::Value::as_str)
        .map(str::to_string);
    match list.get_mut("contents").map(serde_json::Value::take) {
        Some(serde_json::Value::Array(rows)) => Some((rows, next)),
        _ => Some((Vec::new(), next)),
    }
}

/// Home shelves for the three model lanes: the cached ones, else one
/// fetch. Gate-checked before the cache is read, so a blocked session never
/// sees saved rows. `Err` carries the display-ready failure line.
pub fn live_home_shelves(gate_status: &str) -> Result<Vec<serde_json::Value>, String> {
    let gate = super::gate_from_status_str(gate_status);
    super::check_gate(&gate).map_err(fetch_error_message)?;
    if let Ok(cache) = HOME_CACHE.lock() {
        if let Some(shelves) = cache.as_ref() {
            return Ok(shelves.clone());
        }
    }
    let shelves = fetch_home_shelves(gate_status)?;
    store_home_cache(shelves.clone());
    Ok(shelves)
}

/// Offline home rows: gate-checked mock (no network). Offline-test-only —
/// the live path uses [`live_home_tracks`] and never falls back here.
#[cfg(test)]
pub fn home_mock(gate: &crate::premium_gate::PremiumGate) -> Result<Vec<Track>, FetchError> {
    super::check_gate(gate)?;
    Ok(mock_tracks())
}

/// Status line for a filled home lane.
fn home_status_line(count: usize, noun: &str) -> String {
    if count == 0 {
        "Nothing on home right now.".to_string()
    } else {
        format!("Live home • {count} {noun}")
    }
}

/// Build the current-thread runtime for the live home lane (fail-closed).
fn live_runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| fetch_error_message(FetchError::Transport))
}

/// LIVE home tracks: session → gate → `get_home` → rows. `Ok` carries the
/// rows plus the status line; `Err` carries the display-ready failure
/// line (callers clear the model). Blocked gates return before any
/// keyring/network touch.
pub fn live_home_tracks(gate_status: &str) -> Result<(Vec<Track>, String), String> {
    let shelves = live_home_shelves(gate_status)?;
    let tracks = tracks_from_shelves(&shelves);
    let msg = home_status_line(tracks.len(), "tracks");
    Ok((tracks, msg))
}

/// LIVE home albums (see [`live_home_tracks`]).
pub fn live_home_albums(gate_status: &str) -> Result<(Vec<Album>, String), String> {
    let shelves = live_home_shelves(gate_status)?;
    let albums = albums_from_shelves(&shelves);
    Ok((albums, String::new()))
}

/// LIVE home artists (see [`live_home_tracks`]).
pub fn live_home_artists(gate_status: &str) -> Result<(Vec<Artist>, String), String> {
    let shelves = live_home_shelves(gate_status)?;
    let artists = artists_from_shelves(&shelves);
    Ok((artists, String::new()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn take_page_moves_rows_and_finds_the_next_page() {
        let list = serde_json::json!({
            "contents": [{"a": 1}, {"b": 2}],
            "continuations": [{"nextContinuationData": {"continuation": "tok"}}],
        });
        let next = serde_json::json!({"continuationContents": {"sectionListContinuation": list}});
        let (rows, token) = take_page(next.clone(), NEXT_PAGE).expect("has a list");
        assert_eq!((rows.len(), token.as_deref()), (2, Some("tok")));
        assert!(take_page(next, FIRST_PAGE).is_none());
        let first = serde_json::json!({"contents": {"singleColumnBrowseResultsRenderer": {"tabs": [
            {"tabRenderer": {"content": {"sectionListRenderer": {"contents": [1]}}}}]}}});
        assert_eq!(take_page(first, FIRST_PAGE), Some((vec![1.into()], None)));
    }
    use crate::premium_gate::PremiumGate;
    use crate::models::{albums_from_search, artists_from_search, tracks_from_search};
    use crate::premium_gate::{Playability, PremiumSignals};
    use std::time::SystemTime;

    fn premium_gate() -> PremiumGate {
        let mut gate = PremiumGate::new_logged_out();
        gate.apply(
            &PremiumSignals {
                logged_in: true,
                home_ok: true,
                premium_badge: Some(true),
                explore_top_songs: None,
                ads_absent: None,
                topbar_premium: None,
                hires_audio: None,
                playability: Playability::Playable,
            },
            SystemTime::now(),
        );
        gate
    }

    /// Live-shaped `get_home` shelves (song + album + artist contents, with
    /// `artists[]`, `thumbnails[]`, numeric durations).
    fn live_shelves_fixture() -> ytmusicapi::JsonList {
        serde_json::json!([
            {"title": "Quick picks", "contents": [
                {"title": "Külüstür Hafıza", "videoId": "vid-live-1",
                 "artists": [{"name": "Deniz", "id": "UC1"}],
                 "album": {"name": "Nostalji", "id": "MPRE1"},
                 "duration": "3:24", "duration_seconds": 204,
                 "thumbnails": [
                     {"url": "https://i.ytimg.com/vi/vid-live-1/small.jpg", "width": 60, "height": 60},
                     {"url": "https://i.ytimg.com/vi/vid-live-1/big.jpg", "width": 540, "height": 540}]},
                {"title": "Unplayable row", "artists": [{"name": "Nobody"}]}
            ]},
            {"title": "New releases", "contents": [
                {"title": "Neon Tide", "browseId": "MPREalb1",
                 "artists": [{"name": "Glass Coast", "id": "UC9"}],
                 "year": "2024",
                 "thumbnails": [{"url": "https://i.ytimg.com/alb1.jpg", "width": 200, "height": 200}]},
                {"title": "Vela", "browseId": "UCartist1", "subscribers": "310K",
                 "thumbnails": [{"url": "https://i.ytimg.com/art1.jpg", "width": 100, "height": 100}]}
            ]}
        ])
        .as_array()
        .cloned()
        .unwrap_or_default()
    }

    #[test]
    fn home_mock_needs_premium() {
        assert!(home_mock(&PremiumGate::new_logged_out()).is_err());
        let tracks = home_mock(&premium_gate()).expect("premium passes");
        assert_eq!(tracks.len(), 6);
    }

    #[test]
    fn home_fixture_parses() {
        let tracks = crate::models::tracks_from_json(&crate::models::mock_browse_json());
        assert_eq!(tracks.len(), 6);
        assert!(tracks.iter().all(|t| t.is_renderable()));
    }

    #[test]
    fn live_shelves_fill_tracks_albums_artists() {
        let shelves = live_shelves_fixture();
        let tracks = tracks_from_shelves(&shelves);
        // Only the row WITH a videoId enters the track lane (the title-only
        // row, album card, and artist row are unplayable as tracks).
        assert_eq!(tracks.len(), 1, "only playable rows become tracks");
        let t = &tracks[0];
        assert_eq!(t.title, "Külüstür Hafıza");
        assert_eq!(t.artist, "Deniz");
        assert_eq!(t.album, "Nostalji");
        assert_eq!(t.video_id, "vid-live-1");
        assert_eq!(t.duration, "3:24");
        assert_eq!(t.thumbnail_url, "https://i.ytimg.com/vi/vid-live-1/big.jpg");

        let albums = albums_from_shelves(&shelves);
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].title, "Neon Tide");
        assert_eq!(albums[0].artist, "Glass Coast");
        assert_eq!(albums[0].browse_id, "MPREalb1");
        assert_eq!(albums[0].year, "2024");
        assert_eq!(albums[0].thumbnail_url, "https://i.ytimg.com/alb1.jpg");

        let artists = artists_from_shelves(&shelves);
        assert_eq!(artists.len(), 1);
        assert_eq!(artists[0].name, "Vela");
        assert_eq!(artists[0].channel_id, "UCartist1");
        assert_eq!(artists[0].subscribers, "310K");
    }

    #[test]
    fn numeric_duration_and_cover_fallbacks() {
        // Numeric-only duration formats; missing thumbnails → wash fallback ("").
        let v = serde_json::json!({
            "title": "T", "videoId": "x", "duration_seconds": 204u64,
        });
        let t = Track::from_json(&v);
        assert_eq!(t.duration, "3:24");
        assert_eq!(t.thumbnail_url, "", "absent art stays empty (wash fallback)");
        let bare = Track::from_json(&serde_json::json!({"title": "T", "videoId": "x"}));
        assert_eq!(bare.duration, "");
    }

    #[test]
    fn search_partition_maps_result_types() {
        let results = serde_json::json!([
            {"resultType": "song", "title": "S1", "videoId": "v1",
             "artists": [{"name": "A1"}], "duration": "2:00",
             "thumbnails": [{"url": "https://i.ytimg.com/v1.jpg", "width": 10, "height": 10}]},
            {"resultType": "video", "title": "V1", "videoId": "v2", "artists": [{"name": "A2"}]},
            {"resultType": "album", "title": "AL1", "browseId": "MPRE9", "year": "2023"},
            {"resultType": "artist", "artist": "AR1", "browseId": "UC7", "subscribers": "1M"},
            {"resultType": "playlist", "title": "PL1", "browseId": "VLPL1"}
        ])
        .as_array()
        .cloned()
        .unwrap_or_default();
        let tracks = tracks_from_search(&results);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].video_id, "v1");
        assert_eq!(tracks[0].thumbnail_url, "https://i.ytimg.com/v1.jpg");
        let albums = albums_from_search(&results);
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].browse_id, "MPRE9");
        let artists = artists_from_search(&results);
        assert_eq!(artists.len(), 1);
        assert_eq!(artists[0].name, "AR1");
        assert_eq!(artists[0].channel_id, "UC7");
    }

    #[test]
    fn cover_url_selects_largest_thumbnail() {
        let v = serde_json::json!({"thumbnails": [
            {"url": "https://img/small.jpg", "width": 60, "height": 60},
            {"url": "https://img/big.jpg", "width": 540, "height": 540},
            {"url": "https://img/mid.jpg", "width": 120, "height": 120}
        ]});
        assert_eq!(
            crate::models::thumbnail_url_from_json(&v),
            "https://img/big.jpg"
        );
        assert_eq!(
            crate::models::thumbnail_url_from_json(&serde_json::json!({})),
            ""
        );
        // Non-image values never surface as art.
        let evil = serde_json::json!({"thumbnails": [
            {"url": "SAPISIDHASH fake-secret", "width": 999, "height": 999}
        ]});
        assert_eq!(crate::models::thumbnail_url_from_json(&evil), "");
    }

    #[test]
    fn live_entry_points_need_premium_offline() {
        // `live_*` entry points enforce the forwarded gate before touching the
        // keyring or network (no stored session needed to prove the block).
        for blocked in ["loggedOut", "upgradeRequired", "", "bogus"] {
            assert!(live_home_tracks(blocked).is_err());
            assert!(live_home_albums(blocked).is_err());
            assert!(live_home_artists(blocked).is_err());
        }
    }
}