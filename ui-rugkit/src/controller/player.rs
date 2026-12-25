//! Playback and the queue.

use std::rc::Rc;
use std::time::Duration;

use rugkit::batch;

use super::{client, worker, Controller, Done};
use crate::media_controls::{Event, NowPlaying, SeekDirection};
use crate::models::Track;
use crate::playback::queue::{LoopMode, Queue, QueueItem};
use crate::playback::{PlaybackError, PlaybackState, PlaybackUrlSource, StreamTicket};
use crate::state::{Rows, Source};

/// Rows the Up next panel shows; the queue itself is unbounded.
const UP_NEXT_ROWS: usize = 100;
/// Songs "Recently played" remembers.
const RECENT_PLAYS: usize = 50;

/// The song whose stream is being fetched.
pub(super) struct Pending {
    token: u64,
    item: QueueItem,
    start_at: u32,
}

pub(super) struct StreamLoad {
    token: u64,
    ticket: Result<StreamTicket, PlaybackError>,
}

pub(super) fn track(item: &QueueItem) -> Track {
    Track::from_json(&Queue::to_json(item))
}

impl Controller {
    // ---- Starting songs ------------------------------------------------------------------

    pub(super) fn rows(&self, source: Source) -> Rows {
        match source {
            Source::Songs => self.s.songs,
            Source::Playlist => self.s.playlist_songs,
            Source::History => self.s.history,
            Source::Page => self.s.page_songs,
            Source::Queue => self.s.queue,
        }
        .get_untracked()
    }

    /// Play row `index` of a list; the list becomes the queue. A queue row
    /// is taken out of the queue and played, leaving the rest as it is.
    pub fn play_row(&mut self, source: Source, index: usize) {
        let rows = self.rows(source);
        let Some(row) = rows.get(index) else { return };
        if source == Source::Queue {
            if let Some(item) = self.queue.take_upcoming(&row.video_id) {
                self.queue.set_current(item.clone());
                self.request(item);
            }
            return;
        }
        self.queue_rows(source, &rows, index);
        if let Some(item) = self.queue.current().cloned() {
            self.request(item);
        }
    }

    /// Shuffle on, then start a random song of the list.
    pub fn shuffle_rows(&mut self, source: Source) {
        let rows = self.rows(source);
        if rows.is_empty() {
            return;
        }
        if !self.s.shuffle.get_untracked() {
            self.toggle_shuffle();
        }
        self.queue_rows(source, &rows, 0);
        // With shuffle on, skip picks uniformly from the unplayed songs.
        let item = self.queue.skip().or_else(|| self.queue.current().cloned());
        if let Some(item) = item {
            self.request(item);
        }
    }

    fn queue_rows(&mut self, source: Source, rows: &Rows, index: usize) {
        let items = rows.iter().map(QueueItem::from).collect();
        self.queue.set_from_list(items, index);
        self.source_playlist = match source {
            Source::Playlist => self.playlist.id.clone(),
            _ => String::new(),
        };
        self.remember_collection(source);
    }

    /// Play: resume, or start the home list from the top.
    pub fn play_or_start(&mut self) {
        if self.queue.len() > 0 {
            self.toggle_play();
        } else {
            self.play_row(Source::Songs, 0);
        }
    }

