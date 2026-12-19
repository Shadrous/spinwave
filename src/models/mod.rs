//! Browse/search models: live-filled `QListModel` rows.
//!
//! Handover notes:
//! - `Track` / `Album` / `Artist` are [`QModelItem`] roles; `TrackModel` /
//!   `AlbumModel` / `ArtistModel` are `Base = QListModel` QObjects registered
//!   explicitly in `main()` (singletons stay `LinkMe`).
//! - QML instantiates the models directly (`TrackModel {}`) and reads roles;
//!   models default to EMPTY (explicit empty state — never demo rows), and
//!   the live slots (`load_home` / `search`) REPLACE rows from the restored
//!   keyring session after the gate passes Premium (see `crate::ytmusic`).
//!   Live failures CLEAR + report (explicit error state, never silent mocks).
//!   Mock fixtures (`mock_*`) stay offline-test-only — no hard-coded demo
//!   tracks in any live path.
//! - `*_unnotified` storage ops are unit-testable offline. The notified
//!   `QListModelBase` wrappers (`push`/`pop`/`reset`) and `#[qslot]`s require
//!   an attached QML proxy and are covered by the offscreen smoke run, not by
//!   `cargo test`.
//! - Mock + live fixtures are shaped like `ytmusic-rs` JSON
//!   (`ytmusicapi::Json`) and parsed by the same `from_json` constructors the
//!   live layer uses — no live network in tests.



use std::collections::HashMap;

use qtbridge::{QListModel, QListModelBase, QModelItem, qobject};

mod data;
pub use data::*;

/// List model of [`Track`] rows. Defaults to EMPTY (explicit empty state;
/// offline mocks via [`mock_tracks`] are test-only — see [`TrackModel::load_home`]).
#[derive(Default)]
pub struct TrackModel {
    items: Vec<Track>,
    // Rows `reset_unnotified` installs: a replace is ONE model reset instead
    // of a remove + insert notification per row.
    staged: Vec<Track>,
}

#[cfg(test)]
impl TrackModel {
    /// Build from explicit rows (data layer / tests).
    pub fn from_vec(items: Vec<Track>) -> Self {
        Self { items, staged: Vec::new() }
    }

    /// Current rows (read-only).
    pub fn items(&self) -> &[Track] {
        &self.items
    }

    /// Replace storage without Qt notification (tests / unnotified paths).
    pub fn replace_unnotified(&mut self, items: Vec<Track>) {
        self.items = items;
    }
}

#[qobject(Base = QListModel, ConvertToCamelCase)]
impl TrackModel {
    /// Reload mock rows (notified; requires attached QML proxy).
    #[qslot]
    fn load_mocks(&mut self) {
        while self.len() > 0 {
            self.pop();
        }
        for t in mock_tracks() {
            self.push(t);
        }
    }

    /// Clear all rows (notified; requires attached QML proxy).
    #[qslot]
    fn clear(&mut self) {
        self.clear_notified();
    }

    /// Replace rows with the cached rows of `playlist_id` (playlist detail).
    /// Notified.
    #[qslot]
    fn load_playlist(&mut self, playlist_id: String) {
        let tracks = crate::ytmusic::library::playlist_tracks(&playlist_id, 0);
        self.replace_notified(tracks);
    }

    /// Append the cached rows of `playlist_id` past the ones shown (a fetched
    /// next page) as ONE insert, so the view keeps its scroll. Notified.
    #[qslot]
    fn append_playlist(&mut self, playlist_id: String) {
        let tracks = crate::ytmusic::library::playlist_tracks(&playlist_id, self.items.len());
        self.append_rows(tracks);
    }

    /// Hand every row to the queue (`Backend.playStaged` takes them): no
    /// JSON string for a whole list.
    #[qslot]
    fn stage_queue(&self) {
        crate::playback::queue::stage_rows(
            self.items.iter().map(crate::playback::queue::QueueItem::from).collect(),
        );
    }

