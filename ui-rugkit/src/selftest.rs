//! `SPINWAVE_SELFTEST=1`: walk the app through its screens with the user's
//! session, muted, logging each step to stderr. It calls the same controller
//! methods the buttons and list rows call; it does not click. It only reads
//! from the account: no likes, no playlist edits.

use std::time::{Duration, Instant};

use crate::controller::Controller;
use crate::state::{CardKind, Screen, Source};

const STEP_TIMEOUT: Duration = Duration::from_secs(45);
/// How long the song keeps playing at the end, for measuring.
const SOAK: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Step {
    Home,
    Play,
    Lyrics,
    Search,
    Next,
    Artist,
    Library,
    Playlist,
    History,
    Ending,
    Change,
    Soak,
    Done,
}

pub struct SelfTest {
    step: Step,
    since: Instant,
    played: String,
    /// When the song was last seen playing before the change.
    ended: Instant,
}

impl SelfTest {
    pub fn new() -> Self {
        Self {
            step: Step::Home,
            since: Instant::now(),
            played: String::new(),
            ended: Instant::now(),
        }
    }

    fn go(&mut self, step: Step, found: &str) {
        eprintln!("selftest: {:?} ok, {found}", self.step);
        self.step = step;
        self.since = Instant::now();
    }

    /// Advance one step if its condition holds. Call after `Controller::pump`.
    pub fn tick(&mut self, app: &mut Controller) {
        let s = app.s;
        let limit = match self.step {
            // May wait on a person answering the keychain prompt.
            Step::Home => Duration::from_secs(600),
            Step::Soak | Step::Done => Duration::MAX,
            _ => STEP_TIMEOUT,
        };
        if self.since.elapsed() > limit {
            eprintln!(
                "selftest: FAIL {:?} timed out (list={:?} playlist={:?} page={:?} error={:?})",
                self.step,
                s.list_status.get_untracked(),
                s.playlist_status.get_untracked(),
                s.page_status.get_untracked(),
                s.error.get_untracked()
            );
            self.step = Step::Done;
            return;
        }
        let songs = s.songs.with_untracked(|rows| rows.len());
        let loaded = !s.list_status.with_untracked(|status| status.ends_with('…'));
        match self.step {
            Step::Home if s.premium.get_untracked() && loaded && songs > 0 => {
                app.play_row(Source::Songs, 0);
                self.go(Step::Play, &format!("{songs} songs"));
            }
            Step::Play if s.playing.get_untracked() && s.position.get_untracked() >= 3 => {
                self.played = s.title.get_untracked();
                app.toggle_lyrics();
                let length = s.duration.get_untracked();
                self.go(Step::Lyrics, &format!("{:?}, {length} s long", self.played));
            }
            Step::Lyrics if s.lyrics_note.with_untracked(|note| !note.ends_with('…')) => {
                let lyrics = s.lyrics.get_untracked();
                let (lines, timed) = (lyrics.lines.len(), lyrics.times.len());
                app.toggle_lyrics();
                app.search("travis scott");
                self.go(Step::Search, &format!("{lines} lines, {timed} timed"));
            }
            Step::Search if loaded && s.cards.with_untracked(|c| !c.is_empty()) => {
                let cards = s.cards.with_untracked(|c| c.len());
                app.next();
                self.go(Step::Next, &format!("{songs} songs, {cards} cards"));
            }
            Step::Next
                if s.playing.get_untracked()
                    && s.position.get_untracked() >= 2
                    && s.title.get_untracked() != self.played =>
            {
                let title = s.title.get_untracked();
                let cards = s.cards.get_untracked();
                if let Some(card) = cards.iter().find(|card| card.kind == CardKind::Artist) {
                    app.open_card(card);
                }
                self.go(Step::Artist, &format!("now {title:?}"));
            }
            Step::Artist => {
                if let Some(page) = s.page.get_untracked() {
                    let top = s.page_songs.with_untracked(|rows| rows.len());
                    app.go(Screen::Library);
                    self.go(
                        Step::Library,
                        &format!(
                            "{:?}, {top} songs, {} shelves",
                            page.title,
                            page.shelves.len()
                        ),
                    );
                }
            }
            Step::Library => {
                let playlists = s.playlists.get_untracked();
                if let Some(first) = playlists.first() {
                    app.open_card(first);
                    self.go(Step::Playlist, &format!("{} playlists", playlists.len()));
                }
            }
            Step::Playlist => {
                let rows = s.playlist_songs.with_untracked(|rows| rows.len());
                if rows > 0 {
                    app.go(Screen::History);
                    self.go(Step::History, &format!("{rows} songs"));
                }
            }
            Step::History => {
                let rows = s.history.with_untracked(|rows| rows.len());
                if rows > 0 {
                    app.go(Screen::Home);
                    self.played = s.title.get_untracked();
                    self.go(Step::Ending, &format!("{rows} songs"));
                }
            }
            // Leave the next song time to load, then play out the last seconds.
            Step::Ending if self.since.elapsed() > Duration::from_secs(10) => {
                let next = s.next_title.get_untracked();
                let length = u64::from(s.duration.get_untracked());
                app.seek(Duration::from_secs(length.saturating_sub(5)));
                self.ended = Instant::now();
                self.go(Step::Change, &format!("next is {next:?}"));
            }
            Step::Change if s.title.get_untracked() == self.played => {
                self.ended = Instant::now();
            }
            Step::Change if app.position_ms() > 0 => {
                let started = Instant::now() - Duration::from_millis(app.position_ms().into());
                let gap = started.saturating_duration_since(self.ended);
                let title = s.title.get_untracked();
                let found = format!("{title:?} heard after {} ms", gap.as_millis());
                self.go(Step::Soak, &format!("{found}; playing for 120 s"));
            }
            Step::Soak if self.since.elapsed() > SOAK => {
                let playing = s.playing.get_untracked();
                self.go(Step::Done, &format!("still playing={playing}"));
            }
            _ => {}
        }
    }
}
