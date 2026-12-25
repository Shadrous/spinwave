//! Lists and where the user is: home, search, library, history, playlists,
//! artist and album pages, and lyrics.

use std::rc::Rc;
use std::time::Duration;

use rugkit::batch;
use serde_json::Value;

use super::{worker, Controller, Done};
use crate::models::{self, Album, Artist, Track};
use crate::playback::PlaybackState;
use crate::state::{Card, CardKind, Lyrics, PageInfo, Rows, Screen, SongMenu, Source};
use crate::ytmusic::{library, lyrics, pages, search};

#[derive(Default)]
pub(super) struct OpenPlaylist {
    pub id: String,
    art: String,
    /// Load being polled.
    token: Option<u64>,
    /// `token` loads a further page rather than the first.
    more: bool,
}

fn text(value: &Value, key: &str) -> String {
    models::str_at(value, key)
}

fn album_card(a: Album) -> Card {
    let subtitle = [a.artist, a.year]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" • ");
    Card {
        kind: CardKind::Album,
        id: a.browse_id,
        title: a.title,
        subtitle,
        art: a.thumbnail_url,
    }
}

fn artist_card(a: Artist) -> Card {
    Card {
        kind: CardKind::Artist,
        id: a.channel_id,
        title: a.name,
        subtitle: if a.subscribers.is_empty() {
            "Artist".into()
        } else {
            a.subscribers
        },
        art: a.thumbnail_url,
    }
}

fn cards(albums: Vec<Album>, artists: Vec<Artist>) -> Vec<Card> {
    let albums = albums.into_iter().map(album_card);
    let artists = artists.into_iter().map(artist_card);
    artists
        .chain(albums)
        .filter(|card| !card.id.is_empty())
        .collect()
}

fn playlist_card(row: &Value) -> Card {
    let (id, count) = (text(row, "playlist_id"), text(row, "count"));
    let subtitle = if id.trim_start_matches("VL") == "LM" {
        "Liked songs".into()
    } else if count.bytes().any(|b| b.is_ascii_digit()) {
        format!("{count} songs")
    } else {
        "Playlist".into()
    };
    Card {
        kind: CardKind::Playlist,
        id,
        title: text(row, "title"),
        subtitle,
        art: text(row, "thumbnail_url"),
    }
}

fn recent_card(row: &Value) -> Card {
    let (kind, label) = match text(row, "kind").as_str() {
        "album" => (CardKind::Album, "Album"),
        _ => (CardKind::Playlist, "Playlist"),
    };
    let detail = text(row, "subtitle");
    Card {
        kind,
        id: text(row, "id"),
        title: text(row, "title"),
        subtitle: if detail.is_empty() {
            label.into()
        } else {
            format!("{label} • {detail}")
        },
        art: text(row, "thumbnail_url"),
    }
}

/// One shelf of an artist page.
fn shelf(value: &Value) -> Option<(String, Vec<Card>)> {
    let kind = text(value, "kind");
    let items = value.get("items")?.as_array()?;
    let cards = items.iter().map(|item| match kind.as_str() {
        "artist" => artist_card(Artist::from_json(item)),
        "playlist" => Card {
            kind: CardKind::Playlist,
            ..album_card(Album::from_json(item))
        },
        _ => album_card(Album::from_json(item)),
    });
    Some((text(value, "title"), cards.collect()))
}

fn page_info(page: &Value) -> PageInfo {
    PageInfo {
        kind: match text(page, "kind").as_str() {
            "album" => CardKind::Album,
            _ => CardKind::Artist,
        },
        id: text(page, "id"),
        title: text(page, "title"),
        subtitle: text(page, "subtitle"),
        art: text(page, "thumbnail_url"),
        artist: text(page, "artist"),
        artist_id: text(page, "artist_id"),
        shelves: page
            .get("shelves")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(shelf)
            .collect(),
    }
}

fn json_rows(json: &str) -> Vec<Value> {
    serde_json::from_str(json).unwrap_or_default()
}

fn count_label(songs: usize) -> String {
    match songs {
        0 => "Nothing here yet".into(),
        1 => "1 song".into(),
        n => format!("{n} songs"),
    }
}

