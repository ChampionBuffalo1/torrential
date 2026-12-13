//! Cuts the fragmented MP4 one ffmpeg run writes to its pipe into the playlist's segments, and
//! checks each segment before it is served.
//!
//! A run writes one rendition, the picture or one audio track: `ftyp` and `moov`, then a `moof` and
//! an `mdat` for each fragment. A picture's fragments each start at a keyframe and an audio track's
//! each hold one AAC frame, so every segment start falls between two fragments. A fragment belongs
//! to the segment its first sample's time falls in, so every run cuts the same fragments into the
//! same segments, wherever it began.

use std::sync::Arc;

use super::boxes::{boxes, child, children, uint};

/// Bytes a box may hold. A picture's fragment is one keyframe gap, at most a few hundred MB for
/// two minutes of 4K; anything larger is not output the engine should keep in memory.
const LARGEST: u64 = 512 * 1024 * 1024;

/// How far before a segment's start a fragment may begin and still belong to it, in seconds.
///
/// Index times are whole milliseconds in Matroska, and ffmpeg rounds when it rescales a time to
/// the output's timescale, so a keyframe exactly on a start can read a millisecond or two before
/// it. The frame before a start sits a whole frame interval before it: 16.7 ms at 60 fps, 8.3 ms
/// at 120 fps, 21.3 ms for an AAC frame at 48 kHz, 10.7 ms at 96 kHz. 5 ms covers the rounding
/// with room to spare and stays under every one of those, so that frame is never counted in the
/// segment after it. 20 ms would be, at 60 fps.
pub const TOLERANCE: f64 = 0.005;
/// How far past its start a picture's segment may begin, in seconds. Apple's HLS authoring spec
/// lets a segment run 0.5 s over its target, and a keyframe never lands later than that.
const LATE_VIDEO: f64 = 0.5;
/// How far past its start a sound's segment may begin, in seconds: a few AAC frames.
const LATE_AUDIO: f64 = 0.1;
/// The flag of a sample a decoder cannot start at (`sample_is_non_sync_sample`, ISO/IEC 14496-12
/// 8.8.3.1).
const NOT_SYNC: u32 = 0x0001_0000;
/// Bytes of a sample description a mismatch shows in the log.
const SHOWN: usize = 256;

/// What a run writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
}

/// What the splitter found in more bytes from ffmpeg.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    /// The run's init segment, with every edit list removed.
    Init(Vec<u8>),
    /// Segment `n`, whole: every `moof` and `mdat` that belongs to it, in order.
    Segment { n: u32, bytes: Vec<u8> },
    /// The run passed segments `from..to` without writing any fragment for them.
    Skipped { from: u32, to: u32 },
}

/// Output that isn't the fragmented MP4 the splitter expects, with a message for the log.
#[derive(Debug, PartialEq, Eq)]
pub struct Broken(pub String);

/// Why a segment can't be served, for the log.
#[derive(Debug, PartialEq, Eq)]
pub struct Unfit(pub String);

/// Cuts one run's output into segments.
pub struct Splitter {
    /// Where each segment starts, in seconds.
    starts: Arc<[f64]>,
    /// The segment the run was started for. ffmpeg lands a little before it, and what comes
    /// before belongs to segments the run was not asked for.
    first: u32,
    /// Bytes read that are not yet a whole box.
    buffer: Vec<u8>,
    /// What came before the first `moof`, until it arrives.
    head: Vec<u8>,
    /// The init's tracks, from the first `moof` on.
    tracks: Option<Vec<Track>>,
    /// A `moof` waiting for its `mdat`.
    moof: Option<Waiting>,
    /// The segment being collected, and its bytes so far.
    collecting: Option<(u32, Vec<u8>)>,
}

/// A `moof` read, and the segment it belongs to.
struct Waiting {
    n: u32,
    time: f64,
    bytes: Vec<u8>,
}

impl Splitter {
    /// A splitter for a run started for segment `first`, of the segments that start at `starts`.
    pub fn new(starts: Arc<[f64]>, first: u32) -> Self {
        Self { starts, first, buffer: Vec::new(), head: Vec::new(), tracks: None, moof: None, collecting: None }
    }