    /// Cover URL of row `index` ("" past the end).
    #[qslot]
    fn thumbnail_at(&self, index: i32) -> String {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.items.get(i))
            .map(|t| t.thumbnail_url.clone())
            .unwrap_or_default()
    }

    /// Replace rows from a metadata-only JSON array (queue popup + playlist
    /// detail). Notified; requires attached QML proxy.
    #[qslot]
    fn load_json(&mut self, rows: String) {
        let values: Vec<serde_json::Value> = serde_json::from_str(&rows).unwrap_or_default();
        let tracks: Vec<Track> = values
            .iter()
            .map(Track::from_json)
            .filter(Track::is_renderable)
            .collect();
        self.replace_notified(tracks);
    }

    /// LIVE home fill: restores the keyring session and enforces the
    /// forwarded gate (`Backend.gateStatus` — Premium only, blocked returns
    /// before any keyring/network touch), then replaces rows with the live
    /// `get_home` shelves. Returns a Rust-decided status line for the QML
    /// status label. Failures clear (explicit error state, never silent
    /// mocks). QML calls this on launch + whenever `gateStatus` changes.
    #[qslot]
    fn load_home(&mut self, gate_status: String) -> String {
        match crate::ytmusic::home::live_home_tracks(&gate_status) {
            Ok((tracks, msg)) => {
                self.replace_notified(tracks);
                msg
            }
            Err(msg) => {
                self.clear_notified();
                msg
            }
        }
    }

    /// LIVE search fill: same session/gate lane as [`load_home`](Self::load_home),
    /// then replaces rows with live `search` results. Empty query reloads
    /// home (reset). Returns a Rust-decided status line. Failures clear.
    #[qslot]
    fn search(&mut self, query: String, gate_status: String) -> String {
        match crate::ytmusic::search::live_search_tracks(&query, &gate_status) {
            Ok((tracks, msg)) => {
                self.replace_notified(tracks);
                msg
            }
            Err(msg) => {
                self.clear_notified();
                msg
            }
        }
    }
}

impl TrackModel {
    /// Insert `tracks` after the current rows as one notified range.
    fn append_rows(&mut self, tracks: Vec<Track>) {
        if tracks.is_empty() {
            return;
        }
        use qtbridge::QObjectHolder;
        let Some(proxy) = self.try_get_rust_proxy_ptr() else {
            return;
        };
        let first = self.items.len() as i32;
        let last = first + tracks.len() as i32 - 1;
        let parent = qtbridge::qtbridge_type_lib::QModelIndex::default();
        // Same begin/end pairing qtbridge's own `push` uses, for a range.
        unsafe { &mut *proxy }.base_begin_insert_rows(&mut *self, &parent, first, last);
        self.items.extend(tracks);
        unsafe { &mut *proxy }.base_end_insert_rows(&mut *self);
    }

    /// Notified replace as one model reset (requires attached QML proxy).
    fn replace_notified(&mut self, items: Vec<Track>) {
        self.staged = items;
        self.reset();
    }

    /// Notified clear for the live-failure path (see [`load_home`](Self::load_home)).
    fn clear_notified(&mut self) {
        self.replace_notified(Vec::new());
    }
}

impl QListModel for TrackModel {
    type Item = Track;

    fn len(&self) -> usize {
        self.items.len()
    }

    fn get(&self, index: usize) -> Option<&Self::Item> {
        self.items.get(index)
    }

    fn set_unnotified(&mut self, index: usize, value: Self::Item) -> bool {
        if index < self.items.len() {
            self.items[index] = value;
            true
        } else {
            false
        }
    }

    fn push_unnotified(&mut self, value: Self::Item) {
        self.items.push(value);
    }

    fn insert_unnotified(&mut self, index: usize, value: Self::Item) {
        self.items.insert(index, value);
    }

    fn remove_unnotified(&mut self, index: usize) -> Self::Item {
        self.items.remove(index)
    }

    fn reset_unnotified(&mut self) {
        self.items = std::mem::take(&mut self.staged);
    }
}

/// List model of [`Album`] cards. Defaults to EMPTY (see [`TrackModel`]).
#[derive(Default)]
pub struct AlbumModel {
    items: Vec<Album>,
}

#[cfg(test)]
impl AlbumModel {
    /// Build from explicit rows (data layer / tests).
    pub fn from_vec(items: Vec<Album>) -> Self {
        Self { items }
    }

    /// Current rows (read-only).
    pub fn items(&self) -> &[Album] {
        &self.items
    }
}

