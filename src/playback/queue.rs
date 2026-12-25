//! Playback queue model (P3).
//!
//! Handover notes:
//! - Pure queue logic: current / next-up / upcoming, [`LoopMode`]
//!   off-all-one, shuffle, history-backed prev, and manual [`Queue::skip`]
//!   (dequeues the next-up item once, revealing the following item).
//! - Shuffle is a uniform RNG pick with a play memory: a song that has
//!   played this run is not picked again until every song in the lane has
//!   played. The memory lives in RAM only, so a restart clears it.
//! - Radio/autoplay refill lands here via [`Queue::refill`]: callers feed
//!   `get_watch_playlist` rows and only unseen `video_id`s are appended.
//! - No network, no media bytes, no URLs here — items carry metadata
//!   (`video_id` for InnerTube lookups) only. All covered by offline tests.
//!
//! P4 gaps: persist queue across restarts (library/polish); surface the
//! queue into the QML popup model from the controller snapshot.

use std::collections::hash_map::RandomState;
use std::collections::{HashSet, VecDeque};
use std::hash::{BuildHasher, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

/// One queue entry: metadata only (never a media URL or media bytes).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QueueItem {
    pub video_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_secs: u32,
    /// Cover art URL for the now-playing surfaces (metadata only).
    pub thumbnail_url: String,
    /// Artist / album page ids (empty when unknown).
    pub artist_id: String,
    pub album_id: String,
    /// The row's id in the playlist it was queued from (owned playlists
    /// only); what removing it from that playlist needs.
    pub set_video_id: String,
}

impl QueueItem {
    /// Minimal constructor for tests / controller plumbing.
    pub fn new(
        video_id: impl Into<String>,
        title: impl Into<String>,
        artist: impl Into<String>,
    ) -> Self {
        Self {
            video_id: video_id.into(),
            title: title.into(),
            artist: artist.into(),
            ..Self::default()
        }
    }

    /// Build from a `ytmusic-rs`-shaped JSON dict. Returns `None` when there
    /// is no `videoId` (fail-safe: unplayable rows never enter the queue).
    pub fn from_json(v: &serde_json::Value) -> Option<Self> {
        let video_id = v
            .get("videoId")
            .or_else(|| v.get("video_id"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        if video_id.is_empty() {
            return None;
        }
        let artist = v
            .get("artist")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                v.get("artists")
                    .and_then(|x| x.as_array())
                    .and_then(|xs| xs.first())
                    .and_then(|a| {
                        a.get("name").and_then(serde_json::Value::as_str)
                    })
                    .map(str::to_string)
            })
            .unwrap_or_default();
        let duration_secs = v
            .get("durationSeconds")
            .and_then(serde_json::Value::as_u64)
            .map(|s| s.min(u64::from(u32::MAX)) as u32)
            .or_else(|| {
                v.get("duration")
                    .or_else(|| v.get("length"))
                    .and_then(serde_json::Value::as_str)
                    .map(parse_duration_label)
            })
            .unwrap_or(0);
        Some(Self {
            video_id: video_id.to_string(),
            title: v
                .get("title")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string(),
            artist,
            // Our own rows carry a plain string (ytmusic dicts nest it).
            album: v
                .get("album")
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string(),
            duration_secs,
            thumbnail_url: crate::models::thumbnail_url_from_json(v),
            artist_id: crate::models::artist_id_from_json(v),
            album_id: crate::models::album_id_from_json(v),
            set_video_id: v
                .get("setVideoId")
                .or_else(|| v.get("set_video_id"))
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default()
                .to_string(),
        })
    }
}

impl From<&crate::models::Track> for QueueItem {
    fn from(t: &crate::models::Track) -> Self {
        Self {
            video_id: t.video_id.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            duration_secs: parse_duration_label(&t.duration),
            thumbnail_url: t.thumbnail_url.clone(),
            artist_id: t.artist_id.clone(),
            album_id: t.album_id.clone(),
            set_video_id: t.set_video_id.clone(),
        }
    }
}

/// Rows a list model handed over for the next queue (see
/// [`stage_rows`]): the model copies its rows here and Backend takes them,
/// so playing from a 5,000-row playlist never serializes it to JSON.
static STAGED: std::sync::Mutex<Vec<QueueItem>> = std::sync::Mutex::new(Vec::new());

