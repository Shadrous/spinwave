//! Decodes a streamed track for the [lean backend](super::lean).
//!
//! rodio's decoder must be told up front whether a stream can seek. Saying yes
//! makes the MP4 reader visit every fragment before the first sample, which
//! downloads the whole song; saying no makes any jump back end the song: the
//! reader reports no more samples, as if it had finished. This decoder opens
//! the stream as unseekable and allows seeking from then on.

use std::io::{Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rodio::source::SeekError;
use rodio::{ChannelCount, SampleRate, Source};
use symphonia::core::audio::{SampleBuffer, SignalSpec};
use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error;
use symphonia::core::formats::{FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::units::TimeBase;

use super::PlaybackError;

struct Media<T> {
    inner: T,
    opened: Arc<AtomicBool>,
}

impl<T: Read> Read for Media<T> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.inner.read(buf)
    }
}

impl<T: Seek> Seek for Media<T> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.inner.seek(to)
    }
}

impl<T: Read + Seek + Send + Sync> MediaSource for Media<T> {
    fn is_seekable(&self) -> bool {
        self.opened.load(Ordering::Relaxed)
    }

    fn byte_len(&self) -> Option<u64> {
        None
    }
}

/// One audio track as interleaved samples.
pub(super) struct TrackDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
    spec: SignalSpec,
    samples: Vec<f32>,
    /// Next sample of `samples` to hand out.
    at: usize,
}

impl TrackDecoder {
    pub(super) fn new(stream: impl Read + Seek + Send + Sync + 'static) -> Result<Self, PlaybackError> {
        Self::open(stream).map_err(|_| PlaybackError::Transport)
    }

    fn open(stream: impl Read + Seek + Send + Sync + 'static) -> Result<Self, Error> {
        let opened = Arc::new(AtomicBool::new(false));
        let media = Media { inner: stream, opened: opened.clone() };
        let stream = MediaSourceStream::new(Box::new(media), Default::default());
        let format = symphonia::default::get_probe()
            .format(&Default::default(), stream, &Default::default(), &Default::default())?
            .format;
        opened.store(true, Ordering::Relaxed);
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or(Error::Unsupported("no audio track"))?;
        let mut this = Self {
            decoder: symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())?,
            track_id: track.id,
            time_base: track.codec_params.time_base,
            spec: SignalSpec::new(0, Default::default()),
            samples: Vec::new(),
            at: 0,
            format,
        };
        this.decode_packet()?;
        if this.spec.rate == 0 || this.spec.channels.count() == 0 {
            return Err(Error::Unsupported("no audio format"));
        }
        Ok(this)
    }

    /// Replace `samples` with the next packet's. Broken packets are skipped.
    fn decode_packet(&mut self) -> Result<(), Error> {
        loop {
            let packet = self.format.next_packet()?;
            if packet.track_id() != self.track_id {
                continue;
            }
            let decoded = match self.decoder.decode(&packet) {
                Ok(decoded) if decoded.frames() > 0 => decoded,
                Ok(_) | Err(Error::DecodeError(_)) => continue,
                Err(e) => return Err(e),
            };
            self.spec = *decoded.spec();
            let mut buffer = SampleBuffer::<f32>::new(decoded.capacity() as u64, self.spec);
            buffer.copy_interleaved_ref(decoded);
            self.samples.clear();
            self.samples.extend_from_slice(buffer.samples());
            self.at = 0;
            return Ok(());
        }
    }

    fn seek_to(&mut self, to: Duration) -> Result<(), Error> {
        let to = SeekTo::Time { time: to.into(), track_id: Some(self.track_id) };
        let found = self.format.seek(SeekMode::Accurate, to)?;
        self.decoder.reset();
        self.decode_packet()?;
        // The reader lands on a packet boundary; drop what's before the target.
        if let Some(base) = self.time_base {
            let early = base.calc_time(found.required_ts.saturating_sub(found.actual_ts));
            let frames = Duration::from(early).as_secs_f64() * f64::from(self.spec.rate);
            let samples = frames as usize * self.spec.channels.count();
            self.by_ref().take(samples).for_each(drop);
        }
        Ok(())
    }
}

impl Iterator for TrackDecoder {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.at >= self.samples.len() {
            self.decode_packet().ok()?;
        }
        let sample = *self.samples.get(self.at)?;
        self.at += 1;
        Some(sample)
    }
}

impl Source for TrackDecoder {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        ChannelCount::new(self.spec.channels.count() as u16).unwrap_or(ChannelCount::MIN)
    }

    fn sample_rate(&self) -> SampleRate {
        SampleRate::new(self.spec.rate).unwrap_or(SampleRate::MIN)
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }

    fn try_seek(&mut self, to: Duration) -> Result<(), SeekError> {
        self.seek_to(to).map_err(|e| SeekError::Other(Arc::new(e)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::backend::tests::range_server;
    use super::super::backend::HttpAudioStream;
    use super::*;

    /// 40 s of 16 kHz mono noise in 5 s fragments, laid out like YouTube's.
    const SONG: &[u8] = include_bytes!("testdata/noise-40s.m4a");
    const RATE: usize = 16_000;

    fn open() -> TrackDecoder {
        let (url, _) = range_server(SONG.to_vec());
        TrackDecoder::new(HttpAudioStream::new(url, "test", bytes::Bytes::new()).unwrap()).unwrap()
    }

    /// Seconds of audio left to play.
    fn rest(decoder: &mut TrackDecoder) -> f64 {
        decoder.by_ref().count() as f64 / RATE as f64
    }

    #[test]
    fn a_whole_song_decodes() {
        let left = rest(&mut open());
        assert!((39.9..40.2).contains(&left), "{left}");
    }

    #[test]
    fn seeking_back_and_forth_keeps_playing_from_there() {
        let mut song = open();
        // Far enough in that the start has left every buffer.
        assert_eq!(song.by_ref().take(38 * RATE).count(), 38 * RATE);
        for to in [2, 30, 0, 35, 12] {
            song.try_seek(Duration::from_secs(to)).unwrap();
            assert_eq!(song.by_ref().take(RATE).count(), RATE, "a second after {to}");
        }
        let left = rest(&mut song);
        assert!((26.9..27.2).contains(&left), "{left}");
    }

    #[test]
    fn a_seek_past_the_end_can_be_taken_back() {
        let mut song = open();
        assert!(song.try_seek(Duration::from_secs(90)).is_err());
        song.try_seek(Duration::from_secs(10)).unwrap();
        let left = rest(&mut song);
        assert!((29.9..30.2).contains(&left), "{left}");
    }

    #[test]
    fn a_seek_lands_on_the_same_samples_as_playing_there() {
        let played: Vec<f32> = open().skip(20 * RATE).take(RATE).collect();
        let mut song = open();
        song.try_seek(Duration::from_secs(20)).unwrap();
        let sought: Vec<f32> = song.take(RATE).collect();
        // The codec's overlap differs in the first packets after a jump.
        let after = 4096;
        let worst = played[after..].iter().zip(&sought[after..]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(worst < 1e-3, "{worst}");
    }
}