/// A shared loader's status (`loading`, `cached`, `ready`, `error:…`, `stale`).
enum Status {
    Loading,
    /// Saved rows are ready while a refresh still runs.
    Cached,
    Ready,
    Failed(String),
}

impl Status {
    fn parse(status: &str) -> Self {
        match status {
            "loading" => Self::Loading,
            "cached" => Self::Cached,
            "ready" => Self::Ready,
            other => Self::Failed(
                other
                    .strip_prefix("error:")
                    .unwrap_or("Couldn't load this. Try again.")
                    .to_string(),
            ),
        }
    }
}

impl Controller {
    // ---- Home and search -----------------------------------------------------------------

    /// Show the home feed cached on disk, if any: instant, with no network
    /// or keychain. The live load replaces it.
    fn show_cached_home(&self) -> bool {
        let Some(Value::Array(shelves)) = crate::disk_cache::read("home") else {
            return false;
        };
        self.show_shelves(&shelves);
        !self.s.songs.get_untracked().is_empty()
    }

    fn show_shelves(&self, shelves: &[Value]) {
        let shelves = shelves.to_vec();
        self.show_songs(models::tracks_from_shelves(&shelves));
        self.s.cards.set(Rc::new(cards(
            models::albums_from_shelves(&shelves),
            models::artists_from_shelves(&shelves),
        )));
    }

    fn show_songs(&self, songs: Vec<Track>) {
        batch(|| {
            self.s.list_status.set(count_label(songs.len()));
            self.s.songs.set(Rc::new(songs));
        });
    }

    /// Show the cached lists only (`--offline`, `--snapshot`).
    pub fn show_offline(&mut self) {
        self.offline = true;
        self.s.account.set("Offline".into());
        if !self.show_cached_home() {
            self.s.list_status.set("No cached home feed".into());
        }
        if let Some(saved) = crate::disk_cache::read("library") {
            let rows = |key: &str| saved.get(key).and_then(Value::as_array).cloned();
            self.show_library(
                &rows("playlists").unwrap_or_default(),
                &rows("history").unwrap_or_default(),
            );
        }
    }

    pub(super) fn load_home(&mut self) {
        self.s.list_title.set("Home".into());
        let cached = self.show_cached_home();
        if self.offline {
            return;
        }
        if !self.s.logged_in.get_untracked() {
            self.songs_token += 1;
            self.s
                .list_status
                .set("Sign in to load your home feed".into());
            return;
        }
        if !cached {
            self.s.list_status.set("Loading your home feed…".into());
        }
        self.songs_token += 1;
        let (token, gate) = (self.songs_token, self.gate_status);
        worker(
            "home-load",
            &self.post,
            move |post| match crate::ytmusic::home::live_home_shelves(gate) {
                Ok(shelves) => {
                    let tiles = cards(
                        models::albums_from_shelves(&shelves),
                        models::artists_from_shelves(&shelves),
                    );
                    let songs = models::tracks_from_shelves(&shelves);
                    drop(shelves);
                    post.send(Done::Songs(token, Ok(songs)));
                    post.send(Done::Cards(token, tiles));
                }
                Err(e) => post.send(Done::Songs(token, Err(e))),
            },
        );
    }

    /// Search YouTube Music; an empty query goes back to the home feed.
    pub fn search(&mut self, query: &str) {
        self.s.screen.set(Screen::Home);
        let query = query.trim().to_string();
        if query.is_empty() {
            self.load_home();
            return;
        }
        if self.offline {
            self.toast("Offline: search needs your sign-in");
            return;
        }
        self.s.list_title.set(format!("Results for “{query}”"));
        self.s.list_status.set("Searching…".into());
        self.songs_token += 1;
        let (token, gate) = (self.songs_token, self.gate_status);
        worker("search", &self.post, move |post| {
            let songs = search::live_search_tracks(&query, gate).map(|(rows, _)| rows);
            let found = songs.is_ok();
            post.send(Done::Songs(token, songs));
            if found {
                // Both read the same cached response.
                let albums = search::live_search_albums(&query, gate).unwrap_or_default();
                let artists = search::live_search_artists(&query, gate).unwrap_or_default();
                post.send(Done::Cards(token, cards(albums.0, artists.0)));
            }
        });
    }

