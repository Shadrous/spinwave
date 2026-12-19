//! Signing in and out, and the Premium gate.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

use super::{now_secs, runtime, worker, Controller, Done};
use crate::auth::{KeyringStore, Session};
use crate::premium_gate::{GateStatus, Playability, PremiumGate, PremiumSignals, ProbeReport};
use crate::state::SignIn;

/// How long a saved gate result may stand in for the launch probe (the Qt
/// shell's `SESSION_CACHE_MAX_AGE_SECS`).
const SAVED_SESSION_MAX_AGE_SECS: u64 = 3 * 24 * 3600;

/// What a session check found.
pub(super) enum Load {
    Failed(String),
    NotSignedIn,
    Probed(Probe),
}

pub(super) struct Probe {
    logged_in: bool,
    name: String,
    /// The live gate check; `None` when it couldn't run.
    report: Option<ProbeReport>,
}

/// The Qt shell's `run_probe`: live gate probe plus the account name.
fn probe(session: &Session, yt: &ytmusicapi::YTMusic) -> Probe {
    let mut probe = Probe {
        logged_in: session.is_logged_in(),
        name: session.account_name().unwrap_or("").to_string(),
        report: None,
    };
    let Some(runtime) = runtime() else {
        return probe;
    };
    probe.report = Some(runtime.block_on(crate::auth::probe_report(
        yt,
        crate::premium_gate::PROBE_VIDEO_ID,
    )));
    let live_name = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(10), crate::auth::fetch_account_name(yt)).await
    });
    if let Ok(Some(name)) = live_name {
        if !name.trim().is_empty() {
            probe.name = name;
        }
    }
    probe
}

/// The last gate result and account name, if recent and well-formed.
fn saved_session() -> Option<(String, String)> {
    let saved = crate::disk_cache::read("session")?;
    let at = saved.get("saved")?.as_u64()?;
    let gate = saved.get("gate")?.as_str()?;
    let name = saved.get("name").and_then(|n| n.as_str()).unwrap_or("");
    (now_secs().saturating_sub(at) <= SAVED_SESSION_MAX_AGE_SECS
        && matches!(gate, "premium" | "upgradeRequired"))
    .then(|| (gate.to_string(), name.to_string()))
}

impl Controller {
    /// Apply the saved gate result at once, then recheck it on a worker.
    pub(super) fn restore_session(&mut self) {
        if let Some((gate, name)) = saved_session() {
            self.gate = crate::ytmusic::gate_from_status_str(&gate);
            self.apply_session(true, name);
            self.rechecking = true;
            self.load_home();
            self.load_liked();
        } else {
            self.s.account.set("Connecting…".into());
        }
        let gen = self.account_gen;
        worker("session-restore", &self.post, move |post| {
            let load = match Session::restore(&KeyringStore) {
                Err(e) => Load::Failed(format!("session restore failed: {e}")),
                Ok(None) => Load::NotSignedIn,
                Ok(Some((session, yt))) => Load::Probed(probe(&session, &yt)),
            };
            post.send(Done::Session(gen, load));
        });
    }

    fn apply_session(&mut self, logged_in: bool, name: String) {
        let status = if logged_in {
            self.gate.status()
        } else {
            self.gate = PremiumGate::new_logged_out();
            GateStatus::LoggedOut
        };
        self.gate_status = match status {
            GateStatus::LoggedOut => "loggedOut",
            GateStatus::Premium => "premium",
            GateStatus::UpgradeRequired => "upgradeRequired",
        };
        self.account_name = if logged_in { name } else { String::new() };
        let shown = match (logged_in, self.account_name.trim()) {
            (false, _) => "Not signed in",
            (true, "") => "Signed in",
            (true, name) => name,
        };
        self.s.account.set(shown.to_string());
        self.s.account_status.set(
            match status {
                GateStatus::LoggedOut => "Sign in to sync your library and play songs.",
                GateStatus::Premium => "YouTube Music Premium, playback enabled",
                GateStatus::UpgradeRequired => "Playback locked: Premium could not be verified",
            }
            .to_string(),
        );
        self.s.logged_in.set(logged_in);
        self.s.premium.set(status == GateStatus::Premium);
    }

    /// Fold the live probe into the gate, fail-closed when it couldn't run.
    fn apply_probe(&mut self, probe: Probe) {
        let unknown = || PremiumSignals {
            logged_in: true,
            home_ok: false,
            premium_badge: None,
            explore_top_songs: None,
            ads_absent: None,
            topbar_premium: None,
            hires_audio: None,
            playability: Playability::Unknown,
        };
        let signals = probe
            .report
            .as_ref()
            .map_or_else(unknown, |r| PremiumSignals {
                logged_in: r.logged_in,
                home_ok: r.home_ok,
                premium_badge: r.premium_badge,
                explore_top_songs: r.explore_top_songs,
                ads_absent: r.ads_absent,
                topbar_premium: r.topbar_premium,
                hires_audio: r.hires_audio,
                playability: r.playability,
            });
        self.gate.apply(&signals, SystemTime::now());
        if let Some(report) = &probe.report {
            eprintln!("session: {}", report.render());
        }
        let logged_in = probe.report.is_none_or(|r| probe.logged_in && r.logged_in);
        self.apply_session(logged_in, probe.name);
    }

