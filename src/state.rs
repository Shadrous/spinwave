//! Everything the screen shows, as signals the controller writes and the
//! views read.

use std::rc::Rc;

use rugkit::{signal, Signal, Size};

use crate::models::Track;
use crate::playback::PlaybackState;

// Layout the views and the controller agree on, in logical pixels.
pub const GAP: f64 = 12.0;
/// Kept free at the top: on macOS for the window's own buttons, elsewhere as a
/// margin under the title bar.
pub const TITLE_BAR: f64 = if cfg!(target_os = "macos") { 32.0 } else { GAP };
pub const RAIL_WIDTH: f64 = 80.0;
pub const COVER_WIDTH: f64 = 360.0;
pub const QUEUE_WIDTH: f64 = 340.0;

/// Song rows, shared without copying between signals, lists and the queue.
pub type Rows = Rc<Vec<Track>>;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Screen {
    Home,
    Library,
    History,
    Settings,
    /// One playlist's songs.
    Playlist,
    /// An artist or album page.
    Page,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CardKind {
    Playlist,
    Album,
    Artist,
}

/// A tile that opens a playlist, album or artist.
#[derive(Clone, PartialEq, Debug)]
pub struct Card {
    pub kind: CardKind,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub art: String,
}

/// A loaded artist or album page (its songs live in [`Signals::page_songs`]).
#[derive(Clone, PartialEq, Debug)]
pub struct PageInfo {
    pub kind: CardKind,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub art: String,
    pub artist: String,
    pub artist_id: String,
    pub shelves: Vec<(String, Vec<Card>)>,
}

/// Which list a song row belongs to; decides what playing it queues and what
/// its menu offers.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Source {
    Songs,
    Playlist,
    History,
    Page,
    Queue,
}

/// The open song menu: where it points and the song it acts on.
#[derive(Clone, PartialEq, Debug)]
pub struct SongMenu {
    pub x: f64,
    pub y: f64,
    pub song: Track,
    pub source: Source,
    pub liked: bool,
    /// The song can be taken out of the open playlist.
    pub removable: bool,
    /// `Some` once "Add to playlist" was chosen: the playlists to pick from.
    pub playlists: Option<Vec<Card>>,
}

/// Progress of signing in, for the dialogs.
#[derive(Clone, PartialEq, Debug)]
pub enum SignIn {
    Idle,
    /// The sign-in window is open.
    Waiting,
    /// Checking the account.
    Finishing,
    Failed(String),
}

/// A song's lyrics (see `ytmusic::lyrics`).
#[derive(Debug, Default, PartialEq)]
pub struct Lyrics {
    pub lines: Vec<String>,
    /// When each line starts (milliseconds); empty if that isn't known.
    pub times: Vec<u32>,
    pub source: String,
}

impl Lyrics {
    /// The line at `ms` into the song.
    pub fn line_at(&self, ms: u32) -> Option<usize> {
        self.times
            .partition_point(|start| *start <= ms)
            .checked_sub(1)
    }
}

#[derive(Clone, Copy)]
pub struct Signals {
    pub screen: Signal<Screen>,
    /// Window content size in logical pixels.
    pub window: Signal<Size>,
    /// Covers downloaded and decoded so far; changes when there's one to draw.
    pub art_version: Signal<(u64, usize)>,

    // Home feed or search results.
    pub songs: Signal<Rows>,
    pub cards: Signal<Rc<Vec<Card>>>,
    /// "Home" or "Results for …".
    pub list_title: Signal<String>,
    /// Song count, or a loading / error line about the list.
    pub list_status: Signal<String>,

    // Library and history.
    pub playlists: Signal<Rc<Vec<Card>>>,
    pub recents: Signal<Rc<Vec<Card>>>,
    pub history: Signal<Rows>,
    pub library_status: Signal<String>,

    // The open playlist.
    pub playlist_title: Signal<String>,
    pub playlist_songs: Signal<Rows>,
    pub playlist_status: Signal<String>,

    // The open artist or album page.
    pub page: Signal<Option<Rc<PageInfo>>>,
    pub page_songs: Signal<Rows>,
    pub page_status: Signal<String>,

    // Now playing.
    pub video_id: Signal<String>,
    pub title: Signal<String>,
    pub artist: Signal<String>,
    pub cover_url: Signal<String>,
    pub state: Signal<PlaybackState>,
    pub playing: Signal<bool>,
    pub position: Signal<u32>,
    pub duration: Signal<u32>,
    pub liked: Signal<bool>,
    pub error: Signal<String>,
    pub shuffle: Signal<bool>,
    pub loop_mode: Signal<&'static str>,
    pub radio: Signal<bool>,
    pub volume: Signal<f64>,

