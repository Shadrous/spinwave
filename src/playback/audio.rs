//! Plays the current song.
//!
//! - The output device opens once and keeps running from song to song.
//! - A decode thread turns the song ([`SongStream`] in, [`TrackDecoder`]) into
//!   a [`Section`]: a queue of samples that starts at one moment of the song.
//! - The device callback ([`Mixer`]) copies from the section. It never decodes,
//!   allocates, waits for a lock or touches the network.
//!
//! A seek only leaves a request. The decode thread decodes from the new moment
//! into a fresh section, and the callback switches over between two samples, so
//! the old sound lasts until the new one is ready and nothing is torn down. No
//! method here waits on the network, the decoder or another thread.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use super::decode::TrackDecoder;
use super::resample::LinearResampler;
use super::stream::{Halt, Request, SongStream};
use super::{PlaybackError, StreamTicket};

/// Sound a section holds ahead. Less would wake the decode thread more often.
const AHEAD: Duration = Duration::from_secs(4);
/// The decode thread refills a section once this much of it is free. Rare,
/// large batches cost the least CPU.
const REFILL: Duration = Duration::from_millis(1500);
/// Decoded before a new section is heard.
const FIRST: Duration = Duration::from_millis(60);
/// Samples per channel over which sound fades in and out, and a seek blends
/// into the new place (5 ms), so nothing clicks.
const BLEND: usize = 256;
/// The device runs on, silent, for this long after a stop or pause. Stopping
/// it between two songs is heard as a pop on some speakers.
const LINGER: Duration = Duration::from_secs(5);
/// Frames per device callback, where the system allows it. The system's own
/// choice wakes the callback far more often than music needs.
const DEVICE_FRAMES: u32 = 1024;