#[qobject(Base = QListModel, ConvertToCamelCase)]
impl AlbumModel {
    /// Replace rows from a JSON array of cards (artist/album page shelves).
    #[qslot]
    fn load_json(&mut self, rows: String) {
        let values: Vec<serde_json::Value> = serde_json::from_str(&rows).unwrap_or_default();
        while self.len() > 0 {
            self.pop();
        }
        for item in values.iter().map(Album::from_json).filter(|x| !x.browse_id.is_empty()) {
            self.push(item);
        }
    }

    /// Reload mock rows (notified; requires attached QML proxy).
    #[qslot]
    fn load_mocks(&mut self) {
        while self.len() > 0 {
            self.pop();
        }
        for a in mock_albums() {
            self.push(a);
        }
    }

    /// Clear all rows (notified; requires attached QML proxy).
    #[qslot]
    fn clear(&mut self) {
        while self.len() > 0 {
            self.pop();
        }
    }

    /// LIVE home fill (see [`TrackModel::load_home`]): album cards from the
    /// live `get_home` shelves. Returns a Rust-decided status line (`""` on
    /// success — the tracks lane owns the banner); failures clear.
    #[qslot]
    fn load_home(&mut self, gate_status: String) -> String {
        match crate::ytmusic::home::live_home_albums(&gate_status) {
            Ok((albums, msg)) => {
                while self.len() > 0 {
                    self.pop();
                }
                for a in albums {
                    self.push(a);
                }
                msg
            }
            Err(msg) => {
                while self.len() > 0 {
                    self.pop();
                }
                msg
            }
        }
    }

    /// LIVE search fill (see [`TrackModel::search`]): album cards from live
    /// `search` results. Empty query reloads home. Failures clear.
    #[qslot]
    fn search(&mut self, query: String, gate_status: String) -> String {
        match crate::ytmusic::search::live_search_albums(&query, &gate_status) {
            Ok((albums, msg)) => {
                while self.len() > 0 {
                    self.pop();
                }
                for a in albums {
                    self.push(a);
                }
                msg
            }
            Err(msg) => {
                while self.len() > 0 {
                    self.pop();
                }
                msg
            }
        }
    }
}

impl QListModel for AlbumModel {
    type Item = Album;

    fn len(&self) -> usize {
        self.items.len()
    }

    fn get(&self, index: usize) -> Option<&Self::Item> {
        self.items.get(index)
    }

    fn set_unnotified(&mut self, index: usize, value: Self::Item) -> bool {
        if index < self.items.len() {
            self.items[index] = value;
            true
        } else {
            false
        }
    }

    fn push_unnotified(&mut self, value: Self::Item) {
        self.items.push(value);
    }

    fn insert_unnotified(&mut self, index: usize, value: Self::Item) {
        self.items.insert(index, value);
    }

    fn remove_unnotified(&mut self, index: usize) -> Self::Item {
        self.items.remove(index)
    }

    fn reset_unnotified(&mut self) {
        self.items.clear();
    }
}

/// List model of [`Artist`] rows. Defaults to EMPTY (see [`TrackModel`]).
#[derive(Default)]
pub struct ArtistModel {
    items: Vec<Artist>,
}

#[cfg(test)]
impl ArtistModel {
    /// Build from explicit rows (data layer / tests).
    pub fn from_vec(items: Vec<Artist>) -> Self {
        Self { items }
    }

    /// Current rows (read-only).
    pub fn items(&self) -> &[Artist] {
        &self.items
    }
}

#[qobject(Base = QListModel, ConvertToCamelCase)]
impl ArtistModel {
    /// Replace rows from a JSON array of cards (artist/album page shelves).
    #[qslot]
    fn load_json(&mut self, rows: String) {
        let values: Vec<serde_json::Value> = serde_json::from_str(&rows).unwrap_or_default();
        while self.len() > 0 {
            self.pop();
        }
        for item in values.iter().map(Artist::from_json).filter(|x| !x.channel_id.is_empty()) {
            self.push(item);
        }
    }

    /// Reload mock rows (notified; requires attached QML proxy).
    #[qslot]
    fn load_mocks(&mut self) {
        while self.len() > 0 {
            self.pop();
        }
        for a in mock_artists() {
            self.push(a);
        }
    }

    /// Clear all rows (notified; requires attached QML proxy).
    #[qslot]
    fn clear(&mut self) {
        while self.len() > 0 {
            self.pop();
        }
    }