    // Queue.
    pub queue_open: Signal<bool>,
    /// The next songs, filled only while the panel is open.
    pub queue: Signal<Rows>,
    pub next_title: Signal<String>,
    /// 1-based position in the queue and its length (0, 0 = no queue).
    pub queue_pos: Signal<(usize, usize)>,

    // Lyrics over the cover.
    pub lyrics_on: Signal<bool>,
    pub lyrics: Signal<Rc<Lyrics>>,
    /// Said instead of them: they're loading, or there are none.
    pub lyrics_note: Signal<String>,
    /// The line being sung, if the lyrics are timed.
    pub lyrics_line: Signal<Option<usize>>,

    // Account.
    pub logged_in: Signal<bool>,
    pub premium: Signal<bool>,
    pub account: Signal<String>,
    /// A one-line description under the account name.
    pub account_status: Signal<String>,
    pub sign_in: Signal<SignIn>,

    // Overlays.
    pub menu: Signal<Option<SongMenu>>,
    pub toast: Signal<String>,
    pub sign_in_open: Signal<bool>,
    pub cookie_open: Signal<bool>,
    pub upgrade_open: Signal<bool>,

    // Settings.
    pub resume: Signal<bool>,
    pub resume_position: Signal<bool>,
    pub low_performance: Signal<bool>,
    pub seed: Signal<String>,
    /// `system`, `light` or `dark`.
    pub appearance: Signal<String>,
}

impl Signals {
    pub fn new() -> Self {
        let prefs = crate::prefs::load();
        let (seed, appearance) =
            crate::palette::load().unwrap_or_else(|| ("ocean".into(), "system".into()));
        let text = || signal(String::new());
        let rows = || signal(Rows::default());
        Self {
            screen: signal(Screen::Home),
            window: signal(Size::new(1200.0, 740.0)),
            art_version: signal((0, 0)),
            songs: rows(),
            cards: signal(Rc::default()),
            list_title: signal("Home".into()),
            list_status: signal("Restoring your session…".into()),
            playlists: signal(Rc::default()),
            recents: signal(Rc::default()),
            history: rows(),
            library_status: text(),
            playlist_title: text(),
            playlist_songs: rows(),
            playlist_status: text(),
            page: signal(None),
            page_songs: rows(),
            page_status: text(),
            video_id: text(),
            title: text(),
            artist: text(),
            cover_url: text(),
            state: signal(PlaybackState::Stopped),
            playing: signal(false),
            position: signal(0),
            duration: signal(0),
            liked: signal(false),
            error: text(),
            shuffle: signal(false),
            loop_mode: signal("off"),
            radio: signal(false),
            volume: signal(0.8),
            queue_open: signal(false),
            queue: rows(),
            next_title: text(),
            queue_pos: signal((0, 0)),
            lyrics_on: signal(false),
            lyrics: signal(Rc::default()),
            lyrics_note: text(),
            lyrics_line: signal(None),
            logged_in: signal(false),
            premium: signal(false),
            account: text(),
            account_status: text(),
            sign_in: signal(SignIn::Idle),
            menu: signal(None),
            toast: text(),
            sign_in_open: signal(false),
            cookie_open: signal(false),
            upgrade_open: signal(false),
            resume: signal(prefs.resume),
            resume_position: signal(prefs.resume_position),
            low_performance: signal(prefs.low_performance),
            seed: signal(seed),
            appearance: signal(appearance),
        }
    }

    /// Whether a song is on (or loaded into) the player.
    pub fn has_song(&self) -> bool {
        !self.video_id.get().is_empty()
    }

    /// There's a song, and room for the cover pane beside the screen.
    pub fn cover_fits(&self) -> bool {
        self.has_song() && self.window.get().width >= 960.0
    }

    /// Low-performance mode drops the big cover; its pane then only opens
    /// for lyrics.
    pub fn cover_shown(&self) -> bool {
        self.cover_fits() && (!self.low_performance.get() || self.lyrics_on.get())
    }

    /// Width right of the rail and cover pane.
    pub fn content_width(&self) -> f64 {
        let cover = if self.cover_shown() {
            COVER_WIDTH + GAP
        } else {
            0.0
        };
        self.window.get().width - 3.0 * GAP - RAIL_WIDTH - cover
    }

    /// Too narrow for the queue beside the screen: it takes the whole area.
    pub fn queue_alone(&self) -> bool {
        self.queue_open.get() && self.content_width() < 720.0
    }

    /// Width of the current screen.
    pub fn screen_width(&self) -> f64 {
        let queue = if self.queue_open.get() && !self.queue_alone() {
            QUEUE_WIDTH + GAP
        } else {
            0.0
        };
        self.content_width() - queue
    }
}