    /// Takes the next bytes from ffmpeg's stdout, which may cut a box anywhere. After `Broken`,
    /// the run is of no more use, and the events of these bytes are lost with it.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<Event>, Broken> {
        let mut buffer = std::mem::take(&mut self.buffer);
        buffer.extend_from_slice(bytes);
        let mut events = Vec::new();
        let mut used = 0;
        let mut result = Ok(());
        while result.is_ok() {
            match whole(&buffer[used..]) {
                Ok(Some(size)) => {
                    result = self.take(&buffer[used..used + size], &mut events);
                    used += size;
                }
                Ok(None) => break,
                Err(broken) => result = Err(broken),
            }
        }
        buffer.drain(..used);
        self.buffer = buffer;
        result.map(|()| events)
    }

    /// ffmpeg exited cleanly: the segment being collected is whole. A run that wrote no fragment
    /// gives nothing.
    pub fn finish(&mut self) -> Result<Vec<Event>, Broken> {
        if !self.buffer.is_empty() {
            return Err(Broken(format!("ffmpeg's output ended {} bytes into a box", self.buffer.len())));
        }
        if self.moof.take().is_some() {
            return Err(Broken("ffmpeg's output ended on a moof without its mdat".to_string()));
        }
        Ok(self.collecting.take().map(|(n, bytes)| Event::Segment { n, bytes }).into_iter().collect())
    }

    /// Takes one whole box.
    fn take(&mut self, item: &[u8], events: &mut Vec<Event>) -> Result<(), Broken> {
        match item.get(4..8).unwrap_or_default() {
            b"moof" => self.moof(item, events),
            b"mdat" => self.mdat(item, events),
            _ if self.tracks.is_none() => {
                if self.head.len() + item.len() > LARGEST as usize {
                    return Err(Broken(format!("the init runs over {LARGEST} bytes")));
                }
                self.head.extend_from_slice(item);
                Ok(())
            }
            // An `mfra` or a `sidx` after the fragments holds nothing a segment needs.
            _ => Ok(()),
        }
    }

    fn moof(&mut self, item: &[u8], events: &mut Vec<Event>) -> Result<(), Broken> {
        if self.moof.is_some() {
            return Err(Broken("a moof came where the mdat of the one before should".to_string()));
        }
        if self.tracks.is_none() {
            let init = without_edits(&self.head).map_err(Broken)?;
            let tracks = tracks(&init).map_err(Broken)?;
            self.head = Vec::new();
            self.tracks = Some(tracks);
            events.push(Event::Init(init));
        }
        let Some(tracks) = &self.tracks else { return Err(Broken("the init was not read".to_string())) };
        let body = boxes(item).next().map(|(_, body)| body).ok_or_else(|| Broken("a moof cut short".to_string()))?;
        let fragment = fragment(body, tracks).map_err(Broken)?;
        let n = holding(&self.starts, fragment.time);
        self.moof = Some(Waiting { n, time: fragment.time, bytes: item.to_vec() });
        Ok(())
    }

    fn mdat(&mut self, item: &[u8], events: &mut Vec<Event>) -> Result<(), Broken> {
        let Some(moof) = self.moof.take() else {
            let place = if self.tracks.is_none() { "before the first moof" } else { "without a moof" };
            return Err(Broken(format!("an mdat {place}")));
        };
        if let Some((current, _)) = &self.collecting
            && moof.n < *current
        {
            return Err(Broken(format!(
                "a fragment at {:.3} s belongs to segment {}, after segment {current} began",
                moof.time, moof.n
            )));
        }
        if moof.n < self.first {
            return Ok(());
        }
        let n = moof.n;
        let mut bytes = moof.bytes;
        bytes.extend_from_slice(item);
        match self.collecting.take() {
            Some((current, mut collected)) if current == n => {
                collected.extend_from_slice(&bytes);
                self.collecting = Some((current, collected));
            }
            Some((current, collected)) => {
                events.push(Event::Segment { n: current, bytes: collected });
                if n > current + 1 {
                    events.push(Event::Skipped { from: current + 1, to: n });
                }
                self.collecting = Some((n, bytes));
            }
            None => {
                if n > self.first {
                    events.push(Event::Skipped { from: self.first, to: n });
                }
                self.collecting = Some((n, bytes));
            }
        }
        Ok(())
    }
}

/// The size of the box at the start of `data` once all of it is there, or `None` until then.
fn whole(data: &[u8]) -> Result<Option<usize>, Broken> {
    let Some(size) = data.get(..4).map(uint) else { return Ok(None) };
    let kind = || String::from_utf8_lossy(data.get(4..8).unwrap_or_default()).into_owned();
    let (head, size) = match size {
        0 => {
            return Err(Broken(format!(
                "a {} box that runs to the end of the output, which a pipe can't tell",
                kind()
            )));
        }
        1 => match data.get(8..16) {
            Some(large) => (16, uint(large)),
            None => return Ok(None),
        },
        size => (8, size),
    };
    if size < head {
        return Err(Broken(format!("a {} box of {size} bytes, shorter than its header", kind())));
    }
    if size > LARGEST {
        return Err(Broken(format!("a {} box of {size} bytes, over the {LARGEST} the engine reads", kind())));
    }
    // Under `LARGEST`, so it fits.
    let size = size as usize;
    Ok((data.len() >= size).then_some(size))
}

/// The segment a fragment starting at `time` seconds belongs to: the last that starts at or
/// before it, within `TOLERANCE`. A time before every start is the first segment's.
fn holding(starts: &[f64], time: f64) -> u32 {
    let after = starts.partition_point(|start| *start <= time + TOLERANCE);
    u32::try_from(after.saturating_sub(1)).unwrap_or(u32::MAX)
}

/// One track the init names.
struct Track {
    id: u32,
    /// Units of the track's times in a second.
    scale: u64,
    /// Its samples' flags where a fragment gives none, from its `trex`.
    flags: Option<u32>,
}

