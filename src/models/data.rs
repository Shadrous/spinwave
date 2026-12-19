//! Browse rows (`Track`, `Album`, `Artist`) and the pure JSON parsing that
//! fills them. UI-toolkit free: the Qt shell derives `QModelItem` on these
//! (under `cfg(spinwave_qt)`, set by `build.rs`), and the rugkit shell in
//! `ui-rugkit/` includes this file directly.

// The Qt derive expands to unqualified `QModelItem` and `HashMap` names.
#[cfg(spinwave_qt)]
use std::collections::HashMap;

#[cfg(spinwave_qt)]
use qtbridge::QModelItem;
/// A track row: roles are `title`, `artist`, `album`, `video_id`, `duration`,
/// `thumbnail_url` (live art; empty → wash fallback), plus `artist_id` /
/// `album_id` (open the artist / album page; empty when unknown) and
/// `set_video_id` (the row's id inside an owned playlist; empty elsewhere).
#[cfg_attr(spinwave_qt, derive(QModelItem))]
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Track {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub video_id: String,
    pub duration: String,
    pub thumbnail_url: String,
    pub artist_id: String,
    pub album_id: String,
    pub set_video_id: String,
}

/// An album card: roles are `title`, `artist`, `browse_id`, `year`,
/// `thumbnail_url` (live art; empty → wash fallback).
#[cfg_attr(spinwave_qt, derive(QModelItem))]
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Album {
    pub title: String,
    pub artist: String,
    pub browse_id: String,
    pub year: String,
    pub thumbnail_url: String,
}

/// An artist row: roles are `name`, `channel_id`, `subscribers`,
/// `thumbnail_url` (live art; empty → wash fallback).
#[cfg_attr(spinwave_qt, derive(QModelItem))]
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Artist {
    pub name: String,
    pub channel_id: String,
    pub subscribers: String,
    pub thumbnail_url: String,
}

pub(crate) fn str_at(v: &ytmusicapi::Json, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or_default()
        .to_string()
}

/// First non-empty string across alias keys (live shapes vary by endpoint:
/// `browseId` vs `browse_id`, `title` vs `name`, ...). Pure, unit-tested.
pub(crate) fn str_at_any(v: &ytmusicapi::Json, keys: &[&str]) -> String {
    keys.iter()
        .filter_map(|k| v.get(*k).and_then(|x| x.as_str()))
        .find(|s| !s.trim().is_empty())
        .unwrap_or_default()
        .to_string()
}

/// First artist name: `artist` string, else `artists[0].name` (live song
/// shape), else `author` (live playlist-shaped search rows). Pure, tested.
pub(crate) fn artist_name_from_json(v: &ytmusicapi::Json) -> String {
    if let Some(s) = v.get("artist").and_then(|x| x.as_str()) {
        if !s.trim().is_empty() {
            return s.to_string();
        }
    }
    v.get("artists")
        .and_then(|x| x.as_array())
        .and_then(|xs| xs.first())
        .and_then(|a| a.get("name").and_then(|n| n.as_str()).map(str::to_string))
        .or_else(|| v.get("author").and_then(|x| x.as_str()).map(str::to_string))
        .unwrap_or_default()
}

/// First artist's channel id: flat `artist_id`, else `artists[0].id` (live
/// song shape). Empty when unknown (plain-text artist). Pure, tested.
pub(crate) fn artist_id_from_json(v: &ytmusicapi::Json) -> String {
    let flat = str_at(v, "artist_id");
    if !flat.is_empty() {
        return flat;
    }
    v.get("artists")
        .and_then(|x| x.as_array())
        .and_then(|xs| xs.first())
        .and_then(|a| a.get("id").and_then(|n| n.as_str()))
        .unwrap_or_default()
        .to_string()
}

/// Album browse id: flat `album_id`, else `album.id` (live song shape).
/// Empty when unknown. Pure, tested.
pub(crate) fn album_id_from_json(v: &ytmusicapi::Json) -> String {
    let flat = str_at(v, "album_id");
    if !flat.is_empty() {
        return flat;
    }
    v.get("album")
        .and_then(|x| x.get("id"))
        .and_then(|n| n.as_str())
        .unwrap_or_default()
        .to_string()
}

/// Album name: `album` string, else `album.name` (live song shape). Pure.
pub(crate) fn album_name_from_json(v: &ytmusicapi::Json) -> String {
    v.get("album")
        .and_then(|x| x.as_str().map(str::to_string))
        .or_else(|| {
            v.get("album")
                .and_then(|x| x.get("name"))
                .and_then(|n| n.as_str())
                .map(str::to_string)
        })
        .unwrap_or_default()
}

