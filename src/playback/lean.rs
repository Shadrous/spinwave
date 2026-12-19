//! Lean audio backend: the same decode as [`RodioBackend`](super::backend::RodioBackend)
//! ([`TrackDecoder`] and rodio's sample-rate conversion), without rodio's
//! per-sample player chain in the real-time callback.
//!
//! - A decode thread converts the stream to the device's rate and channel
//!   count about 1.5 s at a time, into a lock-free ring buffer.
//! - The CoreAudio callback (via cpal) only copies from the ring and applies
//!   the volume. It never decodes, allocates, locks or waits on the network.
//! - Pausing stops the device stream, so a paused player costs no CPU.
//!
//! Measured on an M1 with a 44.1 kHz AAC file played to a 48 kHz device:
//! rodio's player used 1.31% CPU, this design's floor (a cpal copy
//! callback) 0.10%, plus about 0.15% of one core for batch decoding.
//!
//! Same contract as every [`AudioBackend`]: in-memory streaming only
//! ([`HttpAudioStream`](super::backend) holds at most two chunks), the URL is
//! never logged, and a missing device fails closed.

use std::num::NonZero;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use rodio::source::UniformSourceIterator;
use rodio::Source;

use super::backend::{clamp_volume, AudioBackend, HttpAudioStream};
use super::decode::TrackDecoder;
use super::{PlaybackError, StreamTicket};

/// The decoded stream, converted to the device's rate and channel count.
type Converted = Box<dyn Source + Send>;

/// Seconds of converted audio the ring holds.
const RING_SECS: f32 = 4.0;
/// The decode thread refills the ring once this much of it is free. Large,
/// rare batches keep caches warm: with [`DEVICE_FRAMES`], 0.5 s batches and
/// CoreAudio's default buffer used 0.78% CPU, these settings 0.50-0.56%.
const REFILL_SECS: f32 = 1.5;

/// Frames per device callback, if the device allows it (85 ms at 48 kHz).
/// CoreAudio's default of 512 wakes the callback 94 times a second, which
/// costs more CPU than the copying; music playback doesn't need the latency.
const DEVICE_FRAMES: u32 = 4096;