    pub(super) fn finish_songs(&mut self, token: u64, result: Result<Vec<Track>, String>) {
        if token != self.songs_token {
            return;
        }
        match result {
            Ok(songs) => self.show_songs(songs),
            Err(message) => self.s.list_status.set(message),
        }
    }

    pub(super) fn finish_cards(&mut self, token: u64, cards: Vec<Card>) {
        if token == self.songs_token {
            self.s.cards.set(Rc::new(cards));
        }
    }

    // ---- Moving around -------------------------------------------------------------------

    pub fn go(&mut self, screen: Screen) {
        match screen {
            // Home again while showing search results: back to the feed.
            Screen::Home if self.s.screen.get_untracked() == Screen::Home => {
                if self.s.list_title.get_untracked() != "Home" {
                    self.load_home();
                }
            }
            Screen::Library | Screen::History => self.load_library(),
            _ => {}
        }
        if self.s.queue_alone() {
            self.s.queue_open.set(false);
        }
        self.s.screen.set(screen);
    }

    pub fn back(&mut self) {
        self.go(self.came_from);
    }

    fn enter(&mut self, screen: Screen) {
        let from = self.s.screen.get_untracked();
        if !matches!(from, Screen::Playlist | Screen::Page) {
            self.came_from = from;
        }
        self.go(screen);
    }

    pub fn open_card(&mut self, card: &Card) {
        match card.kind {
            CardKind::Playlist => self.open_playlist(card),
            CardKind::Album => self.open_page("album", &card.id),
            CardKind::Artist => self.open_page("artist", &card.id),
        }
    }

    // ---- Library and history -------------------------------------------------------------

    fn load_library(&mut self) {
        self.refresh_history();
        if self.offline {
            return;
        }
        if !self.s.premium.get_untracked() {
            self.clear_lists();
            return;
        }
        if self.s.playlists.get_untracked().is_empty() {
            self.s.library_status.set("Loading your library…".into());
        }
        self.library_token = Some(library::start_library_load(self.gate_status));
        self.poll_library();
    }

    /// Reload the library if it's on screen (the account changed).
    pub(super) fn reload_library(&mut self) {
        if matches!(
            self.s.screen.get_untracked(),
            Screen::Library | Screen::History
        ) {
            self.load_library();
        }
    }

    pub(super) fn clear_lists(&mut self) {
        self.library_token = None;
        self.playlist = OpenPlaylist::default();
        self.page_token = None;
        batch(|| {
            self.s.playlists.set(Rc::default());
            self.s.recents.set(Rc::default());
            self.s.history.set(Rc::default());
            self.s.library_status.set(String::new());
            self.s.playlist_songs.set(Rc::default());
            self.s.page.set(None);
            self.s.page_songs.set(Rc::default());
        });
        if matches!(
            self.s.screen.get_untracked(),
            Screen::Playlist | Screen::Page
        ) {
            self.s.screen.set(Screen::Home);
        }
    }

    fn poll_library(&mut self) {
        let Some(token) = self.library_token else {
            return;
        };
        match Status::parse(&library::library_load_status(token)) {
            Status::Loading => return,
            // Show the saved rows once, then wait for the refresh.
            Status::Cached if !self.s.playlists.get_untracked().is_empty() => return,
            Status::Cached => {}
            Status::Ready => self.library_token = None,
            Status::Failed(message) => {
                self.library_token = None;
                self.s.library_status.set(message);
                return;
            }
        }
        self.show_library(
            &json_rows(&library::playlists_json()),
            &json_rows(&library::history_json()),
        );
    }

    fn show_library(&self, playlists: &[Value], history: &[Value]) {
        let recents = json_rows(&library::recent_collections_json());
        batch(|| {
            self.s
                .playlists
                .set(Rc::new(playlists.iter().map(playlist_card).collect()));
            self.s
                .recents
                .set(Rc::new(recents.iter().map(recent_card).collect()));
            self.s.history.set(self.merged_history(history));
            self.s.library_status.set(String::new());
        });
    }