/// The tracks `init` names.
fn tracks(init: &[u8]) -> Result<Vec<Track>, String> {
    let moov = child(init, b"moov").ok_or("the init has no moov")?;
    let mut tracks = Vec::new();
    for trak in children(moov, b"trak") {
        let (id, scale) = identity(trak)?;
        let flags = child(moov, b"mvex")
            .into_iter()
            .flat_map(|mvex| children(mvex, b"trex"))
            .find(|trex| trex.get(4..8).map(uint) == Some(u64::from(id)))
            .and_then(|trex| trex.get(20..24))
            .map(|flags| uint(flags) as u32);
        tracks.push(Track { id, scale, flags });
    }
    if tracks.is_empty() {
        return Err("the init names no track".to_string());
    }
    Ok(tracks)
}

/// A `trak`'s track ID and timescale.
fn identity(trak: &[u8]) -> Result<(u32, u64), String> {
    let tkhd = child(trak, b"tkhd").ok_or("a trak without a tkhd")?;
    let id = versioned(tkhd, 12, 20).ok_or("a tkhd cut short")?;
    let mdhd = child(trak, b"mdia").and_then(|mdia| child(mdia, b"mdhd")).ok_or("a trak without an mdhd")?;
    let scale = versioned(mdhd, 12, 20).ok_or("an mdhd cut short")?;
    Ok((id as u32, scale))
}

/// The 32-bit field of a full box at `v0` in version 0, or at `v1` in version 1, whose times before
/// it are 64-bit.
fn versioned(body: &[u8], v0: usize, v1: usize) -> Option<u64> {
    let at = if *body.first()? == 1 { v1 } else { v0 };
    body.get(at..at + 4).map(uint)
}

/// What a `moof` says of its first track's fragment.
struct Fragment {
    /// Seconds at which its first sample is shown.
    time: f64,
    samples: u64,
    /// Whether a decoder can start at its first sample, when the boxes say.
    sync: Option<bool>,
}

/// Reads the fragment in the body of a `moof`. A run writes one track, so the first `traf` is all
/// of it.
fn fragment(moof: &[u8], tracks: &[Track]) -> Result<Fragment, String> {
    let traf = child(moof, b"traf").ok_or("a moof without a traf")?;
    let tfhd = child(traf, b"tfhd").ok_or("a traf without a tfhd")?;
    let id = tfhd.get(4..8).map(uint).ok_or("a tfhd cut short")?;
    let track = tracks
        .iter()
        .find(|track| u64::from(track.id) == id)
        .ok_or_else(|| format!("a fragment of track {id}, which the init does not name"))?;
    if track.scale == 0 {
        return Err(format!("track {id} has a timescale of 0"));
    }
    let tfdt = child(traf, b"tfdt").ok_or_else(|| format!("a fragment of track {id} without a tfdt"))?;
    let base = match tfdt.first().copied() {
        Some(1) => tfdt.get(4..12),
        _ => tfdt.get(4..8),
    }
    .map(uint)
    .ok_or("a tfdt cut short")?;
    let mut samples = 0;
    let mut first = None;
    for trun in children(traf, b"trun") {
        let count = trun.get(4..8).map(uint).ok_or("a trun cut short")?;
        if first.is_none() && count > 0 {
            first = Some(first_sample(trun)?);
        }
        samples += count;
    }
    let (offset, flags) = first.unwrap_or((0, None));
    let flags = flags.or_else(|| default_flags(tfhd)).or(track.flags);
    // With B-frames a keyframe is decoded before it is shown, and the playlist's starts are when
    // frames are shown.
    let time = (base as f64 + offset as f64) / track.scale as f64;
    Ok(Fragment { time, samples, sync: flags.map(|flags| flags & NOT_SYNC == 0) })
}

/// The first sample's composition offset in a `trun` that has samples, and its flags if the `trun`
/// gives them.
fn first_sample(trun: &[u8]) -> Result<(i64, Option<u32>), String> {
    let version = *trun.first().ok_or("an empty trun")?;
    let flags = trun.get(1..4).map(uint).ok_or("a trun cut short")?;
    let read =
        |at: usize| trun.get(at..at + 4).map(|field| uint(field) as u32).ok_or("a trun shorter than its flags say");
    // After the version, flags and sample count: the data offset, then the first sample's flags.
    let mut at = 8;
    if flags & 0x1 != 0 {
        at += 4;
    }
    let first_flags = if flags & 0x4 != 0 {
        at += 4;
        Some(read(at - 4)?)
    } else {
        None
    };
    // Then each sample's duration, size, flags and composition offset.
    if flags & 0x100 != 0 {
        at += 4;
    }
    if flags & 0x200 != 0 {
        at += 4;
    }
    let sample_flags = if flags & 0x400 != 0 {
        at += 4;
        Some(read(at - 4)?)
    } else {
        None
    };
    let offset = if flags & 0x800 != 0 {
        let raw = read(at)?;
        // Unsigned in version 0, signed in version 1.
        if version == 0 { i64::from(raw) } else { i64::from(raw as i32) }
    } else {
        0
    };
    Ok((offset, first_flags.or(sample_flags)))
}