    /// The Qt shell's `request_playback`: gate first, then fetch the stream
    /// ticket on a worker. Stale workers lose to the newest token.
    fn request(&mut self, item: QueueItem) {
        if self.offline {
            self.s
                .error
                .set("Offline: playing needs your sign-in.".into());
            return;
        }
        let gate = crate::playback::check_playback_gate(&self.gate);
        if let Err(error) = gate {
            self.block(&item, error);
            return;
        }
        if item.video_id.trim().is_empty() {
            self.block(&item, PlaybackError::NoTrack);
            return;
        }
        self.stream_token += 1;
        let token = self.stream_token;
        self.audio.stop();
        // A restored song continues at its saved second.
        let start_at = match self.resume_at.take() {
            Some((id, at)) if id == item.video_id => at,
            _ => 0,
        };
        self.show_song(&item, start_at, PlaybackState::Loading);
        let gate = self.gate.clone();
        let need_refill = self.s.radio.get_untracked() || self.queue.next_up().is_none();
        let video_id = item.video_id.clone();
        self.pending = Some(Pending {
            token,
            item,
            start_at,
        });
        let started = worker("playback-load", &self.post, move |post| {
            let send = |ticket| post.send(Done::Stream(StreamLoad { token, ticket }));
            // Loaded ahead: no need for the keychain or the network.
            let ready = crate::playback::cached_ticket(&video_id);
            let waiting = ready.is_none();
            if let Some(ticket) = ready {
                send(Ok(ticket));
                if !need_refill {
                    return;
                }
            }
            let Some((yt, runtime)) = client() else {
                if waiting {
                    send(Err(PlaybackError::LoggedOut));
                }
                return;
            };
            let source = crate::playback::LiveUrlSource::new(&yt, &gate);
            if waiting {
                let ticket = runtime.block_on(source.fetch_url(&video_id));
                let failed = ticket.is_err();
                send(ticket);
                if failed || !need_refill {
                    return;
                }
            }
            // The song needn't wait for the ones after it.
            let limit = crate::playback::player::REFILL_LIMIT;
            let songs = runtime.block_on(source.refill_tracks(&video_id, limit));
            post.send(Done::Refill(token, songs.unwrap_or_default()));
        });
        if !started {
            if let Some(pending) = self.pending.take() {
                self.block(&pending.item, PlaybackError::Transport);
            }
        }
    }

    /// Put `item` in the now-playing fields, not playing yet.
    fn show_song(&mut self, item: &QueueItem, position: u32, state: PlaybackState) {
        let s = self.s;
        batch(|| {
            s.video_id.set(item.video_id.clone());
            s.title.set(item.title.clone());
            s.artist.set(item.artist.clone());
            s.cover_url.set(item.thumbnail_url.clone());
            s.liked.set(self.liked.contains(&item.video_id));
            s.position.set(position);
            s.duration.set(item.duration_secs);
            s.playing.set(false);
            s.state.set(state);
            s.error.set(String::new());
        });
        self.refresh_queue_view();
        self.load_lyrics();
    }

    pub(super) fn finish_stream(&mut self, load: StreamLoad) {
        let Some(pending) = self.pending.take_if(|p| p.token == load.token) else {
            return;
        };
        // A gate change while the worker ran must still fail closed.
        let started = load.ticket.and_then(|ticket| {
            crate::playback::check_playback_gate(&self.gate)?;
            let at = Duration::from_secs(u64::from(pending.start_at));
            self.audio.play(&ticket, at, false)?;
            Ok(ticket)
        });
        let ticket = match started {
            Ok(ticket) => ticket,
            Err(error) => {
                self.block(&pending.item, error);
                return;
            }
        };
        self.recent_plays
            .retain(|t| t.video_id != pending.item.video_id);
        self.recent_plays.insert(0, track(&pending.item));
        self.recent_plays.truncate(RECENT_PLAYS);
        self.refresh_history();
        let unknown = self.s.duration.get_untracked() == 0;
        batch(|| {
            if let Some(duration) = ticket.duration_secs().filter(|d| *d > 0) {
                self.s.duration.set(duration);
            }
            self.s.playing.set(true);
            self.s.state.set(PlaybackState::Playing);
        });
        self.refresh_queue_view();
        if unknown {
            self.load_lyrics();
        }
        self.prefetch_next();
        self.sync_media(true);
        // Quitting from the Dock ends the process without a word, so don't
        // leave saving to the close.
        self.save_queue();
    }

    pub(super) fn finish_refill(&mut self, token: u64, songs: Vec<QueueItem>) {
        if token != self.stream_token || songs.is_empty() {
            return;
        }
        self.queue.refill(songs);
        self.refresh_queue_view();
        self.prefetch_next();
        self.save_queue();
    }

