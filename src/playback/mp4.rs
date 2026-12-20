//! Finds audio frames in YouTube's MP4 files.
//!
//! They're fragmented (DASH): `ftyp`, `moov` (the codec settings), `sidx` (where
//! each few seconds of audio sit in the file), then `moof` + `mdat` pairs. With
//! the index, any moment of the song is one lookup away.
//!
//! Everything here comes from the network: every read is bounds-checked, and
//! anything unexpected is `None`.

/// Reads big-endian fields from a slice.
#[derive(Clone, Copy)]
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn uint(&mut self, bytes: usize) -> Option<u64> {
        Some(self.take(bytes)?.iter().fold(0, |n, b| n << 8 | u64::from(*b)))
    }

    fn u32(&mut self) -> Option<u32> {
        self.uint(4).map(|n| n as u32)
    }

    /// Version and flags of a "full" box.
    fn version_flags(&mut self) -> Option<(u8, u32)> {
        let word = self.u32()?;
        Some(((word >> 24) as u8, word & 0xff_ffff))
    }

    /// The boxes one after another.
    fn boxes(self) -> impl Iterator<Item = ([u8; 4], Fields<'a>)> {
        let mut rest = self;
        std::iter::from_fn(move || {
            let header = BoxHeader::parse(rest.0)?;
            let body = rest.take(usize::try_from(header.len).ok()?)?;
            Some((header.kind, Fields(body.get(header.header_len..)?)))
        })
    }

    fn find(self, kind: &[u8; 4]) -> Option<Fields<'a>> {
        self.boxes().find(|(k, _)| k == kind).map(|(_, body)| body)
    }
}

pub(super) struct BoxHeader {
    pub kind: [u8; 4],
    /// Length with the header.
    pub len: u64,
    header_len: usize,
}

impl BoxHeader {
    /// Most bytes a header takes.
    pub(super) const MAX: usize = 16;

    pub(super) fn parse(bytes: &[u8]) -> Option<Self> {
        let mut fields = Fields(bytes);
        let short = u64::from(fields.u32()?);
        let kind = fields.take(4)?.try_into().ok()?;
        let (len, header_len) = if short == 1 { (fields.uint(8)?, 16) } else { (short, 8) };
        (len >= header_len as u64).then_some(Self { kind, len, header_len })
    }
}

/// What `moov` tells about the audio track.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Track {
    /// Time units per second.
    pub timescale: u32,
    /// The decoder's settings (AudioSpecificConfig).
    pub config: Vec<u8>,
    default_duration: u32,
    default_size: u32,
}

impl Track {
    /// From a whole `moov` box.
    pub(super) fn parse(moov: &[u8]) -> Option<Self> {
        let moov = Fields(moov).find(b"moov")?;
        let (timescale, config) = moov
            .boxes()
            .filter(|(kind, _)| kind == b"trak")
            .find_map(|(_, trak)| audio_track(trak))?;
        let trex = moov.find(b"mvex").and_then(|mvex| mvex.find(b"trex"));
        let (default_duration, default_size) = trex.and_then(track_defaults).unwrap_or((0, 0));
        Some(Self { timescale, config, default_duration, default_size })
    }
}

fn audio_track(trak: Fields<'_>) -> Option<(u32, Vec<u8>)> {
    let mdia = trak.find(b"mdia")?;
    let mut mdhd = mdia.find(b"mdhd")?;
    let (version, _) = mdhd.version_flags()?;
    mdhd.take(if version == 1 { 16 } else { 8 })?; // creation, modification
    let timescale = mdhd.u32().filter(|t| *t > 0)?;

    let mut stsd = mdia.find(b"minf")?.find(b"stbl")?.find(b"stsd")?;
    stsd.take(8)?; // version, flags, entry count
    let mut entry = stsd.find(b"mp4a")?;
    entry.take(28)?; // the fixed fields of an audio sample entry
    let mut esds = entry.find(b"esds")?;
    esds.take(4)?;
    Some((timescale, decoder_config(esds)?.to_vec()))
}

fn track_defaults(mut trex: Fields<'_>) -> Option<(u32, u32)> {
    trex.take(12)?; // version, track id, description index
    Some((trex.u32()?, trex.u32()?))
}