/// `default`, or in tests the environment variable `name`, for comparing
/// settings with `lean_plays_pauses_seeks_and_finishes`.
fn tune(name: &str, default: f32) -> f32 {
    if !cfg!(test) {
        return default;
    }
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// State shared by the UI thread, the decode thread and the audio callback.
struct Shared {
    /// Volume as `f32` bits.
    volume: AtomicU32,
    /// Frames the callback has handed to the device since the stream (or the
    /// last seek) started.
    played_frames: AtomicU64,
    /// The decoder has no more samples.
    decoded_all: AtomicBool,
    /// `decoded_all` and the ring ran dry: the track has ended.
    finished: AtomicBool,
    /// Tells the decode thread to stop and hand its decoder back.
    stop: AtomicBool,
}

/// One track being played.
struct Active {
    stream: cpal::Stream,
    shared: Arc<Shared>,
    decode: Option<JoinHandle<Converted>>,
    rate: u32,
    /// Track position the counters started at (after a seek).
    base_secs: u32,
}

impl Active {
    /// Stop the callback and the decode thread; returns the converted
    /// stream, positioned after the last sample decoded.
    fn shut_down(mut self) -> Option<Converted> {
        let _ = self.stream.pause();
        self.shared.stop.store(true, Ordering::Release);
        let handle = self.decode.take()?;
        handle.thread().unpark();
        handle.join().ok()
    }
}

/// Audio backend with a copy-only real-time callback. Opens the output device
/// lazily, on the first [`AudioBackend::play_stream`].
pub struct LeanBackend {
    active: Option<Active>,
    volume: f32,
    playing: bool,
}

impl Default for LeanBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl LeanBackend {
    pub fn new() -> Self {
        Self {
            active: None,
            volume: 0.8,
            playing: false,
        }
    }

    /// Load `source` at track position `base_secs`, playing or paused.
    fn start(&mut self, source: Converted, base_secs: u32, play: bool) -> Result<(), PlaybackError> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or(PlaybackError::BackendUnavailable)?;
        let config = device
            .default_output_config()
            .map_err(|_| PlaybackError::BackendUnavailable)?;
        let rate = config.sample_rate();
        let channels = config.channels();
        let (Some(_), Some(channels_nz)) = (NonZero::new(rate), NonZero::new(channels))
        else {
            return Err(PlaybackError::BackendUnavailable);
        };
        let samples_per_sec = rate as usize * usize::from(channels);
        let (mut producer, mut consumer) =
            rtrb::RingBuffer::<f32>::new((samples_per_sec as f32 * tune("LEAN_RING", RING_SECS)) as usize);
        let shared = Arc::new(Shared {
            volume: AtomicU32::new(self.volume.to_bits()),
            played_frames: AtomicU64::new(0),
            decoded_all: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            stop: AtomicBool::new(false),
        });

        // Real-time callback: copy, scale, count. Nothing else.
        let cb = Arc::clone(&shared);
        let ch = u64::from(channels);
        let frames = tune("LEAN_FRAMES", DEVICE_FRAMES as f32) as u32;
        let buffer_size = match config.buffer_size() {
            cpal::SupportedBufferSize::Range { min, max } if frames > 0 && min <= max => {
                cpal::BufferSize::Fixed(frames.clamp(*min, *max))
            }
            _ => cpal::BufferSize::Default,
        };
        let stream_config = cpal::StreamConfig {
            channels,
            sample_rate: rate,
            buffer_size,
        };
        let stream = device
            .build_output_stream(
                &stream_config,
                move |out: &mut [f32], _| {
                    let volume = f32::from_bits(cb.volume.load(Ordering::Relaxed));
                    let n = out.len().min(consumer.slots());
                    // Whole frames only, so channels never swap on an underrun.
                    let n = n - n % ch as usize;
                    if let Ok(chunk) = consumer.read_chunk(n) {
                        let (a, b) = chunk.as_slices();
                        for (o, s) in out.iter_mut().zip(a.iter().chain(b)) {
                            *o = s * volume;
                        }
                        chunk.commit_all();
                    }
                    out[n..].fill(0.0);
                    cb.played_frames.fetch_add(n as u64 / ch, Ordering::Relaxed);
                    if n == 0 && cb.decoded_all.load(Ordering::Acquire) {
                        cb.finished.store(true, Ordering::Release);
                    }
                },
                |_| {},
                None,
            )
            .map_err(|_| PlaybackError::BackendUnavailable)?;

        // cpal starts a new stream by itself on macOS. The ring is still
        // empty here, so a paused start makes no sound.
        let started = if play { stream.play().is_ok() } else { stream.pause().is_ok() };
        if !started {
            return Err(PlaybackError::BackendUnavailable);
        }

        // Decode thread: keep the ring topped up in large batches.
        let dec = Arc::clone(&shared);
        let refill = (samples_per_sec as f32 * tune("LEAN_REFILL", REFILL_SECS)) as usize;
        // A converted batch can run a few frames over `refill`.
        let room = refill + 8 * usize::from(channels);
        let decode = std::thread::Builder::new()
            .name("audio-decode".into())
            .spawn(move || {
                // Match the device's channel count first (rarely needed);
                // the rate is converted below, a batch at a time.
                let mut source: Converted = if source.channels() == channels_nz {
                    source
                } else {
                    let from = source.sample_rate();
                    Box::new(UniformSourceIterator::new(source, channels_nz, from))
                };
                let mut resampler =
                    LinearResampler::new(source.sample_rate().get(), rate, usize::from(channels));
                let mut out = Vec::with_capacity(refill + 64);
                let mut ended = false;
                while !dec.stop.load(Ordering::Acquire) {
                    if producer.slots() >= room {
                        // Decode about `REFILL_SECS` of input, convert, push.
                        let want = resampler.input_samples_for(refill);
                        let before = resampler.pending();
                        resampler.extend(source.by_ref().take(want));
                        ended = resampler.pending() - before < want;
                        out.clear();
                        resampler.convert_into(&mut out, ended);
                        let n = out.len().min(producer.slots());
                        if let Ok(chunk) = producer.write_chunk_uninit(n) {
                            chunk.fill_from_iter(out[..n].iter().copied());
                        }
                        if ended {
                            dec.decoded_all.store(true, Ordering::Release);
                            break;
                        }
                        continue;
                    }
                    std::thread::park_timeout(Duration::from_millis(250));
                }
                let _ = ended;
                source
            })
            .map_err(|_| PlaybackError::BackendUnavailable)?;

        self.active = Some(Active {
            stream,
            shared,
            decode: Some(decode),
            rate,
            base_secs,
        });
        self.playing = play;
        Ok(())
    }

    fn drop_active(&mut self) {
        if let Some(active) = self.active.take() {
            drop(active.shut_down());
        }
        self.playing = false;
    }
}