    /// Fetch the next song's ticket and first seconds in the background, so
    /// that it starts at once.
    fn prefetch_next(&self) {
        let playing = self.s.state.get_untracked() == PlaybackState::Playing;
        if self.prefs.low_performance || self.offline || !playing {
            return;
        }
        let Some(next) = self.queue.next_up().map(|i| i.video_id.clone()) else {
            return;
        };
        if next.is_empty() || crate::playback::cached_ticket(&next).is_some() {
            return;
        }
        let gate = self.gate.clone();
        worker("prefetch", &self.post, move |_| {
            if let Some((yt, runtime)) = client() {
                let source = crate::playback::LiveUrlSource::new(&yt, &gate);
                let _ = runtime.block_on(source.fetch_url(&next));
            }
        });
    }

    fn block(&mut self, item: &QueueItem, error: PlaybackError) {
        let upgrade = matches!(
            error,
            PlaybackError::LoggedOut | PlaybackError::UpgradeRequired
        );
        self.audio.stop();
        self.show_song(
            item,
            0,
            if upgrade {
                PlaybackState::UpgradeRequired
            } else {
                PlaybackState::Error
            },
        );
        self.s.error.set(match error {
            PlaybackError::LoggedOut => "Sign in to play songs.".into(),
            PlaybackError::UpgradeRequired => {
                "YouTube Music Premium is required for playback in this app.".into()
            }
            error => {
                crate::playback::upgrade_message_for(error).unwrap_or_else(|| error.to_string())
            }
        });
    }