/// Format seconds as `m:ss` (total minutes, no hour rollover — mirrors the
/// QML `fmt` lane and `crate::format_time`). Pure, unit-tested.
pub fn format_duration_secs(secs: u32) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// Duration label for a track row: `duration` / `length` string first, else
/// the numeric `duration_seconds` / `durationSeconds` (live song shape),
/// else empty (unknown length never blocks). Pure, unit-tested.
pub fn duration_label_from_json(v: &ytmusicapi::Json) -> String {
    if let Some(s) = v
        .get("duration")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("length").and_then(|x| x.as_str()))
    {
        if !s.trim().is_empty() {
            return s.to_string();
        }
    }
    v.get("duration_seconds")
        .or_else(|| v.get("durationSeconds"))
        .and_then(serde_json::Value::as_u64)
        .map(|s| format_duration_secs(s.min(u64::from(u32::MAX)) as u32))
        .unwrap_or_default()
}

/// Pick the live thumbnail URL: largest-area entry of `thumbnails[]`
/// (`{url, width, height}`). Empty when absent — callers show the 2-color
/// wash fallback instead (never a placeholder URL). Values are public CDN
/// image URLs (never secrets, never media bytes). Pure, unit-tested.
/// Upgrade a thumbnail URL to a size suitable for the 420px cover panel.
/// YouTube Music's `lh3` URLs carry `=w60-h60-l90-rj`; YouTube's static
/// images use `hqdefault`/`maxresdefault` filenames. Unknown hosts pass
/// through untouched. Pure and unit-tested.
pub fn hires_thumbnail_url(url: &str) -> String {
    // `hqdefault` is 480×360 and always available; maxres can 404 on some
    // uploads, so prefer the guaranteed size.
    resize_thumbnail_url(
        url,
        544,
        &["/mqdefault.jpg", "/default.jpg"],
        "/hqdefault.jpg",
    )
}

/// Shrink a thumbnail URL for a ~40px row icon, so a list costs a few KB
/// per row instead of a full cover each. `mqdefault` (320×180) is the
/// smallest YouTube still without letterbox bars. Pure and unit-tested.
pub fn small_thumbnail_url(url: &str) -> String {
    resize_thumbnail_url(
        url,
        96,
        &[
            "/maxresdefault.jpg",
            "/sddefault.jpg",
            "/hqdefault.jpg",
            "/default.jpg",
        ],
        "/mqdefault.jpg",
    )
}

/// Rewrite a Google content URL's `w`/`h`/`s` size tokens to `px`, or swap
/// the first of `yt_from` for `yt_to` in a YouTube static image URL.
pub(crate) fn resize_thumbnail_url(url: &str, px: u32, yt_from: &[&str], yt_to: &str) -> String {
    let url = url.trim();
    if url.is_empty() {
        return String::new();
    }
    // Google content URLs: rewrite the `w`/`h`/`s` size tokens (keep any
    // crop/quality flags such as `l90-rj`).
    if let Some(eq) = url.rfind('=') {
        let params = &url[eq + 1..];
        let rewrite = params.contains("-w")
            || params.contains("-h")
            || params.starts_with('w')
            || params.starts_with('h')
            || (params.starts_with('s')
                && params
                    .get(1..)
                    .is_some_and(|rest| rest.chars().next().is_some_and(|c| c.is_ascii_digit())));
        if rewrite {
            let upgraded: Vec<String> = params
                .split('-')
                .map(|part| {
                    let numeric = |p: &str| {
                        p.get(1..).is_some_and(|rest| {
                            !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit())
                        })
                    };
                    if part.starts_with('w') && numeric(part) {
                        format!("w{px}")
                    } else if part.starts_with('h') && numeric(part) {
                        format!("h{px}")
                    } else if part.starts_with('s') && numeric(part) {
                        format!("s{px}")
                    } else {
                        part.to_string()
                    }
                })
                .collect();
            return format!("{}{}", &url[..eq + 1], upgraded.join("-"));
        }
    }
    if url.contains("ytimg.com") || url.contains("img.youtube.com") {
        for size in yt_from {
            if url.contains(size) {
                return url.replace(size, yt_to);
            }
        }
    }
    url.to_string()
}