impl AudioBackend for LeanBackend {
    fn play_stream(&mut self, ticket: &StreamTicket) -> Result<(), PlaybackError> {
        if !ticket.stream_url().starts_with("https://") {
            return Err(PlaybackError::Transport);
        }
        self.drop_active();
        let stream = HttpAudioStream::new(
            ticket.stream_url().to_string(),
            ticket.user_agent(),
            ticket.prefetched(),
        )?;
        let decoder = TrackDecoder::new(stream)?;
        self.start(Box::new(decoder), 0, true)
    }

    fn pause(&mut self) {
        if let Some(active) = &self.active {
            if self.playing {
                let _ = active.stream.pause();
                self.playing = false;
            }
        }
    }

    fn resume(&mut self) {
        if let Some(active) = &self.active {
            if !self.playing && active.stream.play().is_ok() {
                self.playing = true;
            }
        }
    }

    fn stop(&mut self) {
        self.drop_active();
    }

    fn seek(&mut self, secs: u32) {
        let Some(active) = self.active.take() else {
            return;
        };
        let was_playing = self.playing;
        let fallback = self.position_secs_of(&active);
        let Some(mut source) = active.shut_down() else {
            self.playing = false;
            return;
        };
        let base = match source.try_seek(Duration::from_secs(u64::from(secs))) {
            Ok(()) => secs,
            // A failed seek leaves the stream anywhere, even at its end,
            // which would skip the song: go back to where it was.
            Err(_) => {
                let _ = source.try_seek(Duration::from_secs(u64::from(fallback)));
                fallback
            }
        };
        if self.start(source, base, was_playing).is_err() {
            self.playing = false;
        }
    }

    fn set_volume(&mut self, volume: f32) {
        self.volume = clamp_volume(volume);
        if let Some(active) = &self.active {
            active
                .shared
                .volume
                .store(self.volume.to_bits(), Ordering::Relaxed);
        }
    }

    fn position_secs(&self) -> u32 {
        self.active.as_ref().map_or(0, |a| self.position_secs_of(a))
    }

    fn is_finished(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.shared.finished.load(Ordering::Acquire))
    }
}

/// Linear-interpolation sample-rate converter over interleaved slices: the
/// same math as rodio's `SampleRateConverter`, done a batch at a time
/// instead of through a per-sample iterator chain.
struct LinearResampler {
    /// Input frames advanced per output frame.
    step: f64,
    channels: usize,
    /// Interleaved input not yet fully consumed.
    input: Vec<f32>,
    /// Position of the next output frame, in input frames from `input[0]`.
    pos: f64,
}

impl LinearResampler {
    fn new(from_rate: u32, to_rate: u32, channels: usize) -> Self {
        Self {
            step: f64::from(from_rate) / f64::from(to_rate.max(1)),
            channels: channels.max(1),
            input: Vec::new(),
            pos: 0.0,
        }
    }

    /// Input samples to decode to produce about `out_samples` output samples.
    fn input_samples_for(&self, out_samples: usize) -> usize {
        let frames = (out_samples / self.channels) as f64 * self.step;
        (frames.ceil() as usize + 1) * self.channels
    }

    fn pending(&self) -> usize {
        self.input.len()
    }

    fn extend(&mut self, samples: impl Iterator<Item = f32>) {
        self.input.extend(samples);
    }

    /// Convert what the buffered input allows into `out`. Keeps the last
    /// frame for interpolating across batches, unless `last` is set.
    fn convert_into(&mut self, out: &mut Vec<f32>, last: bool) {
        let ch = self.channels;
        let frames = self.input.len() / ch;
        if (self.step - 1.0).abs() < f64::EPSILON {
            out.extend_from_slice(&self.input[..frames * ch]);
            self.input.drain(..frames * ch);
            return;
        }
        loop {
            let i = self.pos as usize;
            if i + 1 >= frames {
                if last && i < frames {
                    out.extend_from_slice(&self.input[i * ch..(i + 1) * ch]);
                    self.pos += self.step;
                    continue;
                }
                break;
            }
            let f = (self.pos - i as f64) as f32;
            let (a, b) = (&self.input[i * ch..(i + 1) * ch], &self.input[(i + 1) * ch..(i + 2) * ch]);
            out.extend(a.iter().zip(b).map(|(a, b)| a + (b - a) * f));
            self.pos += self.step;
        }
        let used = (self.pos as usize).min(frames);
        self.input.drain(..used * ch);
        self.pos -= used as f64;
    }
}

