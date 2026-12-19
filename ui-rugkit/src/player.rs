//! Session, home feed and playback for the rugkit shell.
//!
//! This is the Qt shell's `Backend` logic (`../../src/main.rs`) reduced to what
//! the prototype's one screen needs, driving the same shared modules: the
//! keyring session, the fail-closed Premium gate, `LiveUrlSource`, the shuffle
//! queue and the rodio backend. Nothing here bypasses the gate: playback is
//! checked before the stream request and again before rodio gets the ticket,
//! exactly as in the Qt shell.
//!
//! Workers report into mutex slots and wake the window; [`Player::pump`] runs
//! at the start of every frame, moves finished work into signals, and keeps
//! the one-second position tick running only while something is playing, so
//! a paused or stopped player leaves the window fully idle.

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use rugkit::{batch, signal, Signal, WakeHandle};

use crate::models::Track;
use crate::playback::backend::AudioBackend;
use crate::playback::lean::LeanBackend;
use crate::playback::queue::{Queue, QueueItem};
use crate::playback::{PlaybackError, PlaybackState, PlaybackUrlSource, StreamTicket};
use crate::premium_gate::{GateStatus, Playability, PremiumGate, PremiumSignals};

/// How long a saved gate result may stand in for the launch probe (the Qt
/// shell's `SESSION_CACHE_MAX_AGE_SECS`).
const SESSION_CACHE_MAX_AGE_SECS: u64 = 3 * 24 * 3600;

/// Everything the UI reads. All `Copy` handles, read inside reactive closures.
#[derive(Clone, Copy)]
pub struct Signals {
    pub songs: Signal<Rc<Vec<Track>>>,
    /// "Home", "Results for …", or a loading / error line about the list.
    pub list_title: Signal<String>,
    pub list_status: Signal<String>,
    pub video_id: Signal<String>,
    pub title: Signal<String>,
    pub artist: Signal<String>,
    pub cover_url: Signal<String>,
    pub state: Signal<PlaybackState>,
    pub playing: Signal<bool>,
    pub position: Signal<u32>,
    pub duration: Signal<u32>,
    pub shuffle: Signal<bool>,
    pub loop_mode: Signal<&'static str>,
    pub radio: Signal<bool>,
    pub next_title: Signal<String>,
    pub next_artist: Signal<String>,
    /// 1-based position in the queue and its length (0, 0 = no queue).
    pub queue_pos: Signal<(usize, usize)>,
    pub error: Signal<String>,
    pub account: Signal<String>,
    /// Bumped when cover art finishes downloading, so art painters redraw.
    pub art_version: Signal<u64>,
    /// Window content height in logical pixels (sizes the cover canvas).
    pub window_height: Signal<f64>,
}

impl Signals {
    fn new() -> Self {
        Self {
            songs: signal(Rc::new(Vec::new())),
            list_title: signal("Home".to_string()),
            list_status: signal("Restoring your session…".to_string()),
            video_id: signal(String::new()),
            title: signal(String::new()),
            artist: signal(String::new()),
            cover_url: signal(String::new()),
            state: signal(PlaybackState::Stopped),
            playing: signal(false),
            position: signal(0),
            duration: signal(0),
            shuffle: signal(false),
            loop_mode: signal("off"),
            radio: signal(false),
            next_title: signal(String::new()),
            next_artist: signal(String::new()),
            queue_pos: signal((0, 0)),
            error: signal(String::new()),
            account: signal(String::new()),
            art_version: signal(0),
            window_height: signal(800.0),
        }
    }
}

/// Live probe result computed off the UI thread.
struct ProbeOutcome {
    session_logged_in: bool,
    session_name: String,
    probed: Option<(crate::premium_gate::ProbeReport, Option<String>)>,
}

enum SessionLoad {
    Failed(String),
    NotSignedIn,
    Probed(ProbeOutcome),
}

/// A list load (home or search) landed: rows, or a display-safe error.
struct ListLoad {
    token: u64,
    result: Result<Vec<Track>, String>,
}

struct Pending {
    token: u64,
    title: String,
    artist: String,
    row_duration: u32,
}

