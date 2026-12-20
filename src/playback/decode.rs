//! Turns the current song's bytes into samples, from any moment of it.

use std::sync::Arc;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CodecParameters, Decoder, DecoderOptions, CODEC_TYPE_AAC};
use symphonia::core::errors::Error;
use symphonia::core::formats::Packet;
use symphonia::default::codecs::AacDecoder;

use super::mp4::{frames, segments, BoxHeader, Frame, Segment, Track};
use super::stream::{Halt, Request, SongStream};
use super::PlaybackError;

const BROKEN: Halt = Halt::Failed(PlaybackError::Transport);
/// Larger boxes than any real header; a wrong length must not allocate more.
const MAX_HEADER: u64 = 1024 * 1024;
/// Largest AAC frame there is: 6144 bits for each of up to 8 channels.
const MAX_FRAME: u32 = 6144;

/// Interleaved samples from one frame.
pub(super) struct Samples<'a> {
    pub rate: u32,
    pub channels: usize,
    pub samples: &'a [f32],
}

pub(super) struct TrackDecoder {
    stream: Arc<SongStream>,
    track: Track,
    segments: Vec<Segment>,
    codec: AacDecoder,
    /// The segment `frames` belongs to.
    segment: usize,
    frames: Vec<Frame>,
    /// Next of `frames` to decode.
    next: usize,
    /// Time units to drop from what comes next, so that a seek is exact.
    skip: u64,
    samples: Vec<f32>,
}

impl TrackDecoder {
    /// Read the song's header and index.
    pub(super) fn open(stream: &Arc<SongStream>, request: Request) -> Result<Self, Halt> {
        let mut at = 0;
        let mut track = None;
        loop {
            let (header, next) = read_header(stream, request, at)?;
            match &header.kind {
                b"moov" => {
                    let moov = read_box(stream, request, at, &header)?;
                    track = Some(Track::parse(&moov).ok_or(BROKEN)?);
                }
                b"sidx" => {
                    let track = track.ok_or(BROKEN)?;
                    let sidx = read_box(stream, request, at, &header)?;
                    let segments = segments(&sidx, next, track.timescale).ok_or(BROKEN)?;
                    let mut params = CodecParameters::new();
                    params
                        .for_codec(CODEC_TYPE_AAC)
                        .with_extra_data(track.config.clone().into_boxed_slice());
                    let codec = AacDecoder::try_new(&params, &DecoderOptions::default());
                    return Ok(Self {
                        stream: Arc::clone(stream),
                        segment: segments.len(),
                        frames: Vec::new(),
                        next: 0,
                        skip: 0,
                        samples: Vec::new(),
                        codec: codec.map_err(|_| BROKEN)?,
                        track,
                        segments,
                    });
                }
                // Audio before an index: not a file this can jump around in.
                b"moof" | b"mdat" => return Err(BROKEN),
                _ => {}
            }
            at = next;
        }
    }

    fn units(&self, ms: u32) -> u64 {
        u64::from(ms) * u64::from(self.track.timescale) / 1000
    }

    /// The segment playing at `time`.
    fn segment_at(&self, time: u64) -> usize {
        self.segments.partition_point(|s| s.start <= time).saturating_sub(1)
    }

    /// Get what playing from `ms` needs on its way; whether it's all here.
    pub(super) fn prepare(&self, ms: u32) -> bool {
        let time = self.units(ms);
        let segment = self.segments[self.segment_at(time)];
        let into = time.saturating_sub(segment.start).min(segment.duration);
        let within = segment.len * into / segment.duration.max(1);
        self.stream.expect(segment.offset, segment.offset + within)
    }

    /// Continue from `ms`, to the sample.
    pub(super) fn seek(&mut self, request: Request, ms: u32) -> Result<(), Halt> {
        let time = self.units(ms);
        // Each frame overlaps the one before, so decode a little ahead of the
        // target to have it whole: 50 ms is at least two frames.
        let from = time.saturating_sub(u64::from(self.track.timescale / 20));
        let segment = self.segment_at(from);
        if segment != self.segment {
            self.load_segment(request, segment)?;
        }
        self.next = self.frames.partition_point(|f| f.start <= from).saturating_sub(1);
        let start = self.frames.get(self.next).map_or(from, |f| f.start);
        self.skip = time.saturating_sub(start);
        self.codec.reset();
        Ok(())
    }

    fn load_segment(&mut self, request: Request, index: usize) -> Result<(), Halt> {
        // An interrupted load must not pass for the old segment.
        self.segment = self.segments.len();
        let mut at = self.segments[index].offset;
        loop {
            let (header, next) = read_header(&self.stream, request, at)?;
            if &header.kind == b"moof" {
                let moof = read_box(&self.stream, request, at, &header)?;
                self.frames = frames(&moof, at, &self.track).ok_or(BROKEN)?;
                self.next = 0;
                self.segment = index;
                return Ok(());
            }
            if &header.kind == b"mdat" {
                return Err(BROKEN);
            }
            at = next;
        }
    }