/// Replace the staged rows (a list model's `stageQueue`).
pub fn stage_rows(items: Vec<QueueItem>) {
    if let Ok(mut staged) = STAGED.lock() {
        *staged = items;
    }
}

/// Take the staged rows, leaving none behind.
pub fn take_staged() -> Vec<QueueItem> {
    STAGED
        .lock()
        .map(|mut s| std::mem::take(&mut *s))
        .unwrap_or_default()
}

/// Parse `m:ss` / `h:mm:ss` labels into seconds. Garbage becomes 0
/// (fail-safe: unknown length never blocks the queue). Pure, unit-tested.
pub fn parse_duration_label(s: &str) -> u32 {
    let s = s.trim();
    if s.is_empty() {
        return 0;
    }
    let mut total: u32 = 0;
    for part in s.split(':') {
        let n: u32 = match part.trim().parse() {
            Ok(n) => n,
            Err(_) => return 0,
        };
        total = total.saturating_mul(60).saturating_add(n);
    }
    total
}

/// Loop mode. QML strings are `"off" | "all" | "one"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoopMode {
    #[default]
    Off,
    All,
    One,
}

impl LoopMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::All => "all",
            Self::One => "one",
        }
    }

    /// Inverse of [`LoopMode::as_str`].
    pub fn from_label(label: &str) -> Option<Self> {
        [Self::Off, Self::All, Self::One].into_iter().find(|m| m.as_str() == label)
    }

    /// Next mode: off -> all -> one -> off.
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
}

/// Playback queue: current track, upcoming lane, play history, shuffle and
/// loop state. Pure and fully unit-testable offline.
pub struct Queue {
    current: Option<QueueItem>,
    upcoming: VecDeque<QueueItem>,
    history: Vec<QueueItem>,
    shuffle: bool,
    loop_mode: LoopMode,
    rng: u64,
    /// Video ids played since launch or since the last full shuffle cycle.
    /// Never saved: a restart starts a fresh cycle.
    played: HashSet<String>,
    /// The song shuffle chose to play next, while it's at the front of the
    /// upcoming lane.
    picked: Option<String>,
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

impl Queue {
    pub fn new() -> Self {
        Self {
            current: None,
            upcoming: VecDeque::new(),
            history: Vec::new(),
            shuffle: false,
            loop_mode: LoopMode::Off,
            rng: random_seed(),
            played: HashSet::new(),
            picked: None,
        }
    }

    /// Currently playing item, if any.
    pub fn current(&self) -> Option<&QueueItem> {
        self.current.as_ref()
    }

    /// Currently playing item, mutable (e.g. forget its playlist id once
    /// it's removed from that playlist).
    pub fn current_mut(&mut self) -> Option<&mut QueueItem> {
        self.current.as_mut()
    }

    /// With shuffle on, choose the next song now rather than when it's due, so
    /// that it can be shown and loaded ahead. Keeps an earlier choice.
    pub fn pick_next(&mut self) {
        let Some(front) = self.upcoming.front() else { return };
        if !self.shuffle || self.picked.as_ref() == Some(&front.video_id) {
            return;
        }
        let current = self.current.as_ref().map(|c| c.video_id.clone());
        self.shuffle_to_front(current.as_deref());
        self.picked = self.upcoming.front().map(|item| item.video_id.clone());
    }

    /// The item Next would play; with shuffle on, after a
    /// [`Queue::pick_next`].
    pub fn next_up(&self) -> Option<&QueueItem> {
        self.upcoming.front()
    }

    /// Upcoming lane (cloned preview for snapshots).
    #[cfg(test)]
    pub fn upcoming_list(&self) -> Vec<QueueItem> {
        self.upcoming.iter().cloned().collect()
    }

    /// The first `n` upcoming rows, borrowed (Up next shows a page, and a
    /// whole-playlist lane can be thousands long).
    pub fn upcoming_head(&self, n: usize) -> impl Iterator<Item = &QueueItem> {
        self.upcoming.iter().take(n)
    }