struct PlaybackLoad {
    token: u64,
    ticket: Result<StreamTicket, PlaybackError>,
    refill: Vec<QueueItem>,
}

/// Slots workers fill; the UI thread drains them in [`Player::pump`].
#[derive(Default)]
struct Inbox {
    session: Mutex<Option<SessionLoad>>,
    list: Mutex<Option<ListLoad>>,
    playback: Mutex<Vec<PlaybackLoad>>,
}

pub struct Player {
    pub s: Signals,
    /// Never touch the keychain or the network for the session: show the
    /// cached home feed only (`--offline` / `SPINWAVE_OFFLINE=1`).
    offline: bool,
    /// Diagnostic (`--offline --simulate-playing`): fake a playing track so
    /// the UI ticks once a second exactly as in playback, with no audio.
    simulated: Option<std::time::Instant>,
    gate: PremiumGate,
    gate_status: &'static str,
    logged_in: bool,
    queue: Queue,
    audio: LeanBackend,
    token: u64,
    pending: Option<Pending>,
    list_token: u64,
    /// The list rows a click starts from (the home feed or search results).
    autoplay: bool,
    session_loading: bool,
    session_rechecking: bool,
    inbox: Arc<Inbox>,
    wake: Option<WakeHandle>,
    /// Keeps the one-second tick thread waking the window.
    ticking: Arc<AtomicBool>,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn gate_status_str(status: GateStatus) -> &'static str {
    match status {
        GateStatus::LoggedOut => "loggedOut",
        GateStatus::Premium => "premium",
        GateStatus::UpgradeRequired => "upgradeRequired",
    }
}

fn account_label(logged_in: bool, name: &str, status: GateStatus) -> String {
    if !logged_in {
        return "Not signed in".to_string();
    }
    let who = if name.trim().is_empty() {
        "Signed in"
    } else {
        name.trim()
    };
    match status {
        GateStatus::Premium => format!("{who} • Premium"),
        GateStatus::UpgradeRequired => format!("{who} • Upgrade required"),
        GateStatus::LoggedOut => "Not signed in".to_string(),
    }
}

fn unknown_signals(logged_in: bool) -> PremiumSignals {
    PremiumSignals {
        logged_in,
        home_ok: false,
        premium_badge: None,
        explore_top_songs: None,
        ads_absent: None,
        topbar_premium: None,
        hires_audio: None,
        playability: Playability::Unknown,
    }
}

fn error_message(error: PlaybackError) -> String {
    crate::playback::upgrade_message_for(error).unwrap_or_else(|| error.to_string())
}

fn current_thread_runtime() -> Option<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()
}

/// The Qt shell's `run_probe`: live gate probe plus the account name.
fn run_probe(session: &crate::auth::Session, yt: &ytmusicapi::YTMusic) -> ProbeOutcome {
    let session_logged_in = session.is_logged_in();
    let session_name = session.account_name().unwrap_or("").to_string();
    let Some(runtime) = current_thread_runtime() else {
        return ProbeOutcome {
            session_logged_in,
            session_name,
            probed: None,
        };
    };
    let report = runtime.block_on(crate::auth::probe_report(
        yt,
        crate::premium_gate::PROBE_VIDEO_ID,
    ));
    let live_name = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(10), crate::auth::fetch_account_name(yt))
            .await
            .ok()
            .flatten()
    });
    ProbeOutcome {
        session_logged_in,
        session_name,
        probed: Some((report, live_name)),
    }
}