    /// Decode the next frame; `None` at the end of the song. Call after a
    /// [`TrackDecoder::seek`].
    pub(super) fn decode(&mut self, request: Request) -> Result<Option<Samples<'_>>, Halt> {
        loop {
            let Some(frame) = self.frames.get(self.next).copied() else {
                if self.segment + 1 >= self.segments.len() {
                    return Ok(None);
                }
                self.load_segment(request, self.segment + 1)?;
                continue;
            };
            if frame.len > MAX_FRAME {
                return Err(BROKEN);
            }
            let mut data = vec![0; frame.len as usize];
            self.stream.read(request, frame.offset, &mut data)?;
            self.next += 1;
            let packet = Packet::new_from_boxed_slice(0, frame.start, 0, data.into_boxed_slice());
            let (spec, skipped) = match self.codec.decode(&packet) {
                Ok(decoded) if decoded.frames() > 0 => {
                    let spec = *decoded.spec();
                    let (rate, scale) = (u64::from(spec.rate), u64::from(self.track.timescale));
                    let skip = (self.skip * rate / scale).min(decoded.frames() as u64);
                    self.skip = self.skip.saturating_sub((skip * scale).div_ceil(rate.max(1)));
                    let mut buffer = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                    buffer.copy_interleaved_ref(decoded);
                    self.samples.clear();
                    self.samples.extend_from_slice(buffer.samples());
                    (spec, skip as usize * spec.channels.count())
                }
                // One bad frame is a click, not the end of the song.
                Ok(_) | Err(Error::DecodeError(_)) => continue,
                Err(_) => return Err(BROKEN),
            };
            if skipped < self.samples.len() {
                return Ok(Some(Samples {
                    rate: spec.rate,
                    channels: spec.channels.count(),
                    samples: &self.samples[skipped..],
                }));
            }
        }
    }
}

/// The box header at `at`, and where the next box starts.
fn read_header(stream: &Arc<SongStream>, request: Request, at: u64) -> Result<(BoxHeader, u64), Halt> {
    let mut bytes = [0; BoxHeader::MAX];
    stream.read(request, at, &mut bytes)?;
    let header = BoxHeader::parse(&bytes).ok_or(BROKEN)?;
    let next = at.checked_add(header.len).ok_or(BROKEN)?;
    Ok((header, next))
}

fn read_box(
    stream: &Arc<SongStream>,
    request: Request,
    at: u64,
    header: &BoxHeader,
) -> Result<Vec<u8>, Halt> {
    if header.len > MAX_HEADER {
        return Err(BROKEN);
    }
    let mut bytes = vec![0; header.len as usize];
    stream.read(request, at, &mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::super::stream::tests::serve;
    use super::*;

    /// 40 s of 16 kHz mono noise in 5 s fragments, laid out like YouTube's.
    const SONG: &[u8] = include_bytes!("testdata/noise-40s.m4a");
    const RATE: usize = 16_000;
    const FIRST: Request = Request { id: 1, at_ms: 0 };

    fn open() -> TrackDecoder {
        let (stream, _) = serve(SONG, FIRST);
        TrackDecoder::open(&stream, FIRST).unwrap()
    }

    /// Up to `count` samples from `ms` on.
    fn play(song: &mut TrackDecoder, ms: u32, count: usize) -> Vec<f32> {
        song.seek(FIRST, ms).unwrap();
        let mut out = Vec::new();
        while out.len() < count {
            let Some(decoded) = song.decode(FIRST).unwrap() else { break };
            assert_eq!((decoded.rate, decoded.channels), (RATE as u32, 1));
            out.extend_from_slice(decoded.samples);
        }
        out.truncate(count);
        out
    }

    #[test]
    fn the_whole_song_decodes() {
        let secs = play(&mut open(), 0, usize::MAX).len() as f64 / RATE as f64;
        assert!((39.9..40.2).contains(&secs), "{secs}");
    }

    #[test]
    fn a_jump_lands_on_exactly_the_samples_that_play_there() {
        let mut song = open();
        let whole = play(&mut song, 0, usize::MAX);
        // Back, forth, inside a fragment, on its edges and at the ends.
        for ms in [38_000, 2_000, 30_123, 0, 5_000, 4_999, 5_061, 12, 39_900, 20_480] {
            let heard = play(&mut song, ms, 4_000);
            let at = ms as usize * RATE / 1000;
            let expected = &whole[at..(at + 4_000).min(whole.len())];
            assert_eq!(heard.len(), expected.len(), "at {ms} ms");
            let worst = heard.iter().zip(expected).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(worst < 1e-5, "{worst} off at {ms} ms");
        }
    }

    #[test]
    fn past_the_end_there_is_nothing_and_back_is_fine() {
        let mut song = open();
        assert!(play(&mut song, 90_000, 10).is_empty());
        assert_eq!(play(&mut song, 1_000, 10).len(), 10);
    }

    #[test]
    fn a_damaged_file_is_an_error_not_a_crash() {
        // Cut short, or with one header byte changed.
        for cut in [7, 100, 700, 845, 2_000] {
            let (stream, _) = serve(&SONG[..cut], FIRST);
            if let Ok(mut song) = TrackDecoder::open(&stream, FIRST) {
                assert_eq!(song.seek(FIRST, 39_000), Err(BROKEN), "cut at {cut}");
            }
        }
        for at in (0..1_300).step_by(7) {
            let mut song = SONG.to_vec();
            song[at] ^= 0xff;
            let (stream, _) = serve(&song, FIRST);
            if let Ok(mut song) = TrackDecoder::open(&stream, FIRST) {
                let _ = song.seek(FIRST, 1_000);
                while let Ok(Some(_)) = song.decode(FIRST) {}
            }
        }
    }
}