impl LeanBackend {
    fn position_secs_of(&self, active: &Active) -> u32 {
        let frames = active.shared.played_frames.load(Ordering::Relaxed);
        let secs = frames / u64::from(active.rate.max(1));
        active
            .base_secs
            .saturating_add(secs.min(u64::from(u32::MAX)) as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ramp(frames: usize) -> Vec<f32> {
        (0..frames).flat_map(|i| [i as f32, -(i as f32)]).collect()
    }

    #[test]
    fn resampler_matches_rate_ratio_and_interpolates_linearly() {
        let mut r = LinearResampler::new(44_100, 48_000, 2);
        r.extend(ramp(44_100).into_iter());
        let mut out = Vec::new();
        r.convert_into(&mut out, true);
        // One second in, one second out (± a frame).
        assert!((out.len() as i64 / 2 - 48_000).abs() <= 1, "{}", out.len());
        // A ramp stays a ramp: frame k sits at k * 44100/48000.
        for k in [0usize, 1, 1000, 47_000] {
            let want = k as f32 * 44_100.0 / 48_000.0;
            assert!((out[k * 2] - want).abs() < 1e-2, "frame {k}: {} vs {want}", out[k * 2]);
            assert!((out[k * 2 + 1] + want).abs() < 1e-2);
        }
    }

    #[test]
    fn resampler_batches_join_seamlessly() {
        let input = ramp(10_000);
        let mut whole = LinearResampler::new(44_100, 48_000, 2);
        whole.extend(input.iter().copied());
        let mut a = Vec::new();
        whole.convert_into(&mut a, true);

        let mut parts = LinearResampler::new(44_100, 48_000, 2);
        let mut b = Vec::new();
        for (n, chunk) in input.chunks(2 * 777).enumerate() {
            parts.extend(chunk.iter().copied());
            parts.convert_into(&mut b, (n + 1) * 2 * 777 >= input.len());
        }
        assert_eq!(a.len(), b.len());
        assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-3));
    }

    #[test]
    fn resampler_passes_equal_rates_through() {
        let mut r = LinearResampler::new(48_000, 48_000, 2);
        r.extend(ramp(100).into_iter());
        let mut out = Vec::new();
        r.convert_into(&mut out, true);
        assert_eq!(out, ramp(100));
    }

    /// Plays a real file through the default output device at zero volume,
    /// streamed from a local range server. Needs audio hardware, so it is
    /// ignored by default:
    ///
    /// `LEAN_TEST_FILE=song.m4a cargo test --release lean_ -- --ignored --nocapture`
    #[test]
    #[ignore = "needs an audio device and LEAN_TEST_FILE"]
    fn lean_plays_pauses_seeks_and_finishes() {
        let Ok(path) = std::env::var("LEAN_TEST_FILE") else {
            return;
        };
        let data = std::fs::read(path).unwrap();
        let (url, _) = super::super::backend::tests::range_server(data);
        let open = |url: &str| {
            let stream = HttpAudioStream::new(url.to_string(), "test", bytes::Bytes::new()).unwrap();
            Box::new(TrackDecoder::new(stream).unwrap()) as Converted
        };
        let mut b = LeanBackend::new();
        b.set_volume(0.0);
        b.start(open(&url), 0, true).unwrap();
        b.set_volume(0.0);
        let hold: u64 = std::env::var("LEAN_TEST_HOLD").ok().and_then(|v| v.parse().ok()).unwrap_or(3);
        std::thread::sleep(Duration::from_secs(hold));
        let p = b.position_secs();
        eprintln!("played {hold}s -> position {p}");
        assert!(p + 1 >= hold as u32 && p <= hold as u32 + 1, "position {p}");

        b.pause();
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(b.position_secs(), p, "paused position must not move");
        b.seek(60);
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(b.position_secs(), 60, "a paused seek must stay paused");
        b.resume();

        // Back over more than the decoder's buffers: the song must go on.
        b.seek(5);
        std::thread::sleep(Duration::from_millis(1200));
        let p = b.position_secs();
        assert!((5..=7).contains(&p), "position after seeking back {p}");
        assert!(!b.is_finished(), "seeking back ended the song");

        b.seek(170);
        std::thread::sleep(Duration::from_millis(1200));
        let p = b.position_secs();
        eprintln!("after seek to 170 -> {p}");
        assert!((170..=172).contains(&p), "position after seek {p}");

        // The test file is 180 s long: it ends within ~10 s.
        let t = std::time::Instant::now();
        while !b.is_finished() && t.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(200));
        }
        assert!(b.is_finished(), "track should finish");
        eprintln!("finished at {}", b.position_secs());
        b.stop();
        assert_eq!(b.position_secs(), 0);
    }
}
