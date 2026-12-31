//! The app behind the screen: session, lists, playback and account actions.
//!
//! It drives the keyring session, the fail-closed Premium gate,
//! `LiveUrlSource`, the queue and the audio backend. Nothing here bypasses the gate: playback is checked before
//! the stream request and again before the audio backend gets the ticket.
//!
//! Workers report through [`Post`], which wakes the window. [`Controller::pump`]
//! moves their results into signals. Views never borrow the controller while
//! it changes signals: they read [`Signals`] and call it from click handlers.

mod account;
mod browse;
mod player;
mod session;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::Thread;
use std::time::{Duration, Instant, SystemTime};

use rugkit::WakeHandle;

use crate::media_controls::Media;
use crate::models::Track;
use crate::playback::audio::AudioPlayer;
use crate::playback::queue::Queue;
use crate::prefs::Prefs;
use crate::premium_gate::PremiumGate;
use crate::state::{Screen, Signals};

/// How often the window wakes while a library, playlist or page loads (the
/// shared loaders publish a status to poll, with no callback).
const POLL_MS: u64 = 100;
/// How often it wakes while a song plays.
const TICK_MS: u64 = 1000;
/// How often in a song's last seconds.
const ENDING_MS: u64 = 50;
const TOAST: Duration = Duration::from_millis(2800);

/// A finished piece of background work.
enum Done {
    Session(u64, session::Load),
    Liked(u64, HashSet<String>),
    Songs(u64, Result<Vec<Track>, String>),
    Cards(u64, Vec<crate::state::Card>),
    Stream(player::StreamLoad),
    /// Radio songs to follow the song of this stream token.
    Refill(u64, Vec<crate::playback::queue::QueueItem>),
    SignInWindow(Option<String>),
    Toast(String),
}

/// A worker's way back to the UI thread.
#[derive(Clone, Default)]
struct Post {
    inbox: Arc<Mutex<Vec<Done>>>,
    wake: Option<WakeHandle>,
}

impl Post {
    fn send(&self, done: Done) {
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.push(done);
        }
        if let Some(wake) = &self.wake {
            wake.wake();
        }
    }
}

/// Run `work` on a named thread; it reports through the [`Post`] it gets.
fn worker(name: &str, post: &Post, work: impl FnOnce(Post) + Send + 'static) -> bool {
    let post = post.clone();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || work(post))
        .is_ok()
}

/// Wakes the window at an interval; its thread sleeps while the interval is 0.
/// A new interval counts from when it's set and isn't a wake by itself.
struct Ticker {
    every_ms: Arc<AtomicU64>,
    thread: Thread,
}

impl Ticker {
    fn start(wake: impl Fn() + Send + 'static) -> Option<Self> {
        let every_ms = Arc::new(AtomicU64::new(0));
        let interval = Arc::clone(&every_ms);
        let handle = std::thread::Builder::new()
            .name("tick".into())
            .spawn(move || loop {
                let ms = interval.load(Ordering::Relaxed);
                if ms == 0 {
                    std::thread::park();
                    continue;
                }
                let due = Instant::now() + Duration::from_millis(ms);
                while interval.load(Ordering::Relaxed) == ms {
                    let left = due.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        wake();
                        break;
                    }
                    std::thread::park_timeout(left);
                }
            })
            .ok()?;
        Some(Self {
            every_ms,
            thread: handle.thread().clone(),
        })
    }

    fn set(&self, ms: u64) {
        if self.every_ms.swap(ms, Ordering::Relaxed) != ms {
            self.thread.unpark();
        }
    }
}

pub struct Controller {
    pub s: Signals,
    post: Post,
    ticker: Option<Ticker>,
    /// Never touch the keychain or the network for the session: cached lists
    /// only (`--offline` / `SPINWAVE_OFFLINE=1`).
    offline: bool,
    /// Diagnostic (`--offline --simulate-playing`): fake a playing track so
    /// the UI ticks once a second exactly as in playback, with no audio.
    simulated: Option<Instant>,
    /// Self-test: play muted and leave the saved queue alone.
    testing: bool,