/// The flags a `tfhd` gives its fragment's samples, if it does.
fn default_flags(tfhd: &[u8]) -> Option<u32> {
    let flags = tfhd.get(1..4).map(uint)?;
    if flags & 0x20 == 0 {
        return None;
    }
    // After the track ID: the base data offset, the sample description, duration and size.
    let at = 8 + [(0x1, 8), (0x2, 4), (0x8, 4), (0x10, 4)]
        .iter()
        .filter(|(flag, _)| flags & flag != 0)
        .map(|(_, size)| size)
        .sum::<usize>();
    tfhd.get(at..at + 4).map(|field| uint(field) as u32)
}

/// The boxes directly inside `data`, each as its type, the whole box and its contents. Unlike
/// `boxes`, bytes that are not whole boxes are an error.
fn parts(mut data: &[u8]) -> Result<Vec<(&[u8], &[u8], &[u8])>, String> {
    let mut found = Vec::new();
    while !data.is_empty() {
        let size = data.get(..4).map(uint).ok_or("a box cut short")?;
        let kind = data.get(4..8).ok_or("a box cut short")?;
        let (head, size) = match size {
            0 => (8, data.len() as u64),
            1 => (16, data.get(8..16).map(uint).ok_or("a box cut short")?),
            size => (8, size),
        };
        let size = usize::try_from(size).ok().filter(|size| *size >= head && *size <= data.len()).ok_or_else(|| {
            format!("a {} box of {size} bytes, which is not what follows", String::from_utf8_lossy(kind))
        })?;
        found.push((kind, &data[..size], &data[head..size]));
        data = &data[size..];
    }
    Ok(found)
}

/// A box of type `kind` holding `body`.
fn wrap(kind: &[u8; 4], body: &[u8]) -> Result<Vec<u8>, String> {
    let size =
        u32::try_from(body.len() + 8).map_err(|_| format!("a {} box over 4 GiB", String::from_utf8_lossy(kind)))?;
    Ok([&size.to_be_bytes()[..], kind, body].concat())
}

/// `head` with every `trak`'s edit list removed. Timing comes from each fragment's `tfdt`, which
/// `-copyts` keeps on the file's clock. ffmpeg writes an edit list for AAC priming and for the
/// delay of B-frames, which differs between runs started at different points and would shift
/// the media.
fn without_edits(head: &[u8]) -> Result<Vec<u8>, String> {
    let mut init = Vec::with_capacity(head.len());
    for (kind, item, body) in parts(head)? {
        if kind != b"moov" {
            init.extend_from_slice(item);
            continue;
        }
        let mut moov = Vec::with_capacity(body.len());
        for (kind, item, body) in parts(body)? {
            if kind != b"trak" {
                moov.extend_from_slice(item);
                continue;
            }
            let mut trak = Vec::with_capacity(body.len());
            for (kind, item, _) in parts(body)? {
                if kind != b"edts" {
                    trak.extend_from_slice(item);
                }
            }
            moov.extend(wrap(b"trak", &trak)?);
        }
        init.extend(wrap(b"moov", &moov)?);
    }
    Ok(init)
}

/// What two inits are compared by.
struct Described<'a> {
    id: u32,
    scale: u64,
    stsd: &'a [u8],
}

fn described(init: &[u8]) -> Result<Described<'_>, String> {
    let trak = child(init, b"moov").and_then(|moov| child(moov, b"trak")).ok_or("no trak in a moov")?;
    let (id, scale) = identity(trak)?;
    let stsd = [b"mdia", b"minf", b"stbl", b"stsd"]
        .iter()
        .try_fold(trak, |data, kind| child(data, kind))
        .ok_or("no stsd in its trak")?;
    Ok(Described { id, scale, stsd })
}

/// Whether two inits, with their edit lists removed, describe the same track: the same track ID,
/// timescale and sample description. Segments of one fit the other only then. The message names
/// what differed and both values.
pub fn same_init(a: &[u8], b: &[u8]) -> Result<(), String> {
    let a = described(a).map_err(|e| format!("the first init: {e}"))?;
    let b = described(b).map_err(|e| format!("the second init: {e}"))?;
    if a.id != b.id {
        return Err(format!("track ID {} against {}", a.id, b.id));
    }
    if a.scale != b.scale {
        return Err(format!("timescale {} against {}", a.scale, b.scale));
    }
    if a.stsd != b.stsd {
        return Err(format!("stsd {} against {}", hex(a.stsd), hex(b.stsd)));
    }
    Ok(())
}

/// `bytes` in hex, the first `SHOWN` of them.
fn hex(bytes: &[u8]) -> String {
    let shown: String = bytes.iter().take(SHOWN).map(|byte| format!("{byte:02x}")).collect();
    if bytes.len() > SHOWN { format!("{shown}… ({} bytes)", bytes.len()) } else { shown }
}