pub fn thumbnail_url_from_json(v: &ytmusicapi::Json) -> String {
    // Flat rows (TrackModel rows_json / QueueItem to_json) carry one URL.
    if let Some(url) = v
        .get("thumbnail_url")
        .or_else(|| v.get("thumbnail"))
        .and_then(|u| u.as_str())
    {
        let lower = url.trim().to_ascii_lowercase();
        if lower.starts_with("https://") || lower.starts_with("http://") {
            return hires_thumbnail_url(url.trim());
        }
    }
    let items = match v.get("thumbnails").and_then(|x| x.as_array()) {
        Some(items) => items,
        None => return String::new(),
    };
    let mut best: Option<(&str, u64)> = None;
    for item in items {
        let url = match item.get("url").and_then(|u| u.as_str()) {
            Some(u) if !u.trim().is_empty() => u,
            _ => continue,
        };
        // Skip secret-looking values defensively (thumbnails must be https
        // image URLs; anything else is dropped, never surfaced).
        let lower = url.to_ascii_lowercase();
        if !(lower.starts_with("https://") || lower.starts_with("http://")) {
            continue;
        }
        let w = item
            .get("width")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let h = item
            .get("height")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let area = w.saturating_mul(h);
        let replace = match best {
            None => true,
            Some((_, a)) => area >= a,
        };
        if replace {
            best = Some((url, area));
        }
    }
    best.map(|(u, _)| hires_thumbnail_url(u))
        .unwrap_or_default()
}

impl Track {
    /// Build from a `ytmusic-rs`-shaped JSON dict (defensive: missing keys
    /// become empty strings). Covers BOTH the offline mock shape AND the
    /// live shapes (`parse_song_mtrir` / `parse_song_flat` / search results:
    /// `artists[]`, `thumbnails[]`, numeric `duration_seconds`,
    /// `album{name}`).
    pub fn from_json(v: &ytmusicapi::Json) -> Self {
        Self {
            title: str_at_any(v, &["title", "name"]),
            artist: artist_name_from_json(v),
            album: album_name_from_json(v),
            video_id: str_at_any(v, &["videoId", "video_id"]),
            duration: duration_label_from_json(v),
            thumbnail_url: thumbnail_url_from_json(v),
            artist_id: artist_id_from_json(v),
            album_id: album_id_from_json(v),
            set_video_id: str_at_any(v, &["setVideoId", "set_video_id"]),
        }
    }

    /// Flat metadata-only row (the shape `from_json` reads back): what QML
    /// models, the queue and the disk cache pass around.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "video_id": self.video_id,
            "title": self.title,
            "artist": self.artist,
            "album": self.album,
            "duration": self.duration,
            "thumbnail_url": self.thumbnail_url,
            "artist_id": self.artist_id,
            "album_id": self.album_id,
            "set_video_id": self.set_video_id,
        })
    }

    /// True when the row carries anything renderable.
    pub fn is_renderable(&self) -> bool {
        !self.title.is_empty() || !self.video_id.is_empty()
    }
}

impl Album {
    /// Build from a `ytmusic-rs`-shaped JSON dict (defensive). Covers the
    /// offline mock shape AND the live shapes (`parse_album_mtrir`:
    /// `artists[]`, `browseId`, `year`, `thumbnails[]`; search `album`
    /// results: `browseId`, `year`, `thumbnails[]`).
    pub fn from_json(v: &ytmusicapi::Json) -> Self {
        Self {
            title: str_at_any(v, &["title", "name"]),
            artist: {
                let a = artist_name_from_json(v);
                if a.is_empty() {
                    str_at(v, "artist")
                } else {
                    a
                }
            },
            browse_id: str_at_any(v, &["browseId", "browse_id", "browseID"]),
            year: str_at(v, "year"),
            thumbnail_url: thumbnail_url_from_json(v),
        }
    }
}

impl Artist {
    /// Build from a `ytmusic-rs`-shaped JSON dict (defensive). Covers the
    /// offline mock shape AND the live shapes (`parse_related_artist`:
    /// `title` name, `browseId`, `subscribers`, `thumbnails[]`; search
    /// `artist` results: `artist` name, `browseId`, `thumbnails[]`).
    pub fn from_json(v: &ytmusicapi::Json) -> Self {
        Self {
            name: str_at_any(v, &["name", "artist", "title"]),
            channel_id: str_at_any(v, &["channelId", "browseId", "browse_id", "channel_id"]),
            subscribers: str_at(v, "subscribers"),
            thumbnail_url: thumbnail_url_from_json(v),
        }
    }
}