    // Session (session.rs).
    gate: PremiumGate,
    gate_status: &'static str,
    account_name: String,
    /// Bumped when the account changes, so late workers are ignored.
    account_gen: u64,
    /// A saved session is shown and the live check is still running.
    rechecking: bool,
    sign_in_window: Option<std::process::Child>,

    // Playback (player.rs).
    queue: Queue,
    audio: AudioPlayer,
    stream_token: u64,
    pending: Option<player::Pending>,
    retry: crate::playback::Retry,
    /// Playlist the queue came from; empty when it isn't one.
    source_playlist: String,
    /// A restored song and the second it continues from, until it's played.
    resume_at: Option<(String, u32)>,
    /// Songs started since launch, newest first.
    recent_plays: Vec<Track>,
    media: Option<Media>,

    // Lists (browse.rs).
    songs_token: u64,
    library_token: Option<u64>,
    playlist: browse::OpenPlaylist,
    page_token: Option<u64>,
    /// Where Back returns to from a playlist or page.
    came_from: Screen,
    /// Song whose lyrics are still loading.
    lyrics_for: Option<crate::ytmusic::lyrics::Song>,

    // Account actions (account.rs).
    liked: HashSet<String>,
    /// Ratings given since signing in. They win over a loaded list, which may
    /// have been fetched before them.
    rated: HashMap<String, bool>,

    toast_until: Option<Instant>,
    /// The settings last applied, to notice a toggle or slider that moved.
    prefs: Prefs,
    volume: f64,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn runtime() -> Option<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()
}

/// A client for the stored session, for one worker. Never in tests: they'd
/// open the real keychain and act on the real account.
fn client() -> Option<(ytmusicapi::YTMusic, tokio::runtime::Runtime)> {
    if cfg!(test) {
        return None;
    }
    let (_session, yt) = crate::auth::Session::restore(&crate::auth::KeyringStore).ok()??;
    Some((yt, runtime()?))
}

impl Controller {
    pub fn new() -> Self {
        let s = Signals::new();
        Self {
            s,
            post: Post::default(),
            ticker: None,
            offline: false,
            simulated: None,
            testing: false,
            gate: PremiumGate::new_logged_out(),
            gate_status: "loggedOut",
            account_name: String::new(),
            account_gen: 0,
            rechecking: false,
            sign_in_window: None,
            queue: Queue::new(),
            audio: AudioPlayer::new(),
            stream_token: 0,
            pending: None,
            retry: crate::playback::Retry::default(),
            source_playlist: String::new(),
            resume_at: None,
            recent_plays: Vec::new(),
            media: None,
            songs_token: 0,
            library_token: None,
            playlist: browse::OpenPlaylist::default(),
            page_token: None,
            came_from: Screen::Home,
            lyrics_for: None,
            liked: HashSet::new(),
            rated: HashMap::new(),
            toast_until: None,
            prefs: crate::prefs::load(),
            volume: s.volume.get_untracked(),
        }
    }

    /// Keychain-free mode: see [`Controller::offline`].
    pub fn set_offline(&mut self, simulate_playing: bool) {
        self.offline = true;
        self.simulated = simulate_playing.then(Instant::now);
    }

    /// Play muted and don't replace the user's saved queue (`selftest.rs`).
    pub fn start_test(&mut self) {
        self.testing = true;
        self.audio.set_volume(0.0);
    }

    /// Hook up the window's wake handle, then restore the session and queue.
    pub fn attach(&mut self, wake: WakeHandle) {
        self.ticker = {
            let wake = wake.clone();
            Ticker::start(move || wake.wake())
        };
        self.post.wake = Some(wake.clone());
        if self.offline {
            self.show_offline();
            if self.simulated.is_some() {
                self.preview_playing();
            }
            return;
        }
        self.media = Media::start(move || wake.wake());
        self.restore_queue();
        self.restore_session();
    }

    /// The window is on screen. Windows ties media keys to a visible window, so
    /// they couldn't be hooked up in [`Controller::attach`].
    pub fn window_shown(&mut self) {
        if self.media.is_none() && !self.offline {
            if let Some(wake) = self.post.wake.clone() {
                self.media = Media::start(move || wake.wake());
                self.sync_media(true);
            }
        }
    }