    /// Replace the queue with `items`, making `index` current. Duplicate
    /// video ids are dropped, history is the rows before the pick, and the
    /// upcoming lane is the rows after it — the list the user clicked is the
    /// queue (no radio inference).
    pub fn set_from_list(&mut self, items: Vec<QueueItem>, index: usize) {
        let Some(chosen) = items.get(index).cloned() else {
            self.clear();
            return;
        };
        let mut seen = std::collections::HashSet::new();
        let mut unique: Vec<QueueItem> = Vec::new();
        for item in items {
            if item.video_id.is_empty() || !seen.insert(item.video_id.clone()) {
                continue;
            }
            unique.push(item);
        }
        let pos = unique
            .iter()
            .position(|item| item.video_id == chosen.video_id)
            .unwrap_or(0);
        self.picked = None;
        self.upcoming = unique.split_off(pos + 1).into();
        let current = unique.pop();
        self.history = unique;
        if let Some(cur) = &current {
            self.played.insert(cur.video_id.clone());
        }
        self.current = current;
        if self.shuffle {
            self.fold_unplayed_history();
        }
    }

    /// Remove `video_id` from the upcoming lane and return it (queue popup
    /// row tap). No current/history change.
    pub fn take_upcoming(&mut self, video_id: &str) -> Option<QueueItem> {
        let index = self
            .upcoming
            .iter()
            .position(|item| item.video_id == video_id)?;
        self.upcoming.remove(index)
    }

    /// Put `item` at `index` in the upcoming lane (clamped; `0` plays it
    /// next, `usize::MAX` appends). A song already upcoming moves instead
    /// of appearing twice. Returns where it landed.
    pub fn insert_upcoming(&mut self, item: QueueItem, index: usize) -> usize {
        let mut index = index;
        if let Some(old) = self.upcoming.iter().position(|q| q.video_id == item.video_id) {
            self.upcoming.remove(old);
            if old < index {
                index -= 1;
            }
        }
        let index = index.min(self.upcoming.len());
        if index == 0 {
            // Asked for by name: shuffle doesn't get to choose another.
            self.picked = Some(item.video_id.clone());
        }
        self.upcoming.insert(index, item);
        index
    }

    /// Move the upcoming row at `from` so it sits at `to` (both clamped).
    /// `to` counts positions in the lane as it is before the move, so
    /// dropping on the gap below a row lands right after it.
    pub fn move_upcoming(&mut self, from: usize, to: usize) -> bool {
        let Some(item) = self.upcoming.get(from).cloned() else {
            return false;
        };
        self.insert_upcoming(item, to);
        true
    }

    /// Metadata-only JSON for one queue row (no URLs/secrets). Used to fill
    /// the queue popup's model.
    pub fn to_json(item: &QueueItem) -> serde_json::Value {
        serde_json::json!({
            "video_id": item.video_id,
            "title": item.title,
            "artist": item.artist,
            "album": item.album,
            // Unknown length (0) stays blank like other rows, not "0:00".
            "duration": if item.duration_secs > 0 {
                crate::models::format_duration_secs(item.duration_secs)
            } else {
                String::new()
            },
            "thumbnail_url": item.thumbnail_url,
            "artist_id": item.artist_id,
            "album_id": item.album_id,
            "set_video_id": item.set_video_id,
        })
    }

    /// Play order as one list (history, current, upcoming) plus the current
    /// index, for saving; [`Queue::set_from_list`] restores it.
    pub fn snapshot(&self) -> Option<(Vec<QueueItem>, usize)> {
        let current = self.current.clone()?;
        let mut items = self.history.clone();
        let index = items.len();
        items.push(current);
        items.extend(self.upcoming.iter().cloned());
        Some((items, index))
    }

    /// Current + upcoming count (for the `queueCount` QML prop).
    pub fn len(&self) -> usize {
        usize::from(self.current.is_some()) + self.upcoming.len()
    }

    /// 1-based position of the current item in play order (0 = nothing
    /// current). Total tracks = `position() - 1 + len()`.
    pub fn position(&self) -> usize {
        if self.current.is_some() { self.history.len() + 1 } else { 0 }
    }

    /// Turning shuffle on also moves rows that were queued before the
    /// current one but never played into the lane, so the random pick
    /// covers the whole list.
    pub fn set_shuffle(&mut self, shuffle: bool) {
        self.picked = None;
        self.shuffle = shuffle;
        if shuffle {
            self.fold_unplayed_history();
        }
    }

    pub fn set_loop_mode(&mut self, mode: LoopMode) {
        self.loop_mode = mode;
    }

    pub fn cycle_loop(&mut self) -> LoopMode {
        self.loop_mode = self.loop_mode.cycle();
        self.loop_mode
    }

    #[cfg(test)]
    /// Append one item to the upcoming lane.
    pub fn enqueue(&mut self, item: QueueItem) {
        self.upcoming.push_back(item);
    }