    /// Songs played in this app first, then the account's history, each once.
    fn merged_history(&self, remote: &[Value]) -> Rows {
        let mut seen = std::collections::HashSet::new();
        let rows = self
            .recent_plays
            .iter()
            .cloned()
            .chain(remote.iter().map(Track::from_json))
            .filter(|row| row.is_renderable() && seen.insert(row.video_id.clone()));
        Rc::new(rows.collect())
    }

    pub(super) fn refresh_history(&self) {
        if !self.offline && self.s.logged_in.get_untracked() {
            let remote = json_rows(&library::history_json());
            self.s.history.set(self.merged_history(&remote));
        }
    }

    /// Remember the playlist or album a song was started from, for "Recent".
    pub(super) fn remember_collection(&self, source: Source) {
        let entry = |kind: &str, id: &str, title: &str, subtitle: &str, art: &str| {
            library::remember_collection(serde_json::json!({
                "kind": kind, "id": id, "title": title,
                "subtitle": subtitle, "thumbnail_url": art,
            }));
        };
        match source {
            Source::Playlist => {
                let title = self.s.playlist_title.get_untracked();
                entry(
                    "playlist",
                    &self.playlist.id,
                    &title,
                    "",
                    &self.playlist.art,
                );
            }
            Source::Page => {
                if let Some(page) = self.s.page.get_untracked() {
                    if page.kind == CardKind::Album {
                        entry("album", &page.id, &page.title, &page.artist, &page.art);
                    }
                }
            }
            _ => {}
        }
    }

    // ---- A playlist ----------------------------------------------------------------------

    fn open_playlist(&mut self, card: &Card) {
        if self.offline {
            self.toast("Offline: opening this needs your sign-in");
            return;
        }
        batch(|| {
            self.s.playlist_title.set(card.title.clone());
            self.s.playlist_songs.set(Rc::default());
            self.s.playlist_status.set("Loading playlist…".into());
        });
        self.playlist = OpenPlaylist {
            id: card.id.clone(),
            art: card.art.clone(),
            token: Some(library::start_playlist_load(&card.id, self.gate_status)),
            more: false,
        };
        self.enter(Screen::Playlist);
        self.poll_playlist();
    }

    /// Near the end of the open playlist: fetch its next page.
    pub fn load_more_songs(&mut self) {
        let playlist = &mut self.playlist;
        if playlist.token.is_none() && library::playlist_has_more(&playlist.id) {
            let token = library::start_playlist_more(&playlist.id, self.gate_status);
            if token > 0 {
                playlist.token = Some(token);
                playlist.more = true;
                self.schedule_ticks(None);
            }
        }
    }

    fn poll_playlist(&mut self) {
        let Some(token) = self.playlist.token else {
            return;
        };
        let shown = self.s.playlist_songs.get_untracked();
        match Status::parse(&library::playlist_load_status(token)) {
            Status::Loading => return,
            Status::Cached if !shown.is_empty() => return,
            Status::Cached => {}
            Status::Ready => self.playlist.token = None,
            Status::Failed(message) => {
                self.playlist.token = None;
                self.s.playlist_status.set(message);
                return;
            }
        }
        // A further page goes after the rows on screen.
        let rows = if std::mem::take(&mut self.playlist.more) {
            let mut rows = Rc::unwrap_or_clone(shown);
            rows.extend(library::playlist_tracks(&self.playlist.id, rows.len()));
            rows
        } else {
            library::playlist_tracks(&self.playlist.id, 0)
        };
        batch(|| {
            self.s
                .playlist_status
                .set(if library::playlist_has_more(&self.playlist.id) {
                    format!("{}+ songs", rows.len())
                } else {
                    count_label(rows.len())
                });
            self.s.playlist_songs.set(Rc::new(rows));
        });
    }

    // ---- Artist and album pages ----------------------------------------------------------

    /// Open an artist (channel id) or album (browse id, or a song's video id
    /// to look its album up) page.
    pub fn open_page(&mut self, kind: &str, id: &str) {
        if self.offline {
            self.toast("Offline: opening this needs your sign-in");
            return;
        }
        if id.is_empty() {
            return;
        }
        batch(|| {
            self.s.page.set(None);
            self.s.page_songs.set(Rc::default());
            self.s.page_status.set("Loading…".into());
        });
        self.page_token = Some(pages::start_page_load(kind, id, self.gate_status));
        self.enter(Screen::Page);
    }