    /// Move finished background work into signals and advance the position.
    /// Called on every wake and before every frame.
    pub fn pump(&mut self) {
        let done = self
            .post
            .inbox
            .lock()
            .map(|mut inbox| std::mem::take(&mut *inbox))
            .unwrap_or_default();
        for item in done {
            match item {
                Done::Session(gen, load) if gen == self.account_gen => self.finish_session(load),
                Done::Liked(gen, ids) if gen == self.account_gen => self.finish_liked(ids),
                Done::Session(..) | Done::Liked(..) => {}
                Done::Songs(token, result) => self.finish_songs(token, result),
                Done::Cards(token, cards) => self.finish_cards(token, cards),
                Done::Stream(load) => self.finish_stream(load),
                Done::Refill(token, songs) => self.finish_refill(token, songs),
                Done::SignInWindow(header) => self.finish_sign_in_window(header),
                Done::Toast(text) => self.toast(text),
            }
        }
        self.poll_lists();
        self.poll_media_keys();
        self.apply_settings();
        self.advance_position();
        let next_line = self.advance_lyrics();
        if self.toast_until.is_some_and(|t| Instant::now() >= t) {
            self.toast_until = None;
            self.s.toast.set(String::new());
        }
        self.schedule_ticks(next_line);
    }

    /// Plan the next wake; `next_line`: how long until the next line of the
    /// lyrics.
    fn schedule_ticks(&self, next_line: Option<Duration>) {
        let Some(ticker) = &self.ticker else { return };
        ticker.set(if self.lists_loading() {
            POLL_MS
        } else if self.s.playing.get_untracked() {
            let next_line = next_line.map_or(TICK_MS, |due| due.as_millis() as u64 + 1);
            // Notice the end of the song at once, not up to a second late.
            let left = self.s.duration.get_untracked();
            let left = left.saturating_sub(self.s.position.get_untracked());
            next_line.clamp(10, if left <= 2 { ENDING_MS } else { TICK_MS })
        } else if self.toast_until.is_some() {
            TICK_MS
        } else {
            0
        });
    }

    /// The settings toggles, the volume slider and closing a dialog only
    /// write signals; pick up what changed.
    fn apply_settings(&mut self) {
        if self.sign_in_window.is_some() && !self.s.sign_in_open.get_untracked() {
            self.cancel_sign_in();
        }
        let prefs = Prefs {
            resume: self.s.resume.get_untracked(),
            resume_position: self.s.resume_position.get_untracked(),
            low_performance: self.s.low_performance.get_untracked(),
        };
        if prefs != self.prefs {
            self.prefs = prefs;
            crate::prefs::save(prefs);
        }
        let volume = self.s.volume.get_untracked();
        if (volume - self.volume).abs() > f64::EPSILON {
            self.volume = volume;
            if !self.testing {
                self.audio.set_volume(volume as f32);
            }
        }
    }

    /// Show a one-line message above the player for a moment.
    pub fn toast(&mut self, text: impl Into<String>) {
        self.toast_until = Some(Instant::now() + TOAST);
        self.s.toast.set(text.into());
    }
}

impl Drop for Controller {
    /// The window closed: remember the queue and end the sign-in window.
    fn drop(&mut self) {
        self.save_queue();
        self.cancel_sign_in();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_the_tickers_plan_is_not_a_wake() {
        let wakes = Arc::new(AtomicU64::new(0));
        let count = Arc::clone(&wakes);
        let ticker = Ticker::start(move || {
            count.fetch_add(1, Ordering::Relaxed);
        })
        .unwrap();
        for ms in (500..600).rev() {
            ticker.set(ms);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(wakes.load(Ordering::Relaxed), 0);
        // They keep coming, never early. A busy machine may be late with them.
        let start = Instant::now();
        ticker.set(20);
        while wakes.load(Ordering::Relaxed) < 5 {
            assert!(start.elapsed() < Duration::from_secs(10), "no more ticks");
            std::thread::sleep(Duration::from_millis(1));
        }
        let ticks = wakes.load(Ordering::Relaxed);
        let most = start.elapsed().as_millis() as u64 / 20;
        assert!(ticks <= most, "{ticks} ticks, {most} at most");
        ticker.set(0);
        std::thread::sleep(Duration::from_millis(30));
        let ticks = wakes.load(Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(wakes.load(Ordering::Relaxed), ticks);
    }
}