/// Clamp a volume into 0.0..=1.0 (non-finite becomes 0.0).
pub fn clamp_volume(volume: f32) -> f32 {
    if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 0.0 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Format {
    rate: u32,
    channels: usize,
}

impl Format {
    /// Interleaved samples in `time`.
    fn samples(self, time: Duration) -> usize {
        (f64::from(self.rate) * time.as_secs_f64()) as usize * self.channels
    }
}

/// Part of a song on its way to the device.
struct Section {
    request: Request,
    samples: rtrb::Consumer<f32>,
    /// Samples handed to the device so far.
    played: u64,
    /// The decoder has no more samples for it.
    ended: Arc<AtomicBool>,
}

impl Section {
    /// Nothing to hear yet; the position already counts as `request`'s.
    fn silence(request: Request) -> Self {
        let samples = rtrb::RingBuffer::new(0).1;
        Self { request, samples, played: 0, ended: Arc::default() }
    }

    /// Copy what's there into `out`, whole frames only; returns the count.
    fn read(&mut self, out: &mut [f32], channels: usize) -> usize {
        let n = out.len().min(self.samples.slots());
        let n = n - n % channels;
        if let Ok(chunk) = self.samples.read_chunk(n) {
            let (a, b) = chunk.as_slices();
            for (o, s) in out.iter_mut().zip(a.iter().chain(b)) {
                *o = *s;
            }
            chunk.commit_all();
            self.played += n as u64;
        }
        n
    }
}

/// How a section reaches the callback, and the old one gets back to be freed.
#[derive(Default)]
struct Mailbox {
    next: Option<Section>,
    spent: Option<Section>,
}

/// What the player, the decode thread and the callback share.
struct Shared {
    format: Mutex<Format>,
    mailbox: Mutex<Mailbox>,
    volume: AtomicU32,
    paused: AtomicBool,
    /// The newest request's id.
    newest: AtomicU32,
    /// What's being heard: the request's id and the position in milliseconds.
    heard: AtomicU64,
    /// The request whose song played to its end.
    finished: AtomicU32,
    /// The request that failed, and why.
    error: Mutex<Option<(u32, PlaybackError)>>,
}

impl Shared {
    fn format(&self) -> Format {
        *self.format.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Give the callback its next section, unless something newer was asked for:
    /// the last song's thread may still be at it when the next one starts.
    fn hand_over(&self, section: Section) {
        let old = {
            let mut mailbox = self.mailbox.lock().unwrap_or_else(PoisonError::into_inner);
            if section.request.id != self.newest.load(Ordering::Relaxed) {
                return;
            }
            std::mem::replace(&mut *mailbox, Mailbox { next: Some(section), spent: None })
        };
        // Freed here: the callback must not free memory, nor wait while this does.
        drop(old);
    }

    /// Free the section the callback is done with.
    fn sweep(&self) {
        let spent = self.mailbox.lock().unwrap_or_else(PoisonError::into_inner).spent.take();
        drop(spent);
    }
}

/// Fills the device's buffers.
struct Mixer {
    shared: Arc<Shared>,
    format: Format,
    section: Option<Section>,
    tail: [f32; BLEND * 8],
    /// 0 while paused, 1 while playing, and between them for a moment.
    gain: f32,
    /// The last buffer ended in silence, so what follows has to fade in.
    quiet: bool,
}

impl Mixer {
    fn new(shared: Arc<Shared>, format: Format) -> Self {
        Self { shared, format, section: None, tail: [0.0; BLEND * 8], gain: 0.0, quiet: true }
    }

    fn fill(&mut self, out: &mut [f32]) {
        let channels = self.format.channels;
        out.fill(0.0);
        let paused = self.shared.paused.load(Ordering::Relaxed);
        let mut tail = 0;
        // Busy for an instant while a section is handed over: next time, then.
        if let Ok(mut mailbox) = self.shared.mailbox.try_lock() {
            if let Some(next) = mailbox.next.take() {
                // What a pause already silenced must not come back.
                if let Some(old) = self.section.as_mut().filter(|_| self.gain > 0.0) {
                    let most = (BLEND * channels).min(self.tail.len()).min(out.len());
                    tail = old.read(&mut self.tail[..most], channels);
                }
                self.quiet |= tail == 0;
                mailbox.spent = self.section.replace(next);
            }
        }
        let Some(section) = self.section.as_mut() else { return };
        if paused && self.gain == 0.0 {
            self.quiet = true;
            return;
        }
        // Going silent takes a moment of sound; the rest waits for the resume.
        let most = if paused { out.len().min(BLEND * channels) } else { out.len() };
        let n = section.read(&mut out[..most], channels);
        if self.quiet {
            for (i, sample) in out[..n.min(BLEND * channels)].iter_mut().enumerate() {
                *sample *= (i / channels) as f32 / BLEND as f32;
            }
        }
        self.quiet = n < out.len();
        for (i, old) in self.tail[..tail].iter().enumerate() {
            let new = (i / channels) as f32 / (tail / channels) as f32;
            out[i] = out[i] * new + old * (1.0 - new);
        }
        let volume = f32::from_bits(self.shared.volume.load(Ordering::Relaxed));
        let step = if paused { -1.0 } else { 1.0 } / BLEND as f32;
        for frame in out.chunks_mut(channels) {
            self.gain = (self.gain + step).clamp(0.0, 1.0);
            for sample in frame {
                *sample *= volume * self.gain;
            }
        }
        let ms = section.played / channels as u64 * 1000 / u64::from(self.format.rate);
        let at = u64::from(section.request.at_ms).saturating_add(ms).min(u64::from(u32::MAX));
        self.shared.heard.store(u64::from(section.request.id) << 32 | at, Ordering::Relaxed);
        if n == 0 && section.ended.load(Ordering::Acquire) && section.samples.is_empty() {
            self.shared.finished.store(section.request.id, Ordering::Relaxed);
        }
    }
}

/// The opened output device. It follows the system's default output.
struct Output {
    stream: Arc<Mutex<cpal::Stream>>,
    /// Counts starts and stops, so that a late stop can tell it's outdated.
    turn: Arc<AtomicU32>,
    /// The device went away.
    lost: Arc<AtomicBool>,
}

impl Output {
    fn open(shared: &Arc<Shared>) -> Option<Self> {
        let device = cpal::default_host().default_output_device()?;
        let supported = device.default_output_config().ok()?;
        let format = Format {
            rate: supported.sample_rate(),
            channels: usize::from(supported.channels()),
        };
        if format.rate == 0 || format.channels == 0 {
            return None;
        }
        let buffer_size = match supported.buffer_size() {
            cpal::SupportedBufferSize::Range { min, max } if cfg!(target_os = "macos") && min <= max => {
                cpal::BufferSize::Fixed(DEVICE_FRAMES.clamp(*min, *max))
            }
            _ => cpal::BufferSize::Default,
        };
        let config = cpal::StreamConfig {
            channels: supported.channels(),
            sample_rate: supported.sample_rate(),
            buffer_size,
        };
        let lost = Arc::new(AtomicBool::new(false));
        let mixer = Mixer::new(Arc::clone(shared), format);
        let build = match supported.sample_format() {
            SampleFormat::F32 => build::<f32>,
            SampleFormat::I16 => build::<i16>,
            SampleFormat::U16 => build::<u16>,
            SampleFormat::I32 => build::<i32>,
            _ => return None,
        };
        let stream = build(&device, &config, mixer, Arc::clone(&lost))?;
        *shared.format.lock().unwrap_or_else(PoisonError::into_inner) = format;
        Some(Self { stream: Arc::new(Mutex::new(stream)), turn: Arc::default(), lost })
    }

    fn run(&self) -> bool {
        let stream = self.stream.lock().unwrap_or_else(PoisonError::into_inner);
        self.turn.fetch_add(1, Ordering::Relaxed);
        stream.play().is_ok()
    }

    /// Stop the device in a while, unless it's needed again by then. The mixer
    /// has faded out long before.
    fn rest(&self) -> bool {
        let turn = self.turn.fetch_add(1, Ordering::Relaxed) + 1;
        let (stream, now) = (Arc::downgrade(&self.stream), Arc::clone(&self.turn));
        std::thread::Builder::new()
            .name("audio-rest".into())
            .spawn(move || {
                std::thread::sleep(LINGER);
                let Some(stream) = stream.upgrade() else { return };
                let stream = stream.lock().unwrap_or_else(PoisonError::into_inner);
                if now.load(Ordering::Relaxed) == turn {
                    let _ = stream.pause();
                }
            })
            .is_ok()
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut mixer: Mixer,
    lost: Arc<AtomicBool>,
) -> Option<cpal::Stream> {
    // Reserved up front: the callback must not allocate.
    let mut mixed = vec![0.0f32; 16 * 1024];
    let room = mixed.len() - mixed.len() % mixer.format.channels;
    device
        .build_output_stream(
            config,
            move |out: &mut [T], _| {
                for out in out.chunks_mut(room) {
                    let mixed = &mut mixed[..out.len()];
                    mixer.fill(mixed);
                    for (o, s) in out.iter_mut().zip(mixed) {
                        *o = T::from_sample(*s);
                    }
                }
            },
            // Others, such as an underrun, pass by themselves.
            move |error| {
                use cpal::StreamError::{DeviceNotAvailable, StreamInvalidated};
                if matches!(error, DeviceNotAvailable | StreamInvalidated) {
                    lost.store(true, Ordering::Relaxed);
                }
            },
            None,
        )
        .ok()
}

/// Decode `stream` for its newest request until it's closed.
fn decode_song(stream: &Arc<SongStream>, shared: &Shared) {
    let mut decoder = None;
    while let Some(request) = stream.request() {
        match play_from(stream, shared, &mut decoder, request) {
            Err(Halt::Interrupted) => continue,
            Err(Halt::Failed(error)) => {
                let mut slot = shared.error.lock().unwrap_or_else(PoisonError::into_inner);
                *slot = Some((request.id, error));
            }
            Ok(()) => {}
        }
        while stream.request() == Some(request) {
            stream.rest(request, Duration::from_secs(3600));
        }
    }
}

/// Decode from the request's moment to the end of the song.
fn play_from(
    stream: &Arc<SongStream>,
    shared: &Shared,
    decoder: &mut Option<TrackDecoder>,
    request: Request,
) -> Result<(), Halt> {
    let format = shared.format();
    let song = match decoder {
        Some(song) => song,
        None => decoder.insert(TrackDecoder::open(stream, request)?),
    };
    // Don't keep playing the old place while this one downloads.
    if !song.prepare(request.at_ms) {
        shared.hand_over(Section::silence(request));
    }
    song.seek(request, request.at_ms)?;

    let (mut producer, consumer) = rtrb::RingBuffer::new(format.samples(AHEAD));
    let ended = Arc::new(AtomicBool::new(false));
    let mut section = Some(Section {
        request,
        samples: consumer,
        played: 0,
        ended: Arc::clone(&ended),
    });
    let refill = format.samples(REFILL);
    let mut batch = format.samples(FIRST);
    let mut resampler: Option<(u32, LinearResampler)> = None;
    let mut mapped = Vec::new();
    let mut out = Vec::with_capacity(refill + 8192);
    loop {
        let mut last = false;
        out.clear();
        while out.len() < batch && !last {
            mapped.clear();
            match song.decode(request)? {
                Some(decoded) => {
                    map_channels(decoded.samples, decoded.channels, format.channels, &mut mapped);
                    if resampler.as_ref().is_none_or(|(rate, _)| *rate != decoded.rate) {
                        let new = LinearResampler::new(decoded.rate, format.rate, format.channels);
                        resampler = Some((decoded.rate, new));
                    }
                }
                None => last = true,
            }
            if let Some((_, resampler)) = &mut resampler {
                resampler.extend(mapped.iter().copied());
                resampler.convert_into(&mut out, last);
            }
        }
        let mut left = out.as_slice();
        while !left.is_empty() {
            let n = left.len().min(producer.slots());
            if let Ok(chunk) = producer.write_chunk_uninit(n) {
                chunk.fill_from_iter(left[..n].iter().copied());
            }
            left = &left[n..];
            if !left.is_empty() {
                wait_for_room(stream, shared, &producer, request, refill.max(left.len()), format)?;
            }
        }
        if last {
            ended.store(true, Ordering::Release);
        }
        if let Some(section) = section.take() {
            shared.hand_over(section);
        }
        if last {
            return Ok(());
        }
        // Small batches until there's enough ahead, then large, rare ones.
        if producer.slots() < refill {
            batch = refill;
            wait_for_room(stream, shared, &producer, request, refill, format)?;
        }
    }
}

/// Sleep until `room` samples fit, or the request is superseded.
fn wait_for_room(
    stream: &SongStream,
    shared: &Shared,
    producer: &rtrb::Producer<f32>,
    request: Request,
    room: usize,
    format: Format,
) -> Result<(), Halt> {
    loop {
        if stream.request() != Some(request) {
            return Err(Halt::Interrupted);
        }
        let missing = room.saturating_sub(producer.slots());
        if missing == 0 {
            return Ok(());
        }
        let playing = missing as f64 / (f64::from(format.rate) * format.channels as f64);
        // A paused section holds seconds of sound, so checking rarely is fine.
        let least = if shared.paused.load(Ordering::Relaxed) { 1.0 } else { 0.05 };
        stream.rest(request, Duration::from_secs_f64(playing.max(least)));
        shared.sweep();
    }
}

/// Interleaved samples from one channel count to another.
fn map_channels(samples: &[f32], from: usize, to: usize, out: &mut Vec<f32>) {
    if from == to {
        out.extend_from_slice(samples);
        return;
    }
    for frame in samples.chunks_exact(from.max(1)) {
        match (from, to) {
            (1, _) => out.extend(std::iter::repeat_n(frame[0], to)),
            (_, 1) => out.push(frame.iter().sum::<f32>() / from as f32),
            _ => out.extend((0..to).map(|c| frame.get(c).copied().unwrap_or(0.0))),
        }
    }
}

struct Song {
    stream: Arc<SongStream>,
    request: Request,
}

/// Plays one song at a time. The output opens with the first song, so that
/// making a player never touches audio hardware.
pub struct AudioPlayer {
    shared: Arc<Shared>,
    output: Option<Output>,
    song: Option<Song>,
    last_id: u32,
}

impl Default for AudioPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioPlayer {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(Shared {
                format: Mutex::new(Format { rate: 48_000, channels: 2 }),
                mailbox: Mutex::default(),
                volume: AtomicU32::new(0.8f32.to_bits()),
                paused: AtomicBool::new(true),
                newest: AtomicU32::new(0),
                heard: AtomicU64::new(0),
                finished: AtomicU32::new(0),
                error: Mutex::new(None),
            }),
            output: None,
            song: None,
            last_id: 0,
        }
    }

    /// Load the ticket's song at `at`, playing or `paused`. Problems with the
    /// song itself show up later, in [`AudioPlayer::take_error`].
    pub fn play(&mut self, ticket: &StreamTicket, at: Duration, paused: bool) -> Result<(), PlaybackError> {
        if !ticket.stream_url().starts_with("https://") {
            return Err(PlaybackError::Transport);
        }
        self.stop();
        let request = self.next_request(at);
        self.start(SongStream::open(ticket, request), request, paused)
    }

    fn start(&mut self, stream: Arc<SongStream>, request: Request, paused: bool) -> Result<(), PlaybackError> {
        self.shared.hand_over(Section::silence(request));
        self.song = Some(Song { stream: Arc::clone(&stream), request });
        if !self.set_running(!paused) {
            self.stop();
            return Err(PlaybackError::BackendUnavailable);
        }
        let shared = Arc::clone(&self.shared);
        std::thread::Builder::new()
            .name("song-decode".into())
            .spawn(move || decode_song(&stream, &shared))
            .map_err(|_| PlaybackError::BackendUnavailable)?;
        Ok(())
    }

    fn next_request(&mut self, at: Duration) -> Request {
        // 0 means nothing.
        self.last_id = self.last_id.wrapping_add(1).max(1);
        let at_ms = u32::try_from(at.as_millis()).unwrap_or(u32::MAX);
        let _mailbox = self.shared.mailbox.lock().unwrap_or_else(PoisonError::into_inner);
        self.shared.newest.store(self.last_id, Ordering::Relaxed);
        Request { id: self.last_id, at_ms }
    }

    /// Run or pause the output, opening it first if needed.
    fn set_running(&mut self, run: bool) -> bool {
        if self.output.as_ref().is_none_or(|o| o.lost.load(Ordering::Relaxed)) {
            let replaced = self.output.take().is_some();
            self.output = Output::open(&self.shared);
            if replaced {
                // The old device's callback took the section with it.
                self.seek(self.position());
            }
        }
        let Some(output) = &self.output else { return false };
        self.shared.paused.store(!run, Ordering::Relaxed);
        if run { output.run() } else { output.rest() }
    }

    pub fn pause(&mut self) {
        if self.song.is_some() {
            self.set_running(false);
        }
    }

    pub fn resume(&mut self) {
        if self.song.is_some() {
            self.set_running(true);
        }
    }

    pub fn stop(&mut self) {
        if let Some(song) = self.song.take() {
            song.stream.close();
        }
        // Only what still runs needs a rest: a paused one has it coming.
        if let Some(output) = &self.output {
            if !self.shared.paused.swap(true, Ordering::Relaxed) {
                output.rest();
            }
        }
    }

    /// Jump to `to`. Returns at once; the sound follows.
    pub fn seek(&mut self, to: Duration) {
        let request = self.next_request(to);
        if let Some(song) = &mut self.song {
            song.request = request;
            song.stream.ask(request);
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.shared.volume.store(clamp_volume(volume).to_bits(), Ordering::Relaxed);
    }

    /// Where the song is (the target as soon as a seek is asked for).
    pub fn position(&self) -> Duration {
        let Some(song) = &self.song else { return Duration::ZERO };
        let heard = self.shared.heard.load(Ordering::Relaxed);
        let ms = if (heard >> 32) as u32 == song.request.id { heard as u32 } else { song.request.at_ms };
        Duration::from_millis(u64::from(ms))
    }

    /// The song played to its end.
    pub fn is_finished(&self) -> bool {
        let finished = self.shared.finished.load(Ordering::Relaxed);
        self.song.as_ref().is_some_and(|song| song.request.id == finished)
    }

    /// Why the song can't go on, once. A seek tries again. Ask regularly while
    /// playing: this also moves the sound to another device if its own is gone.
    pub fn take_error(&mut self) -> Option<PlaybackError> {
        let current = self.song.as_ref()?.request.id;
        let lost = self.output.as_ref().is_some_and(|o| o.lost.load(Ordering::Relaxed));
        if lost && !self.shared.paused.load(Ordering::Relaxed) && !self.set_running(true) {
            return Some(PlaybackError::BackendUnavailable);
        }
        let (id, error) = self.shared.error.lock().unwrap_or_else(PoisonError::into_inner).take()?;
        (id == current).then_some(error)
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::super::stream::tests::serve_slowly;
    use super::*;
    use std::time::Instant;

    /// 40 s of 16 kHz mono noise, laid out like YouTube's files.
    const SONG: &[u8] = include_bytes!("testdata/noise-40s.m4a");
    const FORMAT: Format = Format { rate: 48_000, channels: 2 };

    /// A player whose device is the test.
    struct Rig {
        player: AudioPlayer,
        mixer: Mixer,
    }

    impl Rig {
        fn new(song: &[u8], lag: Duration) -> Self {
            let mut player = AudioPlayer::new();
            player.set_volume(1.0);
            player.shared.paused.store(false, Ordering::Relaxed);
            let mixer = Mixer::new(Arc::clone(&player.shared), FORMAT);
            let request = player.next_request(Duration::ZERO);
            let (url, _) = serve_slowly(song, lag);
            let stream = SongStream::plain(&url, request);
            player.shared.hand_over(Section::silence(request));
            player.song = Some(Song { stream: Arc::clone(&stream), request });
            let shared = Arc::clone(&player.shared);
            std::thread::spawn(move || decode_song(&stream, &shared));
            Self { player, mixer }
        }

        fn buffer(&mut self) -> Vec<f32> {
            let mut out = vec![9.0; 1024 * FORMAT.channels];
            self.mixer.fill(&mut out);
            out
        }

        /// Run the device until the newest request is heard.
        fn until_heard(&mut self) -> Duration {
            let start = Instant::now();
            let id = self.player.song.as_ref().unwrap().request.id;
            loop {
                let sound = self.buffer().iter().any(|s| s.abs() > 0.01);
                if sound && (self.player.shared.heard.load(Ordering::Relaxed) >> 32) as u32 == id {
                    return start.elapsed();
                }
                assert!(start.elapsed() < Duration::from_secs(10), "never heard");
                std::thread::sleep(Duration::from_millis(1));
            }
        }

        fn until_loaded(&self) {
            let start = Instant::now();
            let stream = &self.player.song.as_ref().unwrap().stream;
            while !stream.has(SONG.len() as u64 - 1) {
                assert!(start.elapsed() < Duration::from_secs(10), "never loaded");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn a_seek_in_a_loaded_song_is_instant_and_never_waits() {
        // Half a second per request would show up at once.
        let mut rig = Rig::new(SONG, Duration::from_millis(500));
        rig.until_heard();
        rig.until_loaded();
        for to in [30, 3, 20, 2, 1, 0, 38, 5] {
            let asked = Instant::now();
            rig.player.seek(secs(to));
            assert!(asked.elapsed() < Duration::from_millis(5), "the caller waited");
            assert_eq!(rig.player.position(), secs(to), "the position follows at once");
            let heard = rig.until_heard();
            assert!(heard < Duration::from_millis(60), "{heard:?} to reach {to} s");
            assert!(rig.player.position() - secs(to) < Duration::from_millis(100));
            assert!(!rig.player.is_finished());
        }
    }

    #[test]
    fn the_old_place_plays_until_the_new_one_is_ready() {
        let mut rig = Rig::new(SONG, Duration::ZERO);
        rig.until_heard();
        rig.until_loaded();
        for to in [20, 4, 33] {
            rig.player.seek(secs(to));
            for _ in 0..4 {
                let out = rig.buffer();
                let longest = out.chunk_by(|a, b| *a == 0.0 && *b == 0.0).map(<[f32]>::len).max();
                assert!(longest < Some(32), "a gap of {longest:?} samples");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    #[test]
    fn the_last_songs_late_section_never_replaces_the_new_songs() {
        let mut rig = Rig::new(SONG, Duration::ZERO);
        rig.until_heard();
        let old = rig.player.song.as_ref().unwrap().request;
        let new = rig.player.next_request(secs(7));
        rig.player.shared.hand_over(Section::silence(new));
        rig.player.shared.hand_over(Section::silence(old));
        rig.buffer();
        assert_eq!(rig.mixer.section.as_ref().unwrap().request, new);
    }

    #[test]
    fn of_many_quick_seeks_the_last_one_wins() {
        let mut rig = Rig::new(SONG, Duration::ZERO);
        rig.until_heard();
        for ms in (0..30_000).step_by(100) {
            rig.player.seek(Duration::from_millis(ms));
        }
        rig.player.seek(secs(12));
        rig.until_heard();
        assert!(rig.player.position() - secs(12) < Duration::from_millis(100));
    }

    #[test]
    fn a_song_ends_once_it_played_out_and_can_be_taken_back() {
        let mut rig = Rig::new(SONG, Duration::ZERO);
        rig.player.seek(secs(39));
        let start = Instant::now();
        let mut played = 0;
        while !rig.player.is_finished() {
            played += rig.buffer().iter().filter(|s| **s != 0.0).count();
            assert!(start.elapsed() < secs(10));
            std::thread::sleep(Duration::from_millis(1));
        }
        let heard = played as f64 / 96_000.0;
        assert!((0.9..1.2).contains(&heard), "{heard} s of the last second");
        rig.player.seek(secs(5));
        assert!(!rig.player.is_finished());
        rig.until_heard();
    }

    #[test]
    fn a_broken_song_reports_once_instead_of_ending() {
        let mut rig = Rig::new(&SONG[..300], Duration::ZERO);
        let start = Instant::now();
        let error = loop {
            rig.buffer();
            if let Some(error) = rig.player.take_error() {
                break error;
            }
            assert!(start.elapsed() < secs(10));
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(error, PlaybackError::Transport);
        assert_eq!(rig.player.take_error(), None);
        assert!(!rig.player.is_finished());
    }

    /// A mixer without a decode thread, and a player to steer it.
    fn bare() -> (AudioPlayer, Mixer) {
        let player = AudioPlayer::new();
        player.shared.volume.store(1.0f32.to_bits(), Ordering::Relaxed);
        player.shared.paused.store(false, Ordering::Relaxed);
        let mixer = Mixer::new(Arc::clone(&player.shared), FORMAT);
        (player, mixer)
    }

    /// One second at a constant, loud level, where any cut is a pop.
    fn loud(request: Request) -> Section {
        let (mut producer, samples) = rtrb::RingBuffer::new(96_000);
        while producer.push(0.8).is_ok() {}
        Section { samples, ..Section::silence(request) }
    }

    fn mix(mixer: &mut Mixer) -> Vec<f32> {
        let mut out = vec![9.0; 1024 * FORMAT.channels];
        mixer.fill(&mut out);
        out
    }

    /// The largest step between neighbouring frames, starting from `before`.
    fn jump(before: f32, out: &[f32]) -> f32 {
        let left = out.iter().step_by(FORMAT.channels).copied();
        let steps = std::iter::once(before).chain(left.clone()).zip(left);
        steps.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn a_song_starts_without_a_pop() {
        let (mut player, mut mixer) = bare();
        let request = player.next_request(Duration::ZERO);
        player.shared.hand_over(Section::silence(request));
        assert_eq!(jump(0.0, &mix(&mut mixer)), 0.0);
        player.shared.hand_over(loud(request));
        let out = mix(&mut mixer);
        assert!(jump(0.0, &out) < 0.02, "a jump of {}", jump(0.0, &out));
        assert_eq!(out.last(), Some(&0.8));
    }

    #[test]
    fn a_song_change_has_no_pop() {
        let (mut player, mut mixer) = bare();
        let old = player.next_request(Duration::ZERO);
        player.shared.hand_over(loud(old));
        mix(&mut mixer);
        // At once, then with the stop heard first, as while a song loads.
        for stop_first in [false, true] {
            let mut before = 0.8;
            if stop_first {
                player.shared.paused.store(true, Ordering::Relaxed);
                let out = mix(&mut mixer);
                assert!(jump(before, &out) < 0.02, "a jump of {}", jump(before, &out));
                before = 0.0;
                assert_eq!(out.last(), Some(&before));
                player.shared.paused.store(false, Ordering::Relaxed);
            }
            let new = player.next_request(Duration::ZERO);
            player.shared.hand_over(Section::silence(new));
            let out = mix(&mut mixer);
            assert!(jump(before, &out) < 0.02, "a jump of {}", jump(before, &out));
            assert_eq!(out.last(), Some(&0.0));
            assert!(!stop_first || out.iter().all(|s| *s == 0.0), "the old song came back");
            player.shared.hand_over(loud(new));
            let out = mix(&mut mixer);
            assert!(jump(0.0, &out) < 0.02);
        }
    }

    #[test]
    fn pausing_fades_and_loses_no_sound() {
        let (mut player, mut mixer) = bare();
        let request = player.next_request(Duration::ZERO);
        player.shared.hand_over(loud(request));
        mix(&mut mixer);
        player.shared.paused.store(true, Ordering::Relaxed);
        let out = mix(&mut mixer);
        assert!(jump(0.8, &out) < 0.02);
        let played = mixer.section.as_ref().unwrap().played;
        assert!(mix(&mut mixer).iter().all(|s| *s == 0.0));
        assert_eq!(mixer.section.as_ref().unwrap().played, played, "paused, yet it went on");
        player.shared.paused.store(false, Ordering::Relaxed);
        let out = mix(&mut mixer);
        assert!(jump(0.0, &out) < 0.02);
        assert_eq!(out.last(), Some(&0.8));
    }

    #[test]
    fn channels_map_both_ways() {
        let map = |samples: &[f32], from, to| {
            let mut out = Vec::new();
            map_channels(samples, from, to, &mut out);
            out
        };
        assert_eq!(map(&[1.0, 2.0], 1, 2), [1.0, 1.0, 2.0, 2.0]);
        assert_eq!(map(&[1.0, 3.0], 2, 1), [2.0]);
        assert_eq!(map(&[1.0, 2.0], 2, 4), [1.0, 2.0, 0.0, 0.0]);
    }

    #[test]
    fn volume_clamps() {
        assert_eq!(clamp_volume(2.0), 1.0);
        assert_eq!(clamp_volume(-1.0), 0.0);
        assert_eq!(clamp_volume(f32::NAN), 0.0);
    }

    /// Plays 3 minutes of sound through the real device, silently:
    /// `AUDIO_TEST_FILE=song.m4a cargo test --release real_device -- --ignored --nocapture`
    #[test]
    #[ignore = "needs an audio device and AUDIO_TEST_FILE"]
    fn real_device() {
        let Ok(path) = std::env::var("AUDIO_TEST_FILE") else { return };
        let (url, _) = serve_slowly(&std::fs::read(path).unwrap(), Duration::from_millis(60));
        let mut player = AudioPlayer::new();
        player.set_volume(0.0);
        let request = player.next_request(Duration::ZERO);
        let start = Instant::now();
        player.start(SongStream::plain(&url, request), request, false).unwrap();
        eprintln!("start: caller waited {:?}", start.elapsed());
        let hold = std::env::var("AUDIO_TEST_HOLD").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
        std::thread::sleep(secs(hold));
        for to in [100, 40, 20, 150, 5, 4, 3] {
            let asked = Instant::now();
            player.seek(secs(to));
            let waited = asked.elapsed();
            while player.position() == secs(to) {
                assert!(asked.elapsed() < secs(5));
                std::thread::sleep(Duration::from_millis(1));
            }
            eprintln!("to {to} s: caller waited {waited:?}, heard after {:?}", asked.elapsed());
            std::thread::sleep(Duration::from_millis(400));
        }
        player.pause();
        std::thread::sleep(Duration::from_millis(200));
        player.seek(secs(60));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(player.position(), secs(60), "a paused seek stays paused");
        player.resume();
        std::thread::sleep(Duration::from_millis(500));
        assert!(player.position() > secs(60));
        player.seek(secs(178));
        std::thread::sleep(secs(3));
        assert!(player.is_finished());
    }

    /// A real song from YouTube's guest player, silently and in memory only:
    /// `AUDIO_TEST_VIDEO=<id> cargo test --release real_song -- --ignored --nocapture`
    #[test]
    #[ignore = "needs the network, an audio device and AUDIO_TEST_VIDEO"]
    fn real_song() {
        let Ok(id) = std::env::var("AUDIO_TEST_VIDEO") else { return };
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let ticket = runtime.block_on(super::super::guest_ticket(&id)).unwrap();
        let mut player = AudioPlayer::new();
        player.set_volume(0.0);
        let heard = |player: &mut AudioPlayer, name: &str, asked: Instant, at: Duration| {
            let waited = asked.elapsed();
            while player.position() <= at {
                assert_eq!(player.take_error(), None);
                assert!(asked.elapsed() < secs(20));
                std::thread::sleep(Duration::from_millis(1));
            }
            eprintln!("{name}: caller waited {waited:?}, heard after {:?}", asked.elapsed());
        };
        let asked = Instant::now();
        player.play(&ticket, Duration::ZERO, false).unwrap();
        heard(&mut player, "start", asked, Duration::ZERO);
        // At once, before it can have loaded; then after it has.
        for (to, pause) in [(150, 3), (2, 1), (100, 1), (99, 1), (3, 1)] {
            let asked = Instant::now();
            player.seek(secs(to));
            heard(&mut player, &format!("to {to} s"), asked, secs(to));
            std::thread::sleep(secs(pause));
        }
    }
}