    pub fn open_artist_of(&mut self, song: &Track) {
        if song.artist_id.is_empty() {
            self.search(&song.artist);
        } else {
            self.open_page("artist", &song.artist_id);
        }
    }

    pub fn open_album_of(&mut self, song: &Track) {
        // Without an album id the page looks it up from the song.
        let id = if song.album_id.is_empty() {
            &song.video_id
        } else {
            &song.album_id
        };
        self.open_page("album", id);
    }

    /// The player's title and artist lead to their album and artist.
    pub fn open_current(&mut self, album: bool) {
        let Some(song) = self.queue.current().map(super::player::track) else {
            return;
        };
        if album {
            self.open_album_of(&song);
        } else {
            self.open_artist_of(&song);
        }
    }

    fn poll_page(&mut self) {
        let Some(token) = self.page_token else { return };
        match Status::parse(&pages::page_load_status(token)) {
            Status::Loading | Status::Cached => return,
            Status::Ready => {}
            Status::Failed(message) => {
                self.page_token = None;
                self.s.page_status.set(message);
                return;
            }
        }
        self.page_token = None;
        let page: Value = serde_json::from_str(&pages::page_json()).unwrap_or_default();
        let songs = page.get("tracks").and_then(Value::as_array);
        let songs: Vec<Track> = songs.into_iter().flatten().map(Track::from_json).collect();
        batch(|| {
            self.s.page_status.set(String::new());
            self.s.page_songs.set(Rc::new(songs));
            self.s.page.set(Some(Rc::new(page_info(&page))));
        });
    }

    // ---- Lyrics --------------------------------------------------------------------------

    pub fn toggle_lyrics(&mut self) {
        self.s.lyrics_on.update(|on| *on = !*on);
        self.load_lyrics();
    }

    /// Fetch the current song's lyrics, only while they're shown.
    pub(super) fn load_lyrics(&mut self) {
        self.lyrics_for = None;
        let s = self.s;
        let video_id = s.video_id.get_untracked();
        if !s.lyrics_on.get_untracked() || video_id.is_empty() {
            return;
        }
        s.lyrics.set(Rc::default());
        s.lyrics_line.set(None);
        if self.offline {
            s.lyrics_note.set("Lyrics need a connection".into());
            return;
        }
        s.lyrics_note.set("Loading lyrics…".into());
        let duration_secs = s.duration.get_untracked();
        // The length tells versions of a song apart; it's known once the song
        // has loaded, which comes back here.
        if duration_secs == 0 && s.state.get_untracked() == PlaybackState::Loading {
            return;
        }
        self.lyrics_for = Some(lyrics::Song {
            video_id,
            title: s.title.get_untracked(),
            artist: s.artist.get_untracked(),
            duration_secs,
        });
        self.poll_lyrics();
    }

    fn poll_lyrics(&mut self) {
        let Some(song) = &self.lyrics_for else {
            return;
        };
        let json = lyrics::lyrics_json(song, self.gate_status);
        if json.is_empty() {
            return;
        }
        self.lyrics_for = None;
        let found: Value = serde_json::from_str(&json).unwrap_or_default();
        let list = |key| {
            found
                .get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        };
        let lines: Vec<String> = list("lines")
            .filter_map(|line| line.as_str().map(str::to_string))
            .collect();
        self.s.lyrics_note.set(if lines.is_empty() {
            "No lyrics for this song".into()
        } else {
            String::new()
        });
        self.s.lyrics.set(Rc::new(Lyrics {
            lines,
            times: list("times")
                .filter_map(|ms| Some(ms.as_u64()? as u32))
                .collect(),
            source: text(&found, "source"),
        }));
        self.advance_lyrics();
    }