    /// Make `item` current, pushing the previous current into history.
    pub fn set_current(&mut self, item: QueueItem) {
        if let Some(cur) = self.current.take() {
            self.history.push(cur);
        }
        self.played.insert(item.video_id.clone());
        self.current = Some(item);
    }

    /// Advance to the next track:
    /// - `One` replays the current item (or starts the lane when empty).
    /// - otherwise the next upcoming item plays (random pick when shuffle
    ///   is on); the old current moves into history.
    /// - exhausted lane + `All` restarts from the beginning (history order);
    ///   exhausted lane + `Off` clears current and returns `None`.
    pub fn advance(&mut self) -> Option<QueueItem> {
        if self.loop_mode == LoopMode::One && self.current.is_some() {
            return self.current.clone();
        }
        self.skip()
    }

    /// Manual Next: like [`Queue::advance`] but never replays under `One`
    /// (the user asked for a different track).
    pub fn skip(&mut self) -> Option<QueueItem> {
        self.pick_next();
        if self.upcoming.is_empty() {
            if self.loop_mode == LoopMode::All
                && (!self.history.is_empty() || self.current.is_some())
            {
                let just_played = self.current.as_ref().map(|c| c.video_id.clone());
                self.restart_all();
                if self.shuffle {
                    self.shuffle_to_front(just_played.as_deref());
                }
            } else {
                if let Some(cur) = self.current.take() {
                    self.history.push(cur);
                }
                return None;
            }
        }
        self.picked = None;
        let item = self.upcoming.pop_front()?;
        if let Some(cur) = self.current.take() {
            self.history.push(cur);
        }
        self.played.insert(item.video_id.clone());
        self.current = Some(item.clone());
        Some(item)
    }

    /// Previous track: restore the most recent history item, parking the
    /// current item at the front of the upcoming lane. `None` when history
    /// is empty (caller restarts the current track instead).
    pub fn prev(&mut self) -> Option<QueueItem> {
        let prev = self.history.pop()?;
        if let Some(cur) = self.current.take() {
            self.upcoming.push_front(cur);
        }
        self.current = Some(prev.clone());
        Some(prev)
    }

    /// Radio/autoplay refill: append `tracks`, skipping `video_id`s already
    /// in current / history / upcoming. Returns the number added.
    pub fn refill(&mut self, tracks: Vec<QueueItem>) -> usize {
        let mut added = 0;
        for t in tracks {
            if t.video_id.is_empty() || self.contains(&t.video_id) {
                continue;
            }
            self.upcoming.push_back(t);
            added += 1;
        }
        added
    }

    /// Drop everything (stop state).
    pub fn clear(&mut self) {
        self.current = None;
        self.upcoming.clear();
        self.history.clear();
    }

    fn contains(&self, video_id: &str) -> bool {
        self.current
            .as_ref()
            .is_some_and(|c| c.video_id == video_id)
            || self.history.iter().any(|h| h.video_id == video_id)
            || self.upcoming.iter().any(|u| u.video_id == video_id)
    }

    /// Loop-all restart: history (+ current) back into the upcoming lane in
    /// original play order.
    fn restart_all(&mut self) {
        let mut items = std::mem::take(&mut self.history);
        if let Some(cur) = self.current.take() {
            items.push(cur);
        }
        self.upcoming = items.into();
    }

    /// Shuffle pick: choose uniformly among lane rows that haven't played
    /// yet and rotate the lane so it's at the front (the rows after it come
    /// next if shuffle is turned off). When every row has played, the cycle
    /// is done: forget it and pick from the whole lane, avoiding the song
    /// that just ended when there's any other choice.
    fn shuffle_to_front(&mut self, just_played: Option<&str>) {
        self.fold_unplayed_history();
        let mut pool: Vec<usize> = (0..self.upcoming.len())
            .filter(|&i| !self.played.contains(&self.upcoming[i].video_id))
            .collect();
        if pool.is_empty() {
            self.played.clear();
            pool = (0..self.upcoming.len())
                .filter(|&i| Some(self.upcoming[i].video_id.as_str()) != just_played)
                .collect();
        }
        if pool.is_empty() {
            return; // single-song lane
        }
        let i = pool[self.rand_below(pool.len())];
        self.upcoming.rotate_left(i);
    }