/// The AudioSpecificConfig inside `esds`' nested descriptors.
fn decoder_config(mut fields: Fields<'_>) -> Option<&[u8]> {
    loop {
        let tag = fields.uint(1)?;
        // Seven bits a byte, until one without the top bit.
        let mut len = 0usize;
        loop {
            let byte = fields.uint(1)? as usize;
            len = len << 7 | (byte & 0x7f);
            if byte & 0x80 == 0 {
                break;
            }
        }
        match tag {
            // ES descriptor: id, then flags for optional fields YouTube omits.
            3 => {
                fields.take(2)?;
                if fields.uint(1)? & 0xe0 != 0 {
                    return None;
                }
            }
            // Decoder config: object type, stream type, buffer size, bitrates.
            4 => {
                fields.take(13)?;
            }
            5 => return fields.take(len),
            _ => {
                fields.take(len)?;
            }
        }
    }
}

/// A few seconds of the song: one `moof` + `mdat` pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Segment {
    /// Where it sits in the file.
    pub offset: u64,
    pub len: u64,
    /// Its time, in the track's units.
    pub start: u64,
    pub duration: u64,
}

/// The index from a whole `sidx` box that ends at byte `end` of the file.
pub(super) fn segments(sidx: &[u8], end: u64, timescale: u32) -> Option<Vec<Segment>> {
    let mut sidx = Fields(sidx).find(b"sidx")?;
    let (version, _) = sidx.version_flags()?;
    sidx.take(4)?; // reference id
    let scale = u128::from(sidx.u32().filter(|t| *t > 0)?);
    let wide = if version == 0 { 4 } else { 8 };
    let mut time = sidx.uint(wide)?;
    let mut offset = end.checked_add(sidx.uint(wide)?)?;
    sidx.take(2)?;
    let count = sidx.uint(2)?;
    let units = |t: u64| u64::try_from(u128::from(t) * u128::from(timescale) / scale).ok();
    let mut segments = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let reference = sidx.u32()?;
        // The top bit marks an index of indexes, which YouTube doesn't use.
        if reference >> 31 != 0 {
            return None;
        }
        let duration = u64::from(sidx.u32()?);
        sidx.take(4)?;
        let next = time.checked_add(duration)?;
        let start = units(time)?;
        segments.push(Segment {
            offset,
            len: u64::from(reference),
            start,
            duration: units(next)?.checked_sub(start)?,
        });
        offset = offset.checked_add(u64::from(reference))?;
        time = next;
    }
    (!segments.is_empty()).then_some(segments)
}

/// One encoded audio frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Frame {
    pub offset: u64,
    pub len: u32,
    /// In the track's units.
    pub start: u64,
}

/// The frames a whole `moof` box at byte `at` of the file describes.
pub(super) fn frames(moof: &[u8], at: u64, track: &Track) -> Option<Vec<Frame>> {
    let traf = Fields(moof).find(b"moof")?.find(b"traf")?;
    let mut tfhd = traf.find(b"tfhd")?;
    let (_, flags) = tfhd.version_flags()?;
    tfhd.take(4)?; // track id
    let mut optional = |bit: u32, bytes: usize| -> Option<Option<u64>> {
        if flags & bit == 0 { Some(None) } else { tfhd.uint(bytes).map(Some) }
    };
    let base = optional(0x1, 8)?.unwrap_or(at);
    optional(0x2, 4)?;
    let duration = optional(0x8, 4)?.unwrap_or(u64::from(track.default_duration));
    let size = optional(0x10, 4)?.unwrap_or(u64::from(track.default_size));

    let mut tfdt = traf.find(b"tfdt")?;
    let (version, _) = tfdt.version_flags()?;
    let mut time = tfdt.uint(if version == 0 { 4 } else { 8 })?;

    let mut frames = Vec::new();
    let mut offset = base;
    for (_, mut trun) in traf.boxes().filter(|(kind, _)| kind == b"trun") {
        let (_, flags) = trun.version_flags()?;
        let count = trun.u32()?;
        if flags & 0x1 != 0 {
            // Signed, from the base.
            offset = base.checked_add_signed(i64::from(trun.u32()? as i32))?;
        }
        if flags & 0x4 != 0 {
            trun.take(4)?;
        }
        for _ in 0..count {
            let mut field = |bit: u32| -> Option<Option<u64>> {
                if flags & bit == 0 { Some(None) } else { trun.uint(4).map(Some) }
            };
            let duration = field(0x100)?.unwrap_or(duration);
            let len = field(0x200)?.unwrap_or(size);
            field(0x400)?;
            field(0x800)?;
            // No frame is empty; this also bounds a made-up count.
            if len == 0 || frames.len() > 100_000 {
                return None;
            }
            frames.push(Frame { offset, len: len as u32, start: time });
            offset = offset.checked_add(len)?;
            time = time.checked_add(duration)?;
        }
    }
    Some(frames)
}