    /// LIVE home fill (see [`TrackModel::load_home`]): artist rows from the
    /// live `get_home` shelves. Returns a Rust-decided status line (`""` on
    /// success); failures clear.
    #[qslot]
    fn load_home(&mut self, gate_status: String) -> String {
        match crate::ytmusic::home::live_home_artists(&gate_status) {
            Ok((artists, msg)) => {
                while self.len() > 0 {
                    self.pop();
                }
                for a in artists {
                    self.push(a);
                }
                msg
            }
            Err(msg) => {
                while self.len() > 0 {
                    self.pop();
                }
                msg
            }
        }
    }

    /// LIVE search fill (see [`TrackModel::search`]): artist rows from live
    /// `search` results. Empty query reloads home. Failures clear.
    #[qslot]
    fn search(&mut self, query: String, gate_status: String) -> String {
        match crate::ytmusic::search::live_search_artists(&query, &gate_status) {
            Ok((artists, msg)) => {
                while self.len() > 0 {
                    self.pop();
                }
                for a in artists {
                    self.push(a);
                }
                msg
            }
            Err(msg) => {
                while self.len() > 0 {
                    self.pop();
                }
                msg
            }
        }
    }
}

impl QListModel for ArtistModel {
    type Item = Artist;

    fn len(&self) -> usize {
        self.items.len()
    }

    fn get(&self, index: usize) -> Option<&Self::Item> {
        self.items.get(index)
    }

    fn set_unnotified(&mut self, index: usize, value: Self::Item) -> bool {
        if index < self.items.len() {
            self.items[index] = value;
            true
        } else {
            false
        }
    }

    fn push_unnotified(&mut self, value: Self::Item) {
        self.items.push(value);
    }

    fn insert_unnotified(&mut self, index: usize, value: Self::Item) {
        self.items.insert(index, value);
    }

    fn remove_unnotified(&mut self, index: usize) -> Self::Item {
        self.items.remove(index)
    }

    fn reset_unnotified(&mut self) {
        self.items.clear();
    }
}

/// One library playlist card: roles are `title`, `playlist_id`, `count`,
/// `thumbnail_url` (live art; empty → initial fallback).
#[derive(QModelItem, Clone, Default, Debug, PartialEq)]
pub struct Playlist {
    pub title: String,
    pub playlist_id: String,
    pub count: String,
    pub thumbnail_url: String,
}

impl Playlist {
    /// Build from the flat JSON the library loader emits.
    pub fn from_json(v: &ytmusicapi::Json) -> Self {
        Self {
            title: str_at_any(v, &["title", "name"]),
            playlist_id: str_at_any(v, &["playlist_id", "playlistId"]),
            count: str_at_any(v, &["count"]),
            thumbnail_url: thumbnail_url_from_json(v),
        }
    }
}

/// List model of [`Playlist`] cards. Defaults to EMPTY.
#[derive(Default)]
pub struct PlaylistModel {
    items: Vec<Playlist>,
}

#[qobject(Base = QListModel, ConvertToCamelCase)]
impl PlaylistModel {
    /// Replace rows from a metadata-only JSON array (notified).
    #[qslot]
    fn load_json(&mut self, rows: String) {
        let values: Vec<serde_json::Value> = serde_json::from_str(&rows).unwrap_or_default();
        let playlists: Vec<Playlist> = values
            .iter()
            .map(Playlist::from_json)
            .filter(|p| !p.playlist_id.is_empty())
            .collect();
        while self.len() > 0 {
            self.pop();
        }
        for p in playlists {
            self.push(p);
        }
    }

    #[qslot]
    fn clear(&mut self) {
        while self.len() > 0 {
            self.pop();
        }
    }
}

impl QListModel for PlaylistModel {
    type Item = Playlist;

    fn len(&self) -> usize {
        self.items.len()
    }

    fn get(&self, index: usize) -> Option<&Self::Item> {
        self.items.get(index)
    }

    fn set_unnotified(&mut self, index: usize, value: Self::Item) -> bool {
        if index < self.items.len() {
            self.items[index] = value;
            true
        } else {
            false
        }
    }

    fn push_unnotified(&mut self, value: Self::Item) {
        self.items.push(value);
    }

    fn insert_unnotified(&mut self, index: usize, value: Self::Item) {
        self.items.insert(index, value);
    }

    fn remove_unnotified(&mut self, index: usize) -> Self::Item {
        self.items.remove(index)
    }