/// Mock `browse`-shaped JSON fixture (`ytmusicapi::Json`, offline).
pub fn mock_browse_json() -> ytmusicapi::Json {
    serde_json::json!({
        "tracks": [
            {"title": "Midnight Static", "artist": "Glass Coast", "album": "Neon Tide", "videoId": "mock-vid-001", "duration": "3:24"},
            {"title": "Paper Lanterns", "artist": "Aiko Tanabe", "album": "Drift", "videoId": "mock-vid-002", "duration": "4:01"},
            {"title": "Copper Sky", "artist": "The Meridians", "album": "Westbound", "videoId": "mock-vid-003", "duration": "2:58"},
            {"title": "Low Orbit", "artist": "Vela", "album": "Perigee", "videoId": "mock-vid-004", "duration": "3:47"},
            {"title": "Honey & Smoke", "artist": "June Calloway", "album": "Ember Days", "videoId": "mock-vid-005", "duration": "3:12"},
            {"title": "Ultraviolet", "artist": "Glass Coast", "album": "Neon Tide", "videoId": "mock-vid-006", "duration": "5:03"}
        ],
        "albums": [
            {"title": "Neon Tide", "artist": "Glass Coast", "browseId": "mock-alb-001", "year": "2024"},
            {"title": "Drift", "artist": "Aiko Tanabe", "browseId": "mock-alb-002", "year": "2023"},
            {"title": "Westbound", "artist": "The Meridians", "browseId": "mock-alb-003", "year": "2025"},
            {"title": "Perigee", "artist": "Vela", "browseId": "mock-alb-004", "year": "2022"}
        ],
        "artists": [
            {"name": "Glass Coast", "channelId": "mock-art-001", "subscribers": "1.2M"},
            {"name": "Aiko Tanabe", "channelId": "mock-art-002", "subscribers": "840K"},
            {"name": "The Meridians", "channelId": "mock-art-003", "subscribers": "2.1M"},
            {"name": "Vela", "channelId": "mock-art-004", "subscribers": "310K"}
        ]
    })
}

/// Parse tracks out of [`mock_browse_json`]-shaped JSON (shared with live).
pub fn tracks_from_json(json: &ytmusicapi::Json) -> Vec<Track> {
    json.get("tracks")
        .and_then(|x| x.as_array())
        .map(|xs| {
            xs.iter()
                .map(Track::from_json)
                .filter(|t| t.is_renderable())
                .collect()
        })
        .unwrap_or_default()
}

/// Parse albums out of [`mock_browse_json`]-shaped JSON (shared with live).
pub fn albums_from_json(json: &ytmusicapi::Json) -> Vec<Album> {
    json.get("albums")
        .and_then(|x| x.as_array())
        .map(|xs| xs.iter().map(Album::from_json).collect())
        .unwrap_or_default()
}

/// Parse artists out of [`mock_browse_json`]-shaped JSON (shared with live).
pub fn artists_from_json(json: &ytmusicapi::Json) -> Vec<Artist> {
    json.get("artists")
        .and_then(|x| x.as_array())
        .map(|xs| xs.iter().map(Artist::from_json).collect())
        .unwrap_or_default()
}

/// Flatten live `get_home` shelves (`[{title, contents:[...]}]` from
/// `parse_mixed_content`) into track rows. Shelf wrappers carry no `videoId`
/// themselves — only `contents` items do. Rows without a `videoId` are
/// unplayable and never enter the track lane (they surface as album/artist
/// cards instead). Pure, unit-tested with fixtures.
pub fn tracks_from_shelves(shelves: &ytmusicapi::JsonList) -> Vec<Track> {
    shelves
        .iter()
        .flat_map(|shelf| {
            shelf
                .get("contents")
                .and_then(|c| c.as_array())
                .cloned()
                .unwrap_or_default()
        })
        .map(|item| Track::from_json(&item))
        .filter(|t| !t.video_id.is_empty())
        .collect()
}

/// True when a shelf/search item is an album card: carries a `browseId` but
/// no playable `videoId` and no artist `subscribers` marker.
pub(crate) fn is_album_item(v: &ytmusicapi::Json) -> bool {
    let has_browse = v
        .get("browseId")
        .and_then(|x| x.as_str())
        .is_some_and(|s| !s.trim().is_empty());
    let has_video = v
        .get("videoId")
        .and_then(|x| x.as_str())
        .is_some_and(|s| !s.trim().is_empty());
    has_browse && !has_video && v.get("subscribers").is_none()
}