    // ---- Transport -----------------------------------------------------------------------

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
                self.sync_media(true);
                self.save_queue();
            }
            _ => {
                let item = self.queue.current().cloned().or_else(|| self.queue.prev());
                if let Some(item) = item {
                    self.request(item);
                }
            }
        }
    }

    pub fn next(&mut self) {
        let item = self.queue.skip();
        self.play_or_stop(item);
    }

    /// Past the first 3 s restart the song; otherwise step back.
    pub fn prev(&mut self) {
        if self.s.position.get_untracked() > 3 {
            self.seek(Duration::ZERO);
            return;
        }
        match self.queue.prev() {
            Some(item) => self.request(item),
            None => self.seek(Duration::ZERO),
        }
    }

    pub fn toggle_shuffle(&mut self) {
        let on = !self.s.shuffle.get_untracked();
        self.queue.set_shuffle(on);
        self.s.shuffle.set(on);
        self.refresh_queue_view();
        self.prefetch_next();
    }

    pub fn cycle_loop(&mut self) {
        self.s.loop_mode.set(self.queue.cycle_loop().as_str());
        self.refresh_queue_view();
    }

    pub fn toggle_radio(&mut self) {
        self.s.radio.update(|on| *on = !*on);
    }

    /// Seek to `fraction` (0..1) of the song.
    pub fn seek_fraction(&mut self, fraction: f64) {
        let duration = self.s.duration.get_untracked();
        let secs = (f64::from(duration) * fraction.clamp(0.0, 1.0)).round();
        self.seek(Duration::from_secs_f64(secs));
    }

    pub fn seek(&mut self, to: Duration) {
        // Stop short of the end, so aiming for the last seconds doesn't skip
        // the song. No limit while the length is unknown.
        let last = match self.s.duration.get_untracked() {
            0 => u32::MAX,
            duration => duration.saturating_sub(2),
        };
        let to = to.min(Duration::from_secs(u64::from(last)));
        let secs = to.as_secs() as u32;
        if let Some((_, at)) = self.resume_at.as_mut() {
            *at = secs;
        } else if self.s.state.get_untracked() == PlaybackState::Playing {
            self.audio.seek(to);
        } else {
            return;
        }
        self.s.position.set(secs);
        self.sync_media(true);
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
        self.sync_media(true);
    }

    /// Where the song is, in milliseconds.
    pub fn position_ms(&self) -> u32 {
        if let Some(started) = self.simulated {
            let duration = u128::from(self.s.duration.get_untracked().max(1)) * 1000;
            return (started.elapsed().as_millis() % duration) as u32;
        }
        match &self.resume_at {
            Some((_, at)) => at.saturating_mul(1000),
            None => self.audio.position().as_millis() as u32,
        }
    }

    pub(super) fn advance_position(&mut self) {
        let position = if let Some(started) = self.simulated {
            let duration = u64::from(self.s.duration.get_untracked().max(1));
            (started.elapsed().as_secs() % duration) as u32
        } else if !self.s.playing.get_untracked() {
            return;
        } else if let Some(error) = self.audio.take_error() {
            self.recover(error);
            return;
        } else if self.audio.is_finished() {
            let item = self.queue.advance();
            self.play_or_stop(item);
            return;
        } else {
            let position = self.audio.position().as_secs() as u32;
            match self.s.duration.get_untracked() {
                0 => position,
                duration => position.min(duration),
            }
        };
        self.s.position.set_if_changed(position);
    }

    /// The stream broke off, for example because its address expired: go on
    /// from the same second with a new one.
    fn recover(&mut self, error: PlaybackError) {
        let Some(item) = self.queue.current().cloned() else {
            return;
        };
        let position = self.s.position.get_untracked();
        if !self.retry.again(&item.video_id, position) {
            self.block(&item, error);
            return;
        }
        self.resume_at = Some((item.video_id.clone(), position));
        self.request(item);
    }

    // ---- Queue ---------------------------------------------------------------------------

    pub fn toggle_queue(&mut self) {
        self.s.queue_open.update(|open| *open = !*open);
        self.refresh_queue_view();
    }

    /// Play `song` right after the current one, or last in the queue.
    pub fn queue_song(&mut self, song: &Track, next: bool) {
        let item = QueueItem::from(song);
        if self.queue.current().is_none() {
            self.queue.set_from_list(vec![item.clone()], 0);
            self.request(item);
            return;
        }
        self.queue
            .insert_upcoming(item, if next { 0 } else { usize::MAX });
        self.refresh_queue_view();
        self.prefetch_next();
        self.toast(if next {
            "Playing next"
        } else {
            "Added to the queue"
        });
    }

    pub fn unqueue_song(&mut self, song: &Track) {
        self.queue.take_upcoming(&song.video_id);
        self.refresh_queue_view();
        self.prefetch_next();
    }

    pub(super) fn refresh_queue_view(&mut self) {
        self.queue.pick_next();
        let next = self.queue.next_up().map(|n| n.title.clone());
        let rows = if self.s.queue_open.get_untracked() {
            self.queue.upcoming_head(UP_NEXT_ROWS).map(track).collect()
        } else {
            Vec::new()
        };
        batch(|| {
            self.s.next_title.set(next.unwrap_or_default());
            self.s
                .queue_pos
                .set((self.queue.position(), self.queue.len()));
            self.s.queue.set(Rc::new(rows));
        });
    }

    /// Save the queue, so the next launch can continue it.
    pub(super) fn save_queue(&self) {
        if self.offline || self.testing {
            return;
        }
        if !self.prefs.resume {
            crate::disk_cache::remove("playback");
            return;
        }
        // Nothing played or restored (no sign-in this run, say): keep the
        // queue saved earlier.
        let Some((items, index)) = self.queue.snapshot() else {
            return;
        };
        let position = if self.prefs.resume_position {
            self.s.position.get_untracked()
        } else {
            0
        };
        crate::disk_cache::write(
            "playback",
            &serde_json::json!({
                "rows": items.iter().map(Queue::to_json).collect::<Vec<_>>(),
                "index": index,
                "position": position,
                "shuffle": self.s.shuffle.get_untracked(),
                "loop": self.s.loop_mode.get_untracked(),
                "volume": self.volume,
            }),
        );
    }

    /// Bring back the last queue, paused, with nothing streaming.
    pub(super) fn restore_queue(&mut self) {
        let saved = self
            .prefs
            .resume
            .then(|| crate::disk_cache::read("playback"));
        let Some(saved) = saved.flatten() else { return };
        let items: Vec<QueueItem> = saved
            .get("rows")
            .and_then(|rows| rows.as_array())
            .into_iter()
            .flatten()
            .filter_map(QueueItem::from_json)
            .collect();
        let number = |key: &str| saved.get(key).and_then(|v| v.as_u64()).unwrap_or(0);
        let index = number("index") as usize;
        let Some(item) = items.get(index).cloned() else {
            return;
        };
        self.queue.set_from_list(items, index);
        let shuffle = saved.get("shuffle").and_then(|v| v.as_bool()) == Some(true);
        self.queue.set_shuffle(shuffle);
        self.s.shuffle.set(shuffle);
        let mode = saved
            .get("loop")
            .and_then(|v| v.as_str())
            .and_then(LoopMode::from_label)
            .unwrap_or_default();
        self.queue.set_loop_mode(mode);
        self.s.loop_mode.set(mode.as_str());
        if let Some(volume) = saved.get("volume").and_then(|v| v.as_f64()) {
            self.s.volume.set(volume.clamp(0.0, 1.0));
        }
        let position = number("position").min(u64::from(item.duration_secs)) as u32;
        self.resume_at = Some((item.video_id.clone(), position));
        self.show_song(&item, position, PlaybackState::Paused);
    }

    /// Show the first listed song as playing without loading anything, for
    /// layout checks and the idle-cost measurement.
    pub fn preview_playing(&mut self) {
        let rows = self.rows(Source::Songs);
        self.queue
            .set_from_list(rows.iter().map(QueueItem::from).collect(), 0);
        let Some(mut item) = self.queue.current().cloned() else {
            return;
        };
        item.duration_secs = item.duration_secs.max(200);
        self.show_song(&item, item.duration_secs / 3, PlaybackState::Playing);
        self.s.playing.set(true);
    }

    // ---- System media controls -----------------------------------------------------------

    /// Tell Now Playing about the current song (changes only, or always with
    /// `force`, such as after a seek).
    fn sync_media(&mut self, force: bool) {
        let Some(media) = self.media.as_mut() else {
            return;
        };
        let s = self.s;
        media.sync(
            &NowPlaying {
                video_id: &s.video_id.get_untracked(),
                title: &s.title.get_untracked(),
                artist: &s.artist.get_untracked(),
                cover_url: &s.cover_url.get_untracked(),
                duration_secs: s.duration.get_untracked() as i32,
                position_secs: s.position.get_untracked() as i32,
                playing: s.playing.get_untracked(),
            },
            force,
        );
    }

    pub(super) fn poll_media_keys(&mut self) {
        let Some(media) = &self.media else { return };
        for event in media.take_events() {
            let playing = self.s.playing.get_untracked();
            match event {
                Event::Play if !playing => self.toggle_play(),
                Event::Pause | Event::Stop if playing => self.toggle_play(),
                Event::Toggle => self.toggle_play(),
                Event::Next => self.next(),
                Event::Previous => self.prev(),
                Event::Seek(direction) => self.seek_by(direction, 10),
                Event::SeekBy(direction, by) => {
                    self.seek_by(direction, by.as_secs().min(3600) as u32);
                }
                Event::SetPosition(position) => {
                    self.seek(position.0);
                }
                Event::SetVolume(volume) => self.s.volume.set(volume.clamp(0.0, 1.0)),
                _ => {}
            }
        }
    }

    fn seek_by(&mut self, direction: SeekDirection, secs: u32) {
        let position = Duration::from_millis(u64::from(self.position_ms()));
        let by = Duration::from_secs(u64::from(secs));
        self.seek(match direction {
            SeekDirection::Forward => position.saturating_add(by),
            SeekDirection::Backward => position.saturating_sub(by),
        });
    }
}