    fn reset_unnotified(&mut self) {
        self.items.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mocks_parse_over_ytmusic_json_types() {
        let json: ytmusicapi::Json = mock_browse_json();
        let tracks = tracks_from_json(&json);
        let albums = albums_from_json(&json);
        let artists = artists_from_json(&json);
        assert_eq!(tracks.len(), 6);
        assert_eq!(albums.len(), 4);
        assert_eq!(artists.len(), 4);
        assert_eq!(tracks[0].title, "Midnight Static");
        assert_eq!(tracks[0].artist, "Glass Coast");
        assert_eq!(tracks[0].video_id, "mock-vid-001");
        assert_eq!(albums[0].browse_id, "mock-alb-001");
        assert_eq!(artists[0].channel_id, "mock-art-001");
    }

    #[test]
    fn from_json_is_defensive() {
        let empty = serde_json::json!({});
        let t = Track::from_json(&empty);
        assert!(!t.is_renderable());
        assert!(tracks_from_json(&empty).is_empty());
        assert!(albums_from_json(&empty).is_empty());
        assert!(artists_from_json(&empty).is_empty());

        // Alternate artist/album shapes.
        let alt = serde_json::json!({
            "title": "Alt",
            "artists": [{"name": "Alt Artist"}],
            "album": {"name": "Alt Album"},
            "videoId": "x",
            "length": "1:00"
        });
        let t = Track::from_json(&alt);
        assert_eq!(t.artist, "Alt Artist");
        assert_eq!(t.album, "Alt Album");
        assert_eq!(t.duration, "1:00");
        assert!(t.is_renderable());
    }

    #[test]
    fn models_default_to_explicit_empty() {
        // No demo rows in any live path: QML views render an explicit empty
        // state until the live fill arrives. Mock fixtures stay test-only.
        assert_eq!(TrackModel::default().len(), 0);
        assert_eq!(AlbumModel::default().len(), 0);
        assert_eq!(ArtistModel::default().len(), 0);
        assert_eq!(mock_tracks().len(), 6, "mocks stay available for tests");
        assert_eq!(mock_albums().len(), 4);
        assert_eq!(mock_artists().len(), 4);
    }

    #[test]
    fn unnotified_storage_ops_work_offline() {
        let mut m = TrackModel::from_vec(Vec::new());
        assert_eq!(m.len(), 0);
        assert!(m.get(0).is_none());

        m.push_unnotified(Track {
            title: "A".to_string(),
            ..Track::default()
        });
        assert_eq!(m.len(), 1);
        assert!(!m.set_unnotified(5, Track::default()));
        assert!(m.set_unnotified(0, Track {
            title: "B".to_string(),
            ..Track::default()
        }));
        assert_eq!(m.get(0).map(|t| t.title.as_str()), Some("B"));

        m.insert_unnotified(0, Track {
            title: "C".to_string(),
            ..Track::default()
        });
        assert_eq!(m.get(0).map(|t| t.title.as_str()), Some("C"));

        let removed = m.remove_unnotified(0);
        assert_eq!(removed.title, "C");
        m.reset_unnotified();
        assert_eq!(m.len(), 0);

        m.replace_unnotified(mock_tracks());
        assert_eq!(m.len(), 6);
        assert_eq!(m.items().len(), 6);
    }

    #[test]
    fn album_artist_models_store_rows() {
        let mut albums = AlbumModel::from_vec(Vec::new());
        albums.push_unnotified(mock_albums().remove(0));
        assert_eq!(albums.len(), 1);
        assert_eq!(albums.items()[0].title, "Neon Tide");

        let mut artists = ArtistModel::from_vec(Vec::new());
        artists.push_unnotified(mock_artists().remove(0));
        assert_eq!(artists.len(), 1);
        assert_eq!(artists.items()[0].name, "Glass Coast");
    }

    #[test]
    fn live_track_shapes_parse() {
        // `parse_song_mtrir` shape: artists[], album{name}, numeric duration.
        let v = serde_json::json!({
            "title": "Live Song",
            "videoId": "vid-9",
            "artists": [{"name": "Live Artist", "id": "UC9"}],
            "album": {"name": "Live Album", "id": "MPRE9"},
            "duration_seconds": 3723u64,
            "thumbnails": [{"url": "https://img/a.jpg", "width": 100, "height": 100}]
        });
        let t = Track::from_json(&v);
        assert_eq!(t.artist, "Live Artist");
        assert_eq!(t.album, "Live Album");
        assert_eq!(t.duration, "62:03");
        assert_eq!(t.thumbnail_url, "https://img/a.jpg");
        assert!(t.is_renderable());
    }

    #[test]
    fn live_album_artist_aliases_parse() {
        let album = Album::from_json(&serde_json::json!({
            "title": "AL", "artists": [{"name": "AA"}],
            "browseId": "MPRE1", "year": "2024",
            "thumbnails": [{"url": "https://img/al.jpg", "width": 50, "height": 50}]
        }));
        assert_eq!(album.artist, "AA");
        assert_eq!(album.browse_id, "MPRE1");
        assert_eq!(album.thumbnail_url, "https://img/al.jpg");

        // Search `artist` results carry the name under `artist`.
        let artist = Artist::from_json(&serde_json::json!({
            "artist": "AR", "browseId": "UC1", "subscribers": "2M",
            "thumbnails": [{"url": "https://img/ar.jpg", "width": 50, "height": 50}]
        }));
        assert_eq!(artist.name, "AR");
        assert_eq!(artist.channel_id, "UC1");
        assert_eq!(artist.subscribers, "2M");
        assert_eq!(artist.thumbnail_url, "https://img/ar.jpg");

        // Home `parse_related_artist` shape carries the name under `title`.
        let home_artist = Artist::from_json(&serde_json::json!({
            "title": "HA", "browseId": "UC2", "subscribers": "5K"
        }));
        assert_eq!(home_artist.name, "HA");
        assert_eq!(home_artist.thumbnail_url, "");
    }

    #[test]
    fn duration_labels_format_and_fallback() {
        assert_eq!(format_duration_secs(0), "0:00");
        assert_eq!(format_duration_secs(93), "1:33");
        assert_eq!(format_duration_secs(3723), "62:03");
        // String labels win over numeric ones.
        let both = serde_json::json!({"duration": "1:00", "duration_seconds": 999u64});
        assert_eq!(duration_label_from_json(&both), "1:00");
    }

    #[test]
    fn hires_thumbnails_upgrade_google_and_ytimg_sizes() {
        assert_eq!(
            hires_thumbnail_url("https://lh3.googleusercontent.com/abc=w60-h60-l90-rj"),
            "https://lh3.googleusercontent.com/abc=w544-h544-l90-rj"
        );
        assert_eq!(
            hires_thumbnail_url("https://i.ytimg.com/vi/x/mqdefault.jpg"),
            "https://i.ytimg.com/vi/x/hqdefault.jpg"
        );
        assert_eq!(
            hires_thumbnail_url("https://i.ytimg.com/vi/x/sddefault.jpg"),
            "https://i.ytimg.com/vi/x/sddefault.jpg"
        );
        assert_eq!(hires_thumbnail_url(""), "");
    }

    #[test]
    fn small_thumbnails_shrink_google_and_ytimg_sizes() {
        assert_eq!(
            small_thumbnail_url("https://lh3.googleusercontent.com/abc=w544-h544-l90-rj"),
            "https://lh3.googleusercontent.com/abc=w96-h96-l90-rj"
        );
        assert_eq!(
            small_thumbnail_url("https://i.ytimg.com/vi/x/hqdefault.jpg"),
            "https://i.ytimg.com/vi/x/mqdefault.jpg"
        );
        assert_eq!(small_thumbnail_url(""), "");
    }

    #[test]
    fn track_ids_read_live_and_flat_shapes() {
        let live = serde_json::json!({
            "videoId": "v", "title": "T", "setVideoId": "s1",
            "artists": [{"name": "A", "id": "UCa"}], "album": {"name": "Al", "id": "MPREb1"}
        });
        let t = Track::from_json(&live);
        assert_eq!((t.artist_id.as_str(), t.album_id.as_str(), t.set_video_id.as_str()), ("UCa", "MPREb1", "s1"));
        // The flat row round-trips.
        assert_eq!(Track::from_json(&t.to_json()), t);
        // Plain-text artist/album: no ids.
        let plain = Track::from_json(&serde_json::json!({"videoId": "v", "artist": "A", "album": "Al"}));
        assert!(plain.artist_id.is_empty() && plain.album_id.is_empty());
    }
}