/// True when a shelf/search item is an artist row: carries a `browseId` but
/// no playable `videoId`, plus the artist `subscribers` marker (home
/// shelves) or an explicit `resultType == "artist"` (search).
pub(crate) fn is_artist_item(v: &ytmusicapi::Json) -> bool {
    let has_browse = v
        .get("browseId")
        .and_then(|x| x.as_str())
        .is_some_and(|s| !s.trim().is_empty());
    let has_video = v
        .get("videoId")
        .and_then(|x| x.as_str())
        .is_some_and(|s| !s.trim().is_empty());
    if has_video || !has_browse {
        return false;
    }
    if v.get("subscribers").is_some() {
        return true;
    }
    v.get("resultType").and_then(|x| x.as_str()) == Some("artist")
}

/// Flatten live `get_home` shelves into album cards (see [`is_album_item`]).
/// Pure, unit-tested with fixtures.
pub fn albums_from_shelves(shelves: &ytmusicapi::JsonList) -> Vec<Album> {
    shelves
        .iter()
        .flat_map(|shelf| {
            shelf
                .get("contents")
                .and_then(|c| c.as_array())
                .cloned()
                .unwrap_or_default()
        })
        .filter(is_album_item)
        .map(|item| Album::from_json(&item))
        .filter(|a| !a.title.is_empty() || !a.browse_id.is_empty())
        .collect()
}

/// Flatten live `get_home` shelves into artist rows (see [`is_artist_item`]).
/// Pure, unit-tested with fixtures.
pub fn artists_from_shelves(shelves: &ytmusicapi::JsonList) -> Vec<Artist> {
    shelves
        .iter()
        .flat_map(|shelf| {
            shelf
                .get("contents")
                .and_then(|c| c.as_array())
                .cloned()
                .unwrap_or_default()
        })
        .filter(is_artist_item)
        .map(|item| Artist::from_json(&item))
        .filter(|a| !a.name.is_empty() || !a.channel_id.is_empty())
        .collect()
}

/// Partition live `search` results (`resultType`-tagged dicts) into track
/// rows: `song` / `video` results (or untagged rows carrying a `videoId`).
/// Results without a `videoId` are unplayable and never enter the track
/// lane. Pure, unit-tested with fixtures.
pub fn tracks_from_search(results: &ytmusicapi::JsonList) -> Vec<Track> {
    results
        .iter()
        .filter(|v| match v.get("resultType").and_then(|x| x.as_str()) {
            Some("song") | Some("video") => true,
            Some(_) => false,
            None => v
                .get("videoId")
                .and_then(|x| x.as_str())
                .is_some_and(|s| !s.trim().is_empty()),
        })
        .map(Track::from_json)
        .filter(|t| !t.video_id.is_empty())
        .collect()
}

/// Partition live `search` results into album cards (`resultType == "album"`
/// or untagged `browseId` rows that are not artists). Pure, tested.
pub fn albums_from_search(results: &ytmusicapi::JsonList) -> Vec<Album> {
    results
        .iter()
        .filter(|v| {
            if v.get("resultType").and_then(|x| x.as_str()) == Some("album") {
                return true;
            }
            v.get("resultType").is_none() && is_album_item(v)
        })
        .map(Album::from_json)
        .filter(|a| !a.title.is_empty() || !a.browse_id.is_empty())
        .collect()
}

/// Partition live `search` results into artist rows (`resultType == "artist"`
/// or untagged artist-shaped rows). Pure, tested.
pub fn artists_from_search(results: &ytmusicapi::JsonList) -> Vec<Artist> {
    results
        .iter()
        .filter(|v| {
            if v.get("resultType").and_then(|x| x.as_str()) == Some("artist") {
                return true;
            }
            v.get("resultType").is_none() && is_artist_item(v)
        })
        .map(Artist::from_json)
        .filter(|a| !a.name.is_empty() || !a.channel_id.is_empty())
        .collect()
}

/// Mock track rows (offline).
pub fn mock_tracks() -> Vec<Track> {
    tracks_from_json(&mock_browse_json())
}

/// Mock album cards (offline).
pub fn mock_albums() -> Vec<Album> {
    albums_from_json(&mock_browse_json())
}

/// Mock artist rows (offline).
pub fn mock_artists() -> Vec<Artist> {
    artists_from_json(&mock_browse_json())
}