/// Checks segment `n` against the playlist whose segments start at `starts`: it holds samples, a
/// picture's first sample is a keyframe, and it begins where the playlist says. Segment 0 begins
/// anywhere before segment 1; a later one from `TOLERANCE` before its start to `LATE_VIDEO` or
/// `LATE_AUDIO` after it.
pub fn check(init: &[u8], segment: &[u8], n: u32, starts: &[f64], kind: Kind) -> Result<(), Unfit> {
    let unfit = |why: String| Unfit(format!("segment {n} {why}"));
    let tracks = tracks(init).map_err(|e| unfit(format!("can't be read: {e}")))?;
    let expected =
        *starts.get(n as usize).ok_or_else(|| unfit(format!("is past the playlist's {} segments", starts.len())))?;
    let mut samples = 0;
    let mut first = None;
    for moof in children(segment, b"moof") {
        let fragment = fragment(moof, &tracks).map_err(|e| unfit(format!("can't be read: {e}")))?;
        samples += fragment.samples;
        if first.is_none() && fragment.samples > 0 {
            first = Some(fragment);
        }
    }
    let Some(first) = first else {
        return Err(unfit(format!("holds no samples: expected start {expected:.3} s")));
    };
    let sync = match first.sync {
        Some(true) => "sync",
        Some(false) => "not sync",
        None => "without flags",
    };
    let found = |why: &str| {
        unfit(format!(
            "{why}: expected start {expected:.3} s, actual {:.3} s, {samples} samples, first sample {sync}",
            first.time
        ))
    };
    if kind == Kind::Video && first.sync != Some(true) {
        return Err(found("starts on a sample that is not a keyframe"));
    }
    if n == 0 {
        if let Some(next) = starts.get(1)
            && first.time >= next - TOLERANCE
        {
            return Err(found("starts in the segment after it"));
        }
        return Ok(());
    }
    let late = match kind {
        Kind::Video => LATE_VIDEO,
        Kind::Audio => LATE_AUDIO,
    };
    if first.time < expected - TOLERANCE {
        return Err(found("starts too early"));
    }
    if first.time > expected + late {
        return Err(found("starts too late"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::boxes::made::mp4_box;
    use super::*;

    /// Flags of a sample a decoder can start at: it depends on no other.
    const SYNC: u32 = 0x0200_0000;
    /// Flags of a sample that depends on others.
    const DEPENDENT: u32 = 0x0101_0000;

    fn trak(id: u32, scale: u32, stsd: &[u8], edited: bool) -> Vec<u8> {
        let tkhd = mp4_box(b"tkhd", &[&[0; 12], &id.to_be_bytes(), &[0; 4]]);
        let edts = mp4_box(b"edts", &[&mp4_box(b"elst", &[&[0; 4], &1u32.to_be_bytes(), &[0; 12]])]);
        let mdhd = mp4_box(b"mdhd", &[&[0; 12], &scale.to_be_bytes(), &[0; 8]]);
        let stbl = mp4_box(b"stbl", &[&mp4_box(b"stsd", &[stsd])]);
        let mdia = mp4_box(b"mdia", &[&mdhd, &mp4_box(b"minf", &[&stbl])]);
        if edited { mp4_box(b"trak", &[&tkhd, &edts, &mdia]) } else { mp4_box(b"trak", &[&tkhd, &mdia]) }
    }

    /// An init of track `id`, whose samples have `flags` unless a fragment says otherwise.
    fn init_of(id: u32, scale: u32, stsd: &[u8], flags: u32, edited: bool) -> Vec<u8> {
        let trex = mp4_box(b"trex", &[&[0; 4], &id.to_be_bytes(), &[0; 12], &flags.to_be_bytes()]);
        let moov = mp4_box(
            b"moov",
            &[&mp4_box(b"mvhd", &[&[0; 100]]), &trak(id, scale, stsd, edited), &mp4_box(b"mvex", &[&trex])],
        );
        [mp4_box(b"ftyp", &[b"isom"]), moov].concat()
    }

    /// A picture's init as ffmpeg writes it: milliseconds, with an edit list.
    fn init() -> Vec<u8> {
        init_of(1, 1000, b"avc1", DEPENDENT, true)
    }

    /// One fragment, and how its boxes say it.
    #[derive(Clone, Copy, Default)]
    struct Frag {
        /// Its `tfdt`, in milliseconds.
        at: u64,
        samples: u32,
        track: u32,
        /// The `trun` version and each sample's composition offset.
        offset: Option<(u8, i32)>,
        first_flags: Option<u32>,
        sample_flags: Option<u32>,
        default_flags: Option<u32>,
    }

    /// A fragment of track 1 that starts at a keyframe `at` milliseconds in, as ffmpeg's
    /// `frag_keyframe` writes it.
    fn at(at: u64) -> Frag {
        Frag { at, samples: 2, track: 1, first_flags: Some(SYNC), ..Frag::default() }
    }

    /// The fragment's `moof` and `mdat`.
    fn pair(frag: Frag) -> Vec<u8> {
        // The base is the moof.
        let mut tfhd_flags: u32 = 0x02_0000;
        let mut defaults = Vec::new();
        if let Some(flags) = frag.default_flags {
            tfhd_flags |= 0x20;
            defaults.extend_from_slice(&flags.to_be_bytes());
        }
        let tfhd = mp4_box(b"tfhd", &[&tfhd_flags.to_be_bytes(), &frag.track.to_be_bytes(), &defaults]);
        let tfdt = mp4_box(b"tfdt", &[&[1, 0, 0, 0], &frag.at.to_be_bytes()]);
        // A data offset and each sample's duration and size, as ffmpeg writes.
        let mut flags: u32 = 0x1 | 0x100 | 0x200;
        for (given, flag) in
            [(frag.first_flags.is_some(), 0x4), (frag.sample_flags.is_some(), 0x400), (frag.offset.is_some(), 0x800)]
        {
            if given {
                flags |= flag;
            }
        }
        let mut trun = vec![frag.offset.map_or(0, |(version, _)| version)];
        trun.extend_from_slice(&flags.to_be_bytes()[1..]);
        trun.extend_from_slice(&frag.samples.to_be_bytes());
        trun.extend_from_slice(&0u32.to_be_bytes());
        if let Some(flags) = frag.first_flags {
            trun.extend_from_slice(&flags.to_be_bytes());
        }
        for _ in 0..frag.samples {
            trun.extend_from_slice(&40u32.to_be_bytes());
            trun.extend_from_slice(&10u32.to_be_bytes());
            if let Some(flags) = frag.sample_flags {
                trun.extend_from_slice(&flags.to_be_bytes());
            }
            if let Some((_, offset)) = frag.offset {
                trun.extend_from_slice(&offset.to_be_bytes());
            }
        }
        let traf = mp4_box(b"traf", &[&tfhd, &tfdt, &mp4_box(b"trun", &[&trun])]);
        let moof = mp4_box(b"moof", &[&mp4_box(b"mfhd", &[&[0; 8]]), &traf]);
        let media = vec![(frag.at % 251) as u8; 10 * frag.samples as usize];
        [moof, mp4_box(b"mdat", &[&media])].concat()
    }

    fn segment(frags: &[Frag]) -> Vec<u8> {
        frags.iter().flat_map(|frag| pair(*frag)).collect()
    }

    /// What a run writes: the init, then `frags`.
    fn run(frags: &[Frag]) -> Vec<u8> {
        [init(), segment(frags)].concat()
    }

    fn starts() -> Arc<[f64]> {
        Arc::from(&[0.0, 4.0, 8.0, 12.0, 16.0][..])
    }

    /// The events of a run started for segment `first`, pushed `chunk` bytes at a time.
    fn split(first: u32, bytes: &[u8], chunk: usize) -> Result<Vec<Event>, Broken> {
        let mut splitter = Splitter::new(starts(), first);
        let mut events = Vec::new();
        for piece in bytes.chunks(chunk) {
            events.extend(splitter.push(piece)?);
        }
        events.extend(splitter.finish()?);
        Ok(events)
    }

    fn named(events: &[Event]) -> Vec<String> {
        events
            .iter()
            .map(|event| match event {
                Event::Init(_) => "init".to_string(),
                Event::Segment { n, bytes } => format!("segment {n} of {}", children(bytes, b"moof").count()),
                Event::Skipped { from, to } => format!("skipped {from}..{to}"),
            })
            .collect()
    }

    fn segments_from(events: &[Event], from: u32) -> Vec<(u32, Vec<u8>)> {
        events
            .iter()
            .filter_map(|event| match event {
                Event::Segment { n, bytes } if *n >= from => Some((*n, bytes.clone())),
                _ => None,
            })
            .collect()
    }

    fn broken(result: Result<Vec<Event>, Broken>) -> String {
        match result {
            Ok(events) => panic!("not broken: {:?}", named(&events)),
            Err(Broken(message)) => message,
        }
    }

    #[test]
    fn bytes_pushed_one_at_a_time_split_as_when_pushed_whole() {
        let frags = [at(0), at(2000), at(4000), at(9000), at(13_000)];
        let bytes = run(&frags);
        let whole = split(0, &bytes, bytes.len()).unwrap();
        assert_eq!(split(0, &bytes, 1).unwrap(), whole);
        assert_eq!(named(&whole), ["init", "segment 0 of 2", "segment 1 of 1", "segment 2 of 1", "segment 3 of 1"]);
        assert_eq!(segments_from(&whole, 0)[0], (0, segment(&frags[..2])), "a segment is its fragments, in order");
    }

    #[test]
    fn the_init_comes_once_without_its_edit_lists() {
        let events = split(0, &run(&[at(0), at(4000), at(8000)]), 7).unwrap();
        let inits: Vec<&Vec<u8>> = events
            .iter()
            .filter_map(|event| match event {
                Event::Init(init) => Some(init),
                _ => None,
            })
            .collect();
        assert_eq!(inits.len(), 1);
        assert_eq!(*inits[0], init_of(1, 1000, b"avc1", DEPENDENT, false), "every box around the edts shrinks");
        assert!(!inits[0].windows(4).any(|kind| kind == b"edts"));
    }

    #[test]
    fn fragments_before_the_segment_a_run_was_started_for_are_dropped() {
        // ffmpeg landed at 0 for segment 2, and the keyframe at 8 s reads 4 ms early.
        let events = split(2, &run(&[at(0), at(4000), at(7996), at(10_000), at(12_000)]), 100).unwrap();
        assert_eq!(named(&events), ["init", "segment 2 of 2", "segment 3 of 1"]);
    }

    #[test]
    fn segments_a_run_wrote_nothing_for_are_skipped() {
        let events = split(0, &run(&[at(0), at(12_000)]), 100).unwrap();
        assert_eq!(named(&events), ["init", "segment 0 of 1", "skipped 1..3", "segment 3 of 1"]);
        let events = split(1, &run(&[at(0), at(8000)]), 100).unwrap();
        assert_eq!(named(&events), ["init", "skipped 1..2", "segment 2 of 1"]);
    }

    #[test]
    fn the_last_segment_is_whole_only_when_ffmpeg_exits() {
        let mut splitter = Splitter::new(starts(), 0);
        let pushed = splitter.push(&run(&[at(0), at(4000), at(6000)])).unwrap();
        assert_eq!(named(&pushed), ["init", "segment 0 of 1"]);
        assert_eq!(named(&splitter.finish().unwrap()), ["segment 1 of 2"]);

        let bytes = run(&[at(0)]);
        let mut cut = Splitter::new(starts(), 0);
        cut.push(&bytes[..bytes.len() - 3]).unwrap();
        assert_eq!(broken(cut.finish()), "ffmpeg's output ended 25 bytes into a box");
    }

    #[test]
    fn a_fragment_going_back_is_broken_output() {
        let message = broken(split(0, &run(&[at(4000), at(0)]), 100));
        assert_eq!(message, "a fragment at 0.000 s belongs to segment 0, after segment 1 began");
        let message = broken(split(0, &[init(), mp4_box(b"mdat", &[b"x"])].concat(), 100));
        assert_eq!(message, "an mdat before the first moof");
        let message = broken(split(0, &[init(), pair(Frag { track: 2, ..at(0) })].concat(), 100));
        assert_eq!(message, "a fragment of track 2, which the init does not name");
    }

    #[test]
    fn a_box_over_the_limit_is_broken_output() {
        let mut splitter = Splitter::new(starts(), 0);
        let huge = [&(600u32 * 1024 * 1024).to_be_bytes()[..], b"mdat"].concat();
        assert_eq!(broken(splitter.push(&huge)), "a mdat box of 629145600 bytes, over the 536870912 the engine reads");
        let mut splitter = Splitter::new(starts(), 0);
        let large = [&1u32.to_be_bytes()[..], b"mdat", &(1u64 << 40).to_be_bytes()].concat();
        assert!(broken(splitter.push(&large)).contains("1099511627776 bytes"));
    }

    #[test]
    fn a_composition_offset_moves_a_fragment_to_where_it_is_shown() {
        // Decoded at 3.96 s and shown at 4.04 s, with every optional field of the trun before the offset.
        let shown_later = Frag { offset: Some((0, 80)), sample_flags: Some(DEPENDENT), ..at(3960) };
        // A signed offset, as `negative_cts_offsets` writes: shown at 7.96 s and 8 s.
        let shown_earlier = Frag { offset: Some((1, -80)), ..at(8040) };
        let shown_on_time = Frag { offset: Some((1, -40)), ..at(8040) };
        let events = split(0, &run(&[at(0), shown_later, shown_earlier, shown_on_time]), 100).unwrap();
        assert_eq!(named(&events), ["init", "segment 0 of 1", "segment 1 of 2", "segment 2 of 1"]);
        let events = split(0, &run(&[at(0), at(3960)]), 100).unwrap();
        assert_eq!(named(&events), ["init", "segment 0 of 2"], "without the offset it is still segment 0");
    }

    #[test]
    fn runs_started_at_different_segments_write_the_same_segments() {
        let frags = [at(0), at(2000), at(4000), at(6000), at(8000), at(10_000), at(12_000), at(16_000)];
        let from_start = split(0, &run(&frags), 4096).unwrap();
        // A seek to segment 2, where ffmpeg landed at the keyframe at 6 s.
        let from_seek = split(2, &run(&frags[3..]), 5).unwrap();
        let overlap = segments_from(&from_seek, 2);
        assert_eq!(overlap.len(), 3);
        assert_eq!(segments_from(&from_start, 2), overlap);
        let init = |events: &[Event]| match &events[0] {
            Event::Init(init) => init.clone(),
            _ => panic!("no init first"),
        };
        assert_eq!(same_init(&init(&from_start), &init(&from_seek)), Ok(()));
    }

    fn checked(init: &[u8], frags: &[Frag], n: u32, kind: Kind) -> Result<(), String> {
        check(init, &segment(frags), n, &[0.0, 4.0, 8.0, 12.0], kind).map_err(|Unfit(message)| message)
    }

    #[test]
    fn a_segment_without_samples_is_unfit() {
        assert_eq!(
            checked(&init(), &[Frag { samples: 0, ..at(8000) }], 2, Kind::Video),
            Err("segment 2 holds no samples: expected start 8.000 s".to_string())
        );
        assert_eq!(
            checked(&init(), &[], 2, Kind::Audio),
            Err("segment 2 holds no samples: expected start 8.000 s".to_string())
        );
        assert_eq!(
            checked(&init(), &[at(8000)], 9, Kind::Video),
            Err("segment 9 is past the playlist's 4 segments".to_string())
        );
    }

    #[test]
    fn a_picture_segment_must_start_on_a_keyframe_by_whichever_box_says() {
        let not_sync = |found: &str| {
            Err(format!(
                "segment 2 starts on a sample that is not a keyframe: expected start 8.000 s, actual {found} s, \
                 2 samples, first sample not sync"
            ))
        };
        let sync_trex = init_of(1, 1000, b"avc1", SYNC, true);
        // The trun's first sample flags.
        assert_eq!(
            checked(&sync_trex, &[Frag { first_flags: Some(DEPENDENT), ..at(8000) }], 2, Kind::Video),
            not_sync("8.000")
        );
        let first_wins = Frag { sample_flags: Some(DEPENDENT), ..at(8000) };
        assert_eq!(checked(&init(), &[first_wins], 2, Kind::Video), Ok(()));
        // Each sample's flags.
        let per_sample = Frag { first_flags: None, sample_flags: Some(DEPENDENT), ..at(8100) };
        assert_eq!(checked(&sync_trex, &[per_sample], 2, Kind::Video), not_sync("8.100"));
        // The tfhd's default.
        let by_default = |flags| Frag { first_flags: None, default_flags: Some(flags), ..at(8000) };
        assert_eq!(checked(&sync_trex, &[by_default(DEPENDENT)], 2, Kind::Video), not_sync("8.000"));
        assert_eq!(checked(&init(), &[by_default(SYNC)], 2, Kind::Video), Ok(()));
        // The trex's default.
        let bare = Frag { first_flags: None, ..at(8000) };
        assert_eq!(checked(&init(), &[bare], 2, Kind::Video), not_sync("8.000"));
        assert_eq!(checked(&sync_trex, &[bare], 2, Kind::Video), Ok(()));
        assert_eq!(checked(&init(), &[bare], 2, Kind::Audio), Ok(()), "any AAC frame starts a sound's segment");
    }

    #[test]
    fn a_segment_must_start_where_the_playlist_says() {
        let video = |at: Frag| checked(&init(), &[at], 2, Kind::Video);
        assert_eq!(video(at(8000)), Ok(()));
        assert_eq!(video(at(7996)), Ok(()), "a keyframe a few milliseconds early is on time");
        assert_eq!(video(at(8400)), Ok(()));
        assert_eq!(
            video(at(8600)),
            Err("segment 2 starts too late: expected start 8.000 s, actual 8.600 s, 2 samples, first sample sync"
                .into())
        );
        assert_eq!(
            video(at(7900)),
            Err("segment 2 starts too early: expected start 8.000 s, actual 7.900 s, 2 samples, first sample sync"
                .into())
        );

        let audio = |at: Frag| checked(&init_of(1, 1000, b"mp4a", SYNC, true), &[at], 2, Kind::Audio);
        assert_eq!(audio(at(8050)), Ok(()));
        assert_eq!(audio(at(7996)), Ok(()));
        assert_eq!(
            audio(at(8200)),
            Err("segment 2 starts too late: expected start 8.000 s, actual 8.200 s, 2 samples, first sample sync"
                .into())
        );
    }

    #[test]
    fn segment_zero_starts_anywhere_before_segment_one() {
        let first = |frag: Frag| checked(&init(), &[frag], 0, Kind::Video);
        assert_eq!(first(at(0)), Ok(()));
        assert_eq!(first(Frag { offset: Some((1, -40)), ..at(0) }), Ok(()), "shown before 0");
        assert_eq!(first(at(2500)), Ok(()));
        assert_eq!(
            first(at(4200)),
            Err("segment 0 starts in the segment after it: expected start 0.000 s, actual 4.200 s, 2 samples, \
                 first sample sync"
                .into())
        );
        let alone = check(&init(), &segment(&[at(50_000)]), 0, &[0.0], Kind::Video);
        assert_eq!(alone, Ok(()), "the only segment");
    }

    #[test]
    fn inits_match_by_track_timescale_and_sample_description() {
        let kept = init_of(1, 48_000, b"mp4a\x01", DEPENDENT, false);
        assert_eq!(same_init(&kept, &init_of(1, 48_000, b"mp4a\x01", SYNC, true)), Ok(()), "edits and trex aside");
        assert_eq!(
            same_init(&kept, &init_of(2, 48_000, b"mp4a\x01", DEPENDENT, false)),
            Err("track ID 1 against 2".into())
        );
        assert_eq!(
            same_init(&kept, &init_of(1, 44_100, b"mp4a\x01", DEPENDENT, false)),
            Err("timescale 48000 against 44100".into())
        );
        assert_eq!(
            same_init(&kept, &init_of(1, 48_000, b"mp4a\x02", DEPENDENT, false)),
            Err("stsd 6d70346101 against 6d70346102".into())
        );
        assert_eq!(same_init(&kept, b"junk"), Err("the second init: no trak in a moov".into()));
    }
}