    /// Move never-played history rows (the rows above the one the user
    /// clicked) to the end of the lane, keeping their order.
    fn fold_unplayed_history(&mut self) {
        if self
            .history
            .iter()
            .all(|h| self.played.contains(&h.video_id))
        {
            return;
        }
        let (played, unplayed): (Vec<_>, Vec<_>) = std::mem::take(&mut self.history)
            .into_iter()
            .partition(|h| self.played.contains(&h.video_id));
        self.history = played;
        self.upcoming.extend(unplayed);
    }

    /// Uniform integer in `0..n` from xorshift64* (Lemire's multiply-shift,
    /// no modulo bias).
    fn rand_below(&mut self, n: usize) -> usize {
        debug_assert!(n > 0);
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        let r = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        ((u128::from(r) * n as u128) >> 64) as usize
    }
}

/// Non-zero RNG seed from the OS-random hasher keys mixed with the clock.
fn random_seed() -> u64 {
    let mut h = RandomState::new().build_hasher();
    if let Ok(d) = SystemTime::now().duration_since(UNIX_EPOCH) {
        h.write_u128(d.as_nanos());
    }
    h.finish() | 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str) -> QueueItem {
        QueueItem::new(id, format!("title-{id}"), format!("artist-{id}"))
    }

    fn queued(ids: &[&str]) -> Queue {
        let mut q = Queue::new();
        for id in ids {
            q.enqueue(item(id));
        }
        q
    }

    fn lane(q: &Queue) -> Vec<String> {
        q.upcoming_list().into_iter().map(|t| t.video_id).collect()
    }

    #[test]
    fn insert_upcoming_places_and_dedupes() {
        let mut q = queued(&["a", "b", "c"]);
        assert_eq!(q.insert_upcoming(item("x"), 0), 0);
        assert_eq!(lane(&q), ["x", "a", "b", "c"]);
        q.insert_upcoming(item("y"), usize::MAX);
        assert_eq!(lane(&q), ["x", "a", "b", "c", "y"]);
        // Re-adding an upcoming song moves it (gap after "b" = index 3).
        q.insert_upcoming(item("a"), 3);
        assert_eq!(lane(&q), ["x", "b", "a", "c", "y"]);
    }

    #[test]
    fn move_upcoming_drops_into_gaps() {
        let mut q = queued(&["a", "b", "c", "d"]);
        // Drag "a" to the gap after "c".
        assert!(q.move_upcoming(0, 3));
        assert_eq!(lane(&q), ["b", "c", "a", "d"]);
        // Drag "d" to the top.
        assert!(q.move_upcoming(3, 0));
        assert_eq!(lane(&q), ["d", "b", "c", "a"]);
        assert!(!q.move_upcoming(9, 0));
    }

    #[test]
    fn row_json_leaves_unknown_duration_blank() {
        let mut known = item("a");
        known.duration_secs = 204;
        assert_eq!(Queue::to_json(&known)["duration"], "3:24");
        assert_eq!(Queue::to_json(&item("b"))["duration"], "");
    }

    #[test]
    fn advance_plays_in_order() {
        let mut q = queued(&["a", "b", "c"]);
        assert_eq!(q.advance().as_ref().map(|t| t.video_id.as_str()), Some("a"));
        assert_eq!(q.advance().as_ref().map(|t| t.video_id.as_str()), Some("b"));
        assert_eq!(q.current().map(|t| t.video_id.as_str()), Some("b"));
        assert_eq!(q.next_up().map(|t| t.video_id.as_str()), Some("c"));
        assert_eq!(q.len(), 2, "current + one upcoming");
    }

    #[test]
    fn loop_off_ends_queue() {
        let mut q = queued(&["a"]);
        assert!(q.advance().is_some());
        assert!(q.advance().is_none(), "exhausted lane ends");
        assert!(q.current().is_none());
        assert_eq!(q.position(), 0);
    }

    #[test]
    fn loop_all_restarts_from_beginning() {
        let mut q = queued(&["a", "b"]);
        q.set_loop_mode(LoopMode::All);
        assert_eq!(q.advance().unwrap().video_id, "a");
        assert_eq!(q.advance().unwrap().video_id, "b");
        // Lane exhausted -> restart from the beginning.
        assert_eq!(q.advance().unwrap().video_id, "a");
        assert_eq!(q.current().unwrap().video_id, "a");
    }