impl Player {
    pub fn new() -> Self {
        Self {
            s: Signals::new(),
            offline: false,
            simulated: None,
            gate: PremiumGate::new_logged_out(),
            gate_status: "loggedOut",
            logged_in: false,
            queue: Queue::new(),
            audio: LeanBackend::new(),
            token: 0,
            pending: None,
            list_token: 0,
            autoplay: true,
            session_loading: false,
            session_rechecking: false,
            inbox: Arc::new(Inbox::default()),
            wake: None,
            ticking: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Hook up the window's wake handle and start the session restore.
    pub fn attach(&mut self, wake: WakeHandle) {
        // The tick thread: wakes the window once a second while `ticking`.
        let ticking = Arc::clone(&self.ticking);
        let tick_wake = wake.clone();
        let _ = std::thread::Builder::new()
            .name("position-tick".into())
            .spawn(move || loop {
                std::thread::sleep(Duration::from_secs(1));
                if ticking.load(Ordering::Relaxed) {
                    tick_wake.wake();
                }
            });
        self.wake = Some(wake);
        self.restore_session();
    }

    /// Start the simulated playback described on [`Player::simulated`].
    pub fn simulate_playing(&mut self) {
        self.preview_now_playing(0);
        self.s.position.set(0);
        self.s.playing.set(true);
        self.simulated = Some(std::time::Instant::now());
        self.update_ticking();
    }

    /// Ask for [`Player::simulate_playing`] once the cached rows are shown.
    pub fn simulate_on_attach(&mut self) {
        self.simulated = Some(std::time::Instant::now());
    }

    /// Silence playback (the self-test plays real songs).
    pub fn mute(&mut self) {
        self.audio.set_volume(0.0);
    }

    /// Keychain-free mode: see [`Player::offline`].
    pub fn set_offline(&mut self, offline: bool) {
        self.offline = offline;
    }

    /// True once the visible list has finished loading (rows or an error).
    pub fn list_settled(&self) -> bool {
        let status = self.s.list_status.get_untracked();
        !status.ends_with('…')
    }

    fn waker(&self) -> Option<WakeHandle> {
        self.wake.clone()
    }

    // ---- Session -------------------------------------------------------------------------

    /// The Qt shell's `restore_session`: apply the saved gate result at once,
    /// then recheck it with a live probe on a worker.
    fn restore_session(&mut self) {
        if self.offline {
            let cached = self.show_cached_home();
            self.s.account.set("Offline".into());
            if !cached {
                self.s.list_status.set("No cached home feed".into());
            } else if self.simulated.is_some() {
                self.simulate_playing();
            }
            return;
        }
        let saved = crate::disk_cache::read("session").and_then(|v| {
            let at = v.get("saved")?.as_u64()?;
            if now_secs().saturating_sub(at) > SESSION_CACHE_MAX_AGE_SECS {
                return None;
            }
            let gate = v.get("gate")?.as_str()?.to_string();
            if !["premium", "upgradeRequired"].contains(&gate.as_str()) {
                return None;
            }
            let name = v
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("")
                .to_string();
            Some((gate, name))
        });
        if let Some((gate, name)) = saved {
            self.gate = crate::ytmusic::gate_from_status_str(&gate);
            self.apply_session(true, &name);
            self.session_rechecking = true;
            self.load_home();
        } else {
            self.session_loading = true;
        }
        let inbox = Arc::clone(&self.inbox);
        let wake = self.waker();
        let _ = std::thread::Builder::new()
            .name("session-restore".into())
            .spawn(move || {
                let load = match crate::auth::Session::restore(&crate::auth::KeyringStore) {
                    Err(e) => SessionLoad::Failed(format!("session restore failed: {e}")),
                    Ok(None) => SessionLoad::NotSignedIn,
                    Ok(Some((session, yt))) => SessionLoad::Probed(run_probe(&session, &yt)),
                };
                if let Ok(mut slot) = inbox.session.lock() {
                    *slot = Some(load);
                }
                if let Some(w) = wake {
                    w.wake();
                }
            });
    }

    fn apply_session(&mut self, logged_in: bool, name: &str) {
        let status = if logged_in {
            self.gate.status()
        } else {
            GateStatus::LoggedOut
        };
        self.logged_in = logged_in;
        self.gate_status = gate_status_str(status);
        self.s.account.set(account_label(logged_in, name, status));
    }

    fn apply_logged_out(&mut self) {
        self.gate = PremiumGate::new_logged_out();
        self.apply_session(false, "");
    }

    /// The Qt shell's `apply_probe`: fold the live probe into the cached gate,
    /// fail-closed on any runtime or probe failure.
    fn apply_probe(&mut self, outcome: ProbeOutcome) {
        let Some((report, live_name)) = outcome.probed else {
            self.gate.apply(&unknown_signals(true), SystemTime::now());
            self.apply_session(true, &outcome.session_name);
            return;
        };
        let signals = PremiumSignals {
            logged_in: report.logged_in,
            home_ok: report.home_ok,
            premium_badge: report.premium_badge,
            explore_top_songs: report.explore_top_songs,
            ads_absent: report.ads_absent,
            topbar_premium: report.topbar_premium,
            hires_audio: report.hires_audio,
            playability: report.playability,
        };
        self.gate.apply(&signals, SystemTime::now());
        let logged_in = outcome.session_logged_in && report.logged_in;
        let name = live_name
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(outcome.session_name);
        if logged_in {
            self.apply_session(true, &name);
        } else {
            self.apply_logged_out();
        }
        eprintln!("session restore: {}", report.render());
    }

    fn finish_session(&mut self, load: SessionLoad) {
        let rechecking = std::mem::take(&mut self.session_rechecking);
        let before = self.gate_status;
        match load {
            SessionLoad::Failed(msg) => {
                eprintln!("{msg}");
                self.apply_logged_out();
            }
            SessionLoad::NotSignedIn => self.apply_logged_out(),
            SessionLoad::Probed(outcome) => self.apply_probe(outcome),
        }
        self.session_loading = false;
        // The Qt shell's `save_session_cache`.
        if self.logged_in {
            crate::disk_cache::write(
                "session",
                &serde_json::json!({
                    "gate": self.gate_status,
                    "name": self.s.account.get_untracked().split(" • ").next().unwrap_or(""),
                    "saved": now_secs(),
                }),
            );
        } else {
            crate::disk_cache::remove("session");
        }
        if !self.logged_in {
            self.s
                .list_status
                .set("Not signed in. Sign in with the Spinwave app, then reopen this one.".into());
        } else if !rechecking || before != self.gate_status {
            self.load_home();
        }
    }

    // ---- Lists ---------------------------------------------------------------------------

    /// Show the home feed the Spinwave app cached on disk, if any. Instant,
    /// no network or keychain; the live load replaces it.
    pub fn show_cached_home(&mut self) -> bool {
        let Some(serde_json::Value::Array(shelves)) = crate::disk_cache::read("home") else {
            return false;
        };
        let rows = crate::models::tracks_from_shelves(&shelves);
        if rows.is_empty() {
            return false;
        }
        let n = rows.len();
        batch(|| {
            self.s.list_title.set("Home".into());
            self.s.songs.set(Rc::new(rows));
            self.s.list_status.set(format!("{n} songs"));
        });
        true
    }

    /// Fill the now-playing fields from row `index` without loading or
    /// playing anything. Only for `--snapshot --as-playing` layout checks.
    pub fn preview_now_playing(&mut self, index: usize) {
        let rows = self.s.songs.get_untracked();
        let items: Vec<QueueItem> = rows.iter().map(QueueItem::from).collect();
        if index >= items.len() {
            return;
        }
        self.queue.set_from_list(items, index);
        let Some(item) = self.queue.current().cloned() else {
            return;
        };
        batch(|| {
            self.s.video_id.set(item.video_id.clone());
            self.s.title.set(item.title.clone());
            self.s.artist.set(item.artist.clone());
            self.s.cover_url.set(item.thumbnail_url.clone());
            self.s.duration.set(item.duration_secs.max(200));
            self.s.position.set(item.duration_secs.max(200) / 3);
        });
        self.refresh_queue_view();
    }

    fn load_home(&mut self) {
        self.show_cached_home();
        if self.offline {
            return;
        }
        self.s.list_title.set("Home".into());
        let gate = self.gate_status;
        self.load_list("Loading your home feed…", move || {
            crate::ytmusic::home::live_home_tracks(gate).map(|(rows, _)| rows)
        });
    }

    /// Search YouTube Music; an empty query goes back to the home feed.
    pub fn search(&mut self, query: &str) {
        let query = query.trim().to_string();
        if query.is_empty() {
            self.load_home();
            return;
        }
        if self.offline {
            self.s
                .error
                .set("Offline mode: search needs your sign-in.".into());
            return;
        }
        self.s.list_title.set(format!("Results for “{query}”"));
        let gate = self.gate_status;
        self.load_list("Searching…", move || {
            crate::ytmusic::search::live_search_tracks(&query, gate).map(|(rows, _)| rows)
        });
    }

    fn load_list(
        &mut self,
        status: &str,
        work: impl FnOnce() -> Result<Vec<Track>, String> + Send + 'static,
    ) {
        self.list_token = self.list_token.wrapping_add(1);
        let token = self.list_token;
        self.s.list_status.set(status.to_string());
        let inbox = Arc::clone(&self.inbox);
        let wake = self.waker();
        let _ = std::thread::Builder::new()
            .name("list-load".into())
            .spawn(move || {
                let result = work();
                if let Ok(mut slot) = inbox.list.lock() {
                    *slot = Some(ListLoad { token, result });
                }
                if let Some(w) = wake {
                    w.wake();
                }
            });
    }

    fn finish_list(&mut self, load: ListLoad) {
        if load.token != self.list_token {
            return;
        }
        match load.result {
            Ok(rows) => {
                let n = rows.len();
                batch(|| {
                    self.s.songs.set(Rc::new(rows));
                    self.s.list_status.set(match n {
                        0 => "Nothing here yet.".into(),
                        1 => "1 song".into(),
                        n => format!("{n} songs"),
                    });
                });
            }
            Err(msg) => self.s.list_status.set(msg),
        }
    }

    // ---- Playback ------------------------------------------------------------------------

    /// Play row `index` of the visible list; the list becomes the queue.
    pub fn play_row(&mut self, index: usize) {
        let rows = self.s.songs.get_untracked();
        if index >= rows.len() {
            return;
        }
        let items: Vec<QueueItem> = rows.iter().map(QueueItem::from).collect();
        self.queue.set_from_list(items, index);
        if let Some(item) = self.queue.current().cloned() {
            self.request(item);
        }
    }

    /// Header Play: resume, or start the list from the top.
    pub fn play_or_start(&mut self) {
        if self.queue.current().is_some() || self.queue.len() > 0 {
            self.toggle_play();
        } else {
            self.play_row(0);
        }
    }

    /// Header Shuffle: shuffle on, then start a random unplayed row.
    pub fn shuffle_play(&mut self) {
        if !self.s.shuffle.get_untracked() {
            self.toggle_shuffle();
        }
        let rows = self.s.songs.get_untracked();
        if rows.is_empty() {
            return;
        }
        let items: Vec<QueueItem> = rows.iter().map(QueueItem::from).collect();
        self.queue.set_from_list(items, 0);
        // With shuffle on, skip picks uniformly from the unplayed rows.
        if let Some(item) = self.queue.skip() {
            self.request(item);
        }
    }

    pub fn toggle_radio(&mut self) {
        self.s.radio.update(|r| *r = !*r);
    }

    /// The Qt shell's `request_playback`: gate first, then fetch the stream
    /// ticket on a worker. Stale workers lose to the newest token.
    fn request(&mut self, item: QueueItem) {
        if self.offline {
            self.s
                .error
                .set("Offline mode: playback needs your sign-in.".into());
            return;
        }
        if let Err(error) = crate::playback::check_playback_gate(&self.gate) {
            self.block(&item.title, &item.artist, error);
            return;
        }
        if item.video_id.trim().is_empty() {
            self.block(&item.title, &item.artist, PlaybackError::NoTrack);
            return;
        }
        self.token = self.token.wrapping_add(1);
        let token = self.token;
        self.audio.stop();
        self.pending = Some(Pending {
            token,
            title: item.title.clone(),
            artist: item.artist.clone(),
            row_duration: item.duration_secs,
        });
        batch(|| {
            self.s.video_id.set(item.video_id.clone());
            self.s.title.set(item.title.clone());
            self.s.artist.set(item.artist.clone());
            self.s.cover_url.set(item.thumbnail_url.clone());
            self.s.position.set(0);
            self.s.duration.set(item.duration_secs);
            self.s.playing.set(false);
            self.s.state.set(PlaybackState::Loading);
            self.s.error.set(String::new());
        });
        self.refresh_queue_view();

        let gate = self.gate.clone();
        let need_refill =
            self.s.radio.get_untracked() || (self.autoplay && self.queue.next_up().is_none());
        let vid = item.video_id.clone();
        let inbox = Arc::clone(&self.inbox);
        let wake = self.waker();
        let spawned = std::thread::Builder::new()
            .name("playback-load".into())
            .spawn(move || {
                let outcome = (|| {
                    let (_session, yt) =
                        match crate::auth::Session::restore(&crate::auth::KeyringStore) {
                            Ok(Some(pair)) => pair,
                            _ => return (Err(PlaybackError::LoggedOut), Vec::new()),
                        };
                    let Some(runtime) = current_thread_runtime() else {
                        return (Err(PlaybackError::Transport), Vec::new());
                    };
                    let source = crate::playback::LiveUrlSource::new(&yt, &gate);
                    let ticket = runtime.block_on(source.fetch_url(&vid));
                    let refill = if ticket.is_ok() && need_refill {
                        runtime
                            .block_on(
                                source.refill_tracks(&vid, crate::playback::player::REFILL_LIMIT),
                            )
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    (ticket, refill)
                })();
                if let Ok(mut slot) = inbox.playback.lock() {
                    slot.push(PlaybackLoad {
                        token,
                        ticket: outcome.0,
                        refill: outcome.1,
                    });
                }
                if let Some(w) = wake {
                    w.wake();
                }
            });
        if spawned.is_err() {
            self.pending = None;
            self.block(&item.title, &item.artist, PlaybackError::Transport);
        }
        self.update_ticking();
    }

    /// The Qt shell's `poll_playback`, run when the worker has reported.
    fn finish_playback(&mut self, load: PlaybackLoad) {
        let Some(pending) = self.pending.take_if(|p| p.token == load.token) else {
            return;
        };
        let ticket = match load.ticket {
            Ok(ticket) => ticket,
            Err(error) => {
                self.block(&pending.title, &pending.artist, error);
                return;
            }
        };
        // A gate change while the worker ran must still fail closed.
        if let Err(error) = crate::playback::check_playback_gate(&self.gate) {
            self.block(&pending.title, &pending.artist, error);
            return;
        }
        if let Err(error) = self.audio.play_stream(&ticket) {
            self.block(&pending.title, &pending.artist, error);
            return;
        }
        let duration = ticket.duration_secs().unwrap_or(pending.row_duration);
        self.queue.refill(load.refill);
        batch(|| {
            if duration > 0 {
                self.s.duration.set(duration);
            }
            self.s.position.set(self.audio.position_secs());
            self.s.playing.set(true);
            self.s.state.set(PlaybackState::Playing);
        });
        self.refresh_queue_view();
        self.prefetch_next();
    }

    /// Fetch the next row's ticket in the background so Next starts at once.
    fn prefetch_next(&self) {
        let Some(next) = self.queue.next_up().map(|i| i.video_id.clone()) else {
            return;
        };
        if next.is_empty() || crate::playback::cached_ticket(&next).is_some() {
            return;
        }
        let gate = self.gate.clone();
        let _ = std::thread::Builder::new()
            .name("prefetch".into())
            .spawn(move || {
                let Ok(Some((_session, yt))) =
                    crate::auth::Session::restore(&crate::auth::KeyringStore)
                else {
                    return;
                };
                let Some(runtime) = current_thread_runtime() else {
                    return;
                };
                let source = crate::playback::LiveUrlSource::new(&yt, &gate);
                let _ = runtime.block_on(source.fetch_url(&next));
            });
    }

    fn block(&mut self, title: &str, artist: &str, error: PlaybackError) {
        let upgrade = matches!(
            error,
            PlaybackError::LoggedOut | PlaybackError::UpgradeRequired
        );
        self.audio.stop();
        batch(|| {
            self.s.title.set(title.to_string());
            self.s.artist.set(artist.to_string());
            self.s.playing.set(false);
            self.s.position.set(0);
            self.s.state.set(if upgrade {
                PlaybackState::UpgradeRequired
            } else {
                PlaybackState::Error
            });
            self.s.error.set(if upgrade {
                crate::legal::upgrade_message()
            } else {
                error_message(error)
            });
        });
        self.update_ticking();
    }

    pub fn toggle_play(&mut self) {
        match self.s.state.get_untracked() {
            PlaybackState::Loading => {}
            PlaybackState::Playing => {
                let playing = !self.s.playing.get_untracked();
                if playing {
                    self.audio.resume();
                } else {
                    self.audio.pause();
                }
                self.s.playing.set(playing);
            }
            _ => {
                let item = self.queue.current().cloned().or_else(|| self.queue.prev());
                if let Some(item) = item {
                    self.request(item);
                }
            }
        }
        self.update_ticking();
    }

    pub fn next(&mut self) {
        let item = self.queue.skip();
        self.play_or_stop(item);
    }

    /// Past the first 3 s restart the song; otherwise step back.
    pub fn prev(&mut self) {
        if self.s.position.get_untracked() > 3 {
            self.seek(0);
            return;
        }
        match self.queue.prev() {
            Some(item) => self.request(item),
            None => self.seek(0),
        }
    }

    pub fn toggle_shuffle(&mut self) {
        let on = !self.s.shuffle.get_untracked();
        self.queue.set_shuffle(on);
        self.s.shuffle.set(on);
        self.refresh_queue_view();
    }

    pub fn cycle_loop(&mut self) {
        self.s.loop_mode.set(self.queue.cycle_loop().as_str());
    }

    /// Seek to `fraction` (0..1) of the song.
    pub fn seek_fraction(&mut self, fraction: f64) {
        let duration = self.s.duration.get_untracked();
        self.seek((duration as f64 * fraction.clamp(0.0, 1.0)).round() as u32);
    }

    fn seek(&mut self, secs: u32) {
        if self.s.state.get_untracked() != PlaybackState::Playing {
            return;
        }
        let secs = secs.min(self.s.duration.get_untracked());
        self.audio.seek(secs);
        self.s.position.set(secs);
    }

    fn play_or_stop(&mut self, item: Option<QueueItem>) {
        if let Some(item) = item {
            self.request(item);
            return;
        }
        self.audio.stop();
        batch(|| {
            self.s.position.set(0);
            self.s.playing.set(false);
            self.s.state.set(PlaybackState::Stopped);
        });
        self.refresh_queue_view();
        self.update_ticking();
    }

    fn refresh_queue_view(&mut self) {
        let (title, artist) = self
            .queue
            .next_up()
            .map(|n| (n.title.clone(), n.artist.clone()))
            .unwrap_or_default();
        let pos = (self.queue.position(), self.queue.len());
        batch(|| {
            self.s.next_title.set(title);
            self.s.next_artist.set(artist);
            self.s.queue_pos.set(pos);
        });
    }

    /// Tick once a second only while a song plays or a stream is loading.
    fn update_ticking(&self) {
        let on = self.s.playing.get_untracked() || self.pending.is_some();
        self.ticking.store(on, Ordering::Relaxed);
    }

    // ---- Frame pump ----------------------------------------------------------------------

    /// Move finished background work into signals and advance the position.
    /// Called at the start of every frame.
    pub fn pump(&mut self) {
        let session = self.inbox.session.lock().ok().and_then(|mut s| s.take());
        if let Some(load) = session {
            self.finish_session(load);
        }
        let list = self.inbox.list.lock().ok().and_then(|mut s| s.take());
        if let Some(load) = list {
            self.finish_list(load);
        }
        let loads: Vec<PlaybackLoad> = self
            .inbox
            .playback
            .lock()
            .map(|mut v| std::mem::take(&mut *v))
            .unwrap_or_default();
        for load in loads {
            self.finish_playback(load);
        }
        if let Some(started) = self.simulated {
            let pos = (started.elapsed().as_secs()
                % u64::from(self.s.duration.get_untracked().max(1))) as u32;
            if pos != self.s.position.get_untracked() {
                self.s.position.set(pos);
            }
        } else if self.s.playing.get_untracked() {
            if self.audio.is_finished() {
                let item = self.queue.advance();
                self.play_or_stop(item);
            } else {
                let duration = self.s.duration.get_untracked();
                let measured = self.audio.position_secs();
                let pos = if duration > 0 {
                    measured.min(duration)
                } else {
                    measured
                };
                if pos != self.s.position.get_untracked() {
                    self.s.position.set(pos);
                }
            }
        }
        self.update_ticking();
    }
}
