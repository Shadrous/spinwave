//! `SPINWAVE_SELFTEST=1`: drive the real controller through play → search →
//! next with the user's session, logging each step to stderr. It calls the
//! same `Player` methods the buttons and list rows call; it does not click.

use std::time::{Duration, Instant};

use crate::player::Player;

const STEP_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    Home,
    Play,
    Search,
    Next,
    Soak,
    Done,
}

pub struct SelfTest {
    step: Step,
    since: Instant,
    played: String,
}

impl SelfTest {
    pub fn new() -> Self {
        Self {
            step: Step::Home,
            since: Instant::now(),
            played: String::new(),
        }
    }

    fn go(&mut self, step: Step) {
        eprintln!("selftest: -> {step:?}");
        self.step = step;
        self.since = Instant::now();
    }

    /// Advance one step if its condition holds. Call after `Player::pump`.
    pub fn tick(&mut self, p: &mut Player) {
        let s = p.s;
        // The first step may wait on a person answering the keychain prompt.
        let limit = match self.step {
            Step::Home => Duration::from_secs(600),
            _ => STEP_TIMEOUT,
        };
        if self.step != Step::Soak && self.step != Step::Done && self.since.elapsed() > limit {
            eprintln!(
                "selftest: FAIL {:?} timed out (status={:?} error={:?})",
                self.step,
                s.list_status.get_untracked(),
                s.error.get_untracked()
            );
            self.go(Step::Done);
            return;
        }
        match self.step {
            Step::Home => {
                if s.list_title.get_untracked() == "Home"
                    && p.list_settled()
                    && !s.songs.get_untracked().is_empty()
                    && s.account.get_untracked() != "Offline"
                {
                    eprintln!("selftest: home ok, {} rows", s.songs.get_untracked().len());
                    p.mute();
                    p.play_row(0);
                    self.go(Step::Play);
                }
            }
            Step::Play => {
                if s.playing.get_untracked() && s.position.get_untracked() >= 3 {
                    self.played = s.title.get_untracked();
                    eprintln!(
                        "selftest: play ok, {:?} at {}s of {}s",
                        self.played,
                        s.position.get_untracked(),
                        s.duration.get_untracked()
                    );
                    p.search("travis scott");
                    self.go(Step::Search);
                }
            }
            Step::Search => {
                if s.list_title.get_untracked().starts_with("Results") && p.list_settled() {
                    let rows = s.songs.get_untracked();
                    eprintln!(
                        "selftest: search ok, {} rows, first {:?}; still playing={}",
                        rows.len(),
                        rows.first().map(|t| t.title.clone()).unwrap_or_default(),
                        s.playing.get_untracked()
                    );
                    p.next();
                    self.go(Step::Next);
                }
            }
            Step::Next => {
                let title = s.title.get_untracked();
                if title != self.played
                    && s.playing.get_untracked()
                    && s.position.get_untracked() >= 2
                {
                    eprintln!("selftest: next ok, now {title:?}");
                    eprintln!("selftest: soaking 120s while playing");
                    self.go(Step::Soak);
                }
            }
            Step::Soak => {
                if self.since.elapsed() > Duration::from_secs(120) {
                    eprintln!("selftest: soak done, playing={}", s.playing.get_untracked());
                    self.go(Step::Done);
                }
            }
            Step::Done => {}
        }
    }
}