    /// Light up the line being sung; returns how long it lasts.
    pub(super) fn advance_lyrics(&mut self) -> Option<Duration> {
        let s = self.s;
        if !s.lyrics_on.get_untracked() {
            return None;
        }
        let at = self.position_ms();
        let (line, next) = s.lyrics.with_untracked(|lyrics| {
            let line = lyrics.line_at(at);
            let next = lyrics.times.get(line.map_or(0, |line| line + 1)).copied();
            (line, next)
        });
        s.lyrics_line.set_if_changed(line);
        Some(Duration::from_millis(u64::from(next? - at)))
    }

    /// Play from the start of a line of the lyrics.
    pub fn play_from_line(&mut self, line: usize) {
        let start = self.s.lyrics.with_untracked(|l| l.times.get(line).copied());
        if let Some(start) = start {
            self.seek(Duration::from_millis(u64::from(start)));
            self.advance_lyrics();
        }
    }

    // ---- Polling -------------------------------------------------------------------------

    pub(super) fn lists_loading(&self) -> bool {
        self.library_token.is_some()
            || self.playlist.token.is_some()
            || self.page_token.is_some()
            || self.lyrics_for.is_some()
    }

    pub(super) fn poll_lists(&mut self) {
        self.poll_library();
        self.poll_playlist();
        self.poll_page();
        self.poll_lyrics();
    }

    // ---- Song menu -----------------------------------------------------------------------

    /// Open the menu of row `index` at a window position.
    pub fn open_menu(&mut self, source: Source, index: usize, x: f64, y: f64) {
        let rows = self.rows(source);
        let Some(song) = rows.get(index).cloned() else {
            return;
        };
        self.s.menu.set(Some(SongMenu {
            x,
            y,
            liked: self.liked.contains(&song.video_id),
            removable: source == Source::Playlist && self.can_remove_from_playlist(&song),
            song,
            source,
            playlists: None,
        }));
    }

    /// Switch the open menu to the playlists a song can be added to.
    pub fn choose_playlist(&mut self) {
        let playlists: Vec<Card> = json_rows(&library::editable_playlists_json())
            .iter()
            .map(playlist_card)
            .collect();
        if playlists.is_empty() {
            self.s.menu.set(None);
            self.toast("Open your library once to load your playlists");
            return;
        }
        self.s.menu.update(|menu| {
            if let Some(menu) = menu {
                menu.playlists = Some(playlists);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playlist_cards_say_what_they_hold() {
        let card = |id: &str, count: &str| {
            playlist_card(&serde_json::json!({"playlist_id": id, "title": "T", "count": count}))
        };
        assert_eq!(card("VLLM", "").subtitle, "Liked songs");
        assert_eq!(card("PL1", "42").subtitle, "42 songs");
        assert_eq!(card("PL1", "").subtitle, "Playlist");
    }

    #[test]
    fn artist_pages_keep_each_shelf_kind() {
        let page = page_info(&serde_json::json!({
            "kind": "artist", "id": "UC1", "title": "Deniz",
            "shelves": [
                {"title": "Albums", "kind": "album", "items": [
                    {"title": "Nostalji", "browse_id": "MPREb1", "artist": "Deniz", "year": "2019"}]},
                {"title": "Playlists", "kind": "playlist", "items": [
                    {"title": "Mix", "browse_id": "PL1", "artist": "Playlist", "year": ""}]},
                {"title": "Fans also like", "kind": "artist", "items": [
                    {"name": "Other", "channel_id": "UC2", "subscribers": "5K"}]},
            ],
        }));
        assert_eq!(page.kind, CardKind::Artist);
        let first: Vec<&Card> = page.shelves.iter().map(|(_, cards)| &cards[0]).collect();
        assert_eq!(first[0].kind, CardKind::Album);
        assert_eq!(first[0].subtitle, "Deniz • 2019");
        assert_eq!(
            (first[1].kind, first[1].id.as_str()),
            (CardKind::Playlist, "PL1")
        );
        assert_eq!(
            (first[2].kind, first[2].id.as_str()),
            (CardKind::Artist, "UC2")
        );
    }

    #[test]
    fn loader_statuses_parse() {
        assert!(matches!(Status::parse("ready"), Status::Ready));
        assert!(
            matches!(Status::parse("error:No network"), Status::Failed(m) if m == "No network")
        );
        assert!(matches!(Status::parse("stale"), Status::Failed(_)));
    }
}