    pub(super) fn finish_session(&mut self, load: Load) {
        let rechecking = std::mem::take(&mut self.rechecking);
        let before = self.gate_status;
        match load {
            Load::Failed(message) => {
                eprintln!("{message}");
                self.apply_session(false, String::new());
                if self.s.sign_in.get_untracked() != SignIn::Idle {
                    self.s.sign_in.set(SignIn::Failed(message));
                }
            }
            Load::NotSignedIn => self.apply_session(false, String::new()),
            Load::Probed(probe) => self.apply_probe(probe),
        }
        self.save_session();
        let logged_in = self.s.logged_in.get_untracked();
        match self.s.sign_in.get_untracked() {
            SignIn::Finishing if logged_in => {
                self.s.sign_in.set(SignIn::Idle);
                self.s.sign_in_open.set(false);
                self.s.cookie_open.set(false);
                self.toast("Signed in");
            }
            SignIn::Finishing => self.s.sign_in.set(SignIn::Failed(
                "YouTube did not accept this session. Make sure you are signed in at \
                 music.youtube.com, then try again."
                    .into(),
            )),
            _ => {}
        }
        // A recheck that agrees with the saved result changes nothing.
        if !rechecking || before != self.gate_status {
            self.load_home();
            self.load_liked();
            self.reload_library();
        }
    }

    fn save_session(&self) {
        if self.s.logged_in.get_untracked() {
            crate::disk_cache::write(
                "session",
                &serde_json::json!({
                    "gate": self.gate_status,
                    "name": self.account_name,
                    "saved": now_secs(),
                }),
            );
        } else {
            crate::disk_cache::remove("session");
        }
    }

    /// Open the sign-in window: a separate helper process, so this app never
    /// loads a web view. It prints the cookie header once and exits.
    pub fn sign_in(&mut self) {
        self.cancel_sign_in();
        self.s.sign_in_open.set(true);
        let child = std::env::current_exe().and_then(|exe| {
            Command::new(exe.with_file_name("spinwave-sign-in"))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()
        });
        let Ok(mut child) = child else {
            self.s.sign_in.set(SignIn::Failed(
                "The sign-in window could not open. Use a cookie instead.".into(),
            ));
            return;
        };
        let stdout = child.stdout.take();
        self.sign_in_window = Some(child);
        self.s.sign_in.set(SignIn::Waiting);
        worker("sign-in-window", &self.post, move |post| {
            let mut header = String::new();
            if let Some(mut out) = stdout {
                let _ = out.read_to_string(&mut header);
            }
            let header = header.trim().to_string();
            post.send(Done::SignInWindow((!header.is_empty()).then_some(header)));
        });
    }

    pub(super) fn finish_sign_in_window(&mut self, header: Option<String>) {
        // Cancelled, or already replaced by a newer window.
        let Some(mut child) = self.sign_in_window.take() else {
            return;
        };
        let _ = child.wait();
        match header {
            Some(header) => self.sign_in_with_cookie(header),
            None => self.s.sign_in.set(SignIn::Failed(
                "The sign-in window closed before signing in finished.".into(),
            )),
        }
    }

    pub fn cancel_sign_in(&mut self) {
        if let Some(mut child) = self.sign_in_window.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.s.sign_in.set(SignIn::Idle);
    }

    /// Check a browser cookie header with YouTube Music and keep it in the
    /// keychain.
    pub fn sign_in_with_cookie(&mut self, header: String) {
        self.forget_account();
        self.s.sign_in.set(SignIn::Finishing);
        let gen = self.account_gen;
        worker("sign-in", &self.post, move |post| {
            let load = match crate::auth::login_from_cookie_header(&mut KeyringStore, &header) {
                Ok((session, yt)) => Load::Probed(probe(&session, &yt)),
                Err(e) => Load::Failed(format!("Sign-in failed: {e}")),
            };
            post.send(Done::Session(gen, load));
        });
    }

    pub fn sign_out(&mut self) {
        if let Err(e) = Session::logout(&mut KeyringStore) {
            self.toast(format!("Couldn't sign out: {e}"));
            return;
        }
        self.forget_account();
        self.apply_session(false, String::new());
        self.save_session();
        self.load_home();
        self.toast("Signed out");
    }

    /// Drop everything that belongs to the current account and ignore its
    /// workers, so another account never sees it.
    fn forget_account(&mut self) {
        self.account_gen += 1;
        self.rechecking = false;
        crate::ytmusic::home::clear_home_cache();
        crate::ytmusic::search::clear_search_cache();
        crate::ytmusic::library::clear_library_cache();
        self.liked.clear();
        self.rated.clear();
        self.s.liked.set(false);
        self.recent_plays.clear();
        self.clear_lists();
    }
}