    #[test]
    fn loop_one_replays_current() {
        let mut q = queued(&["a", "b"]);
        q.set_loop_mode(LoopMode::One);
        assert_eq!(q.advance().unwrap().video_id, "a");
        assert_eq!(q.advance().unwrap().video_id, "a", "one replays");
        assert_eq!(q.advance().unwrap().video_id, "a");
        assert_eq!(q.next_up().unwrap().video_id, "b", "lane untouched");
        assert_eq!(q.skip().unwrap().video_id, "b", "manual next leaves one-loop");
    }

    #[test]
    fn loop_mode_cycles_off_all_one() {
        assert_eq!(LoopMode::Off.cycle(), LoopMode::All);
        assert_eq!(LoopMode::All.cycle(), LoopMode::One);
        assert_eq!(LoopMode::One.cycle(), LoopMode::Off);
    }

    #[test]
    fn shuffle_preserves_set() {
        let mut q = queued(&["a", "b", "c", "d", "e"]);
        q.set_shuffle(true);
        let mut played = Vec::new();
        while let Some(t) = q.advance() {
            played.push(t.video_id.clone());
        }
        played.sort_unstable();
        assert_eq!(played, vec!["a", "b", "c", "d", "e"]);
    }

    #[test]
    fn shuffle_off_continues_after_the_shuffled_pick() {
        let ids = ["a", "b", "c", "d", "e", "f"];
        let mut q = queued(&ids);
        q.skip(); // "a" current, b..f upcoming
        q.set_shuffle(true);
        let picked = q.skip().expect("shuffled pick").video_id;
        q.set_shuffle(false);
        let next = q.skip().expect("next in order").video_id;
        let at = ids.iter().position(|id| *id == picked).unwrap();
        // Wraps past the end to the earliest unplayed row.
        let expected = ids[at + 1..]
            .iter()
            .chain(ids[1..at].iter())
            .next()
            .unwrap();
        assert_eq!(next, *expected, "picked {picked}");
    }

    #[test]
    fn shuffle_never_repeats_until_the_cycle_is_done() {
        let ids: Vec<String> = (0..20).map(|i| format!("s{i}")).collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        for _ in 0..50 {
            let mut q = queued(&refs);
            q.set_shuffle(true);
            q.set_loop_mode(LoopMode::All);
            let mut seen = HashSet::new();
            for _ in 0..ids.len() {
                assert!(
                    seen.insert(q.skip().unwrap().video_id),
                    "repeat inside a cycle"
                );
            }
            // Second cycle: again every song once, and never the one that just ended first.
            let last = q.current().unwrap().video_id.clone();
            let first = q.skip().unwrap().video_id;
            assert_ne!(first, last, "no back-to-back repeat across cycles");
            let mut second = HashSet::from([first]);
            for _ in 1..ids.len() {
                assert!(
                    second.insert(q.skip().unwrap().video_id),
                    "repeat in cycle two"
                );
            }
        }
    }

    #[test]
    fn what_shuffle_announces_is_what_plays() {
        for _ in 0..50 {
            let mut q = queued(&["a", "b", "c", "d", "e", "f"]);
            q.set_shuffle(true);
            for _ in 0..6 {
                q.pick_next();
                let next = q.next_up().unwrap().video_id.clone();
                q.pick_next();
                assert_eq!(q.skip().unwrap().video_id, next);
            }
        }
        // Looking ahead from the last song doesn't start the list over.
        let mut q = queued(&["a", "b", "c"]);
        q.set_shuffle(true);
        for _ in 0..3 {
            assert!(q.skip().is_some());
            q.pick_next();
            q.pick_next();
        }
        assert!(q.skip().is_none());
        let mut q = queued(&["a", "b", "c", "d"]);
        q.set_shuffle(true);
        q.pick_next();
        q.insert_upcoming(item("x"), 0);
        q.pick_next();
        assert_eq!(q.skip().unwrap().video_id, "x", "play next means next");
        q.pick_next();
        let gone = q.next_up().unwrap().video_id.clone();
        q.take_upcoming(&gone);
        q.pick_next();
        let next = q.next_up().unwrap().video_id.clone();
        assert_ne!(next, gone);
        assert_eq!(q.skip().unwrap().video_id, next);
    }

    #[test]
    fn shuffle_covers_rows_above_the_clicked_one() {
        let mut q = Queue::new();
        q.set_shuffle(true);
        let rows: Vec<QueueItem> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|id| item(id))
            .collect();
        q.set_from_list(rows, 3); // "d" current; a, b, c sit above it
        assert_eq!(q.upcoming_list().len(), 4, "a, b, c folded in beside e");
        let mut played = vec![q.current().unwrap().video_id.clone()];
        while let Some(t) = q.skip() {
            played.push(t.video_id);
        }
        played.sort_unstable();
        assert_eq!(played, ["a", "b", "c", "d", "e"]);
    }

    #[test]
    fn play_memory_outlives_a_new_queue() {
        let mut q = Queue::new();
        q.set_shuffle(true);
        q.set_from_list(vec![item("a"), item("b")], 0);
        q.skip(); // a and b have both played this run
        q.set_from_list(vec![item("x"), item("a"), item("b"), item("y")], 0);
        let next_two = [q.skip().unwrap().video_id, q.skip().unwrap().video_id];
        assert!(
            next_two.contains(&"y".to_string()),
            "unheard songs first: {next_two:?}"
        );
        assert!(
            !next_two.contains(&"x".to_string()),
            "x is current, not replayed"
        );
    }

    #[test]
    fn rand_below_stays_in_range_and_spreads() {
        let mut q = Queue::new();
        let mut hits = [0u32; 7];
        for _ in 0..7000 {
            hits[q.rand_below(7)] += 1;
        }
        assert!(hits.iter().all(|&h| (800..1200).contains(&h)), "{hits:?}");
    }

    #[test]
    fn prev_restores_history() {
        let mut q = queued(&["b"]);
        q.set_current(item("a"));
        q.advance();
        assert_eq!(q.current().unwrap().video_id, "b");
        assert_eq!(q.prev().unwrap().video_id, "a");
        assert_eq!(q.current().unwrap().video_id, "a");

        let mut fresh = queued(&["a"]);
        assert!(fresh.prev().is_none(), "no history restarts instead");
    }

    #[test]
    fn refill_appends_unseen_only() {
        let mut q = queued(&["b"]);
        q.set_current(item("a"));
        let added = q.refill(vec![item("a"), item("b"), item("c"), item("d")]);
        assert_eq!(added, 2, "a (current) + b (upcoming) deduped");
        assert_eq!(q.next_up().unwrap().video_id, "b");
    }

    #[test]
    fn from_json_filters_missing_video_id() {
        let good = serde_json::json!({
            "videoId": "vid-1",
            "title": "T",
            "artists": [{"name": "Ar"}],
            "duration": "3:24",
        });
        let t = QueueItem::from_json(&good).expect("parses");
        assert_eq!(t.artist, "Ar");
        assert_eq!(t.duration_secs, 204);
        assert!(QueueItem::from_json(&serde_json::json!({"title": "x"})).is_none());
    }

    #[test]
    fn duration_labels_parse() {
        assert_eq!(parse_duration_label("3:24"), 204);
        assert_eq!(parse_duration_label("1:02:03"), 3723);
        assert_eq!(parse_duration_label("0:47"), 47);
        assert_eq!(parse_duration_label("bogus"), 0);
        assert_eq!(parse_duration_label(""), 0);
    }

    #[test]
    fn track_converts_to_queue_item() {
        let t = crate::models::Track {
            title: "Midnight Static".to_string(),
            artist: "Glass Coast".to_string(),
            album: "Neon Tide".to_string(),
            video_id: "mock-vid-001".to_string(),
            duration: "3:24".to_string(),
            thumbnail_url: String::new(),
            ..Default::default()
        };
        let q = QueueItem::from(&t);
        assert_eq!(q.video_id, "mock-vid-001");
        assert_eq!(q.duration_secs, 204);
    }

    #[test]
    fn list_seeding_sets_current_history_and_upcoming() {
        let mut q = Queue::new();
        let items = vec![
            QueueItem::new("a", "A", "1"),
            QueueItem::new("b", "B", "2"),
            QueueItem::new("c", "C", "3"),
            QueueItem::new("c", "C dup", "3"),
        ];
        q.set_from_list(items, 1);
        assert_eq!(q.current().map(|i| i.video_id.as_str()), Some("b"));
        assert_eq!(q.next_up().map(|i| i.video_id.as_str()), Some("c"));
        assert_eq!(q.len(), 2, "current + upcoming; history is separate");
        assert_eq!(q.take_upcoming("c").map(|i| i.video_id), Some("c".to_string()));
        assert!(q.next_up().is_none());
    }
}
