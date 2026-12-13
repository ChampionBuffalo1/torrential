//! Keyframes of an MP4, MOV or M4V file, from the first video track's sample tables, or for a
//! fragmented file, from its `mfra` index.
//!
//! The times are those ffmpeg's mov demuxer gives with its default `-advanced_editlist` and with
//! `-copyts`: a sample's pts is its decode time (the sum of the `stts` durations before it) plus its
//! `ctts` composition offset, less the `media_time` of the edit list's one non-empty edit, plus the
//! duration of a leading empty edit, all in the track's `mdhd` timescale. An x264 MP4 with B-frames
//! shows it: its edit list starts at the first frame's composition offset, and ffprobe gives that
//! frame pts 0 and a negative dts. With more than one non-empty edit ffmpeg splices the timeline,
//! which is not predicted here: such a file has no list, and its picture is encoded.

use super::{ReadAt, prefix, range};

/// The most top-level boxes walked looking for `moov`. Real files have a handful.
const MOST_BOXES: usize = 4096;
/// The most samples one track may list. A day of video at 60 frames a second is 5.2 million.
const MOST_SAMPLES: u64 = 10_000_000;
/// The `media_time` of an empty edit: a stretch of the presentation with no media.
const EMPTY: i64 = -1;

/// The first video track of a `moov`, as far as its keyframes need.
#[derive(Debug, PartialEq)]
struct Video {
    /// The track's ID, which `tfra` boxes name.
    id: u32,
    /// Ticks per second of the track's times.
    timescale: u32,
    /// Ticks added to a sample's decode time plus composition offset to give ffmpeg's pts.
    shift: i64,
    /// The keyframes' decode times plus composition offsets, from the sample tables.
    keyframes: Vec<i64>,
    /// Whether the samples live in `moof` boxes after the `moov`.
    fragmented: bool,
}

/// The first video track's keyframe times, in seconds.
pub(super) async fn read(file: &impl ReadAt, head: &[u8]) -> Option<Vec<f64>> {
    let moov = movie(file, head).await?;
    let video = video(&moov)?;
    let mut ticks = video.keyframes;
    if video.fragmented {
        ticks.extend(fragments(file, head, video.id).await?);
    }
    let timescale = f64::from(video.timescale);
    ticks.into_iter().map(|tick| Some(tick.checked_add(video.shift)? as f64 / timescale)).collect()
}

/// The body of the file's `moov`, found by walking the top-level boxes' headers. It may come
/// before the media or after it, so only headers are read on the way.
async fn movie(file: &impl ReadAt, head: &[u8]) -> Option<Vec<u8>> {
    let size = file.size();
    let mut at = 0;
    for _ in 0..MOST_BOXES {
        let (kind, length, whole) = header(&prefix(file, head, at, 16).await?)?;
        let end = at.checked_add(whole.unwrap_or(size - at))?;
        if &kind == b"moov" {
            return range(file, head, at + length, end).await;
        }
        if end >= size {
            return None;
        }
        at = end;
    }
    None
}

/// The decode times plus composition offsets of the random access samples `mfra` lists for
/// `track`. `mfra` is found through the `mfro` box that ends the file, which gives its size.
async fn fragments(file: &impl ReadAt, head: &[u8], track: u32) -> Option<Vec<i64>> {
    let size = file.size();
    let mfro = range(file, head, size.checked_sub(16)?, size).await?;
    let start = size.checked_sub(random_access_size(&mfro)?)?;
    let mfra = range(file, head, start, size).await?;
    let (kind, length, _) = header(&mfra)?;
    if &kind != b"mfra" {
        return None;
    }
    random_access_times(mfra.get(usize::try_from(length).ok()?..)?, track)
}

/// The size of `mfra`, from the 16-byte `mfro` box at the end of the file.
fn random_access_size(mfro: &[u8]) -> Option<u64> {
    if u32_at(mfro, 0)? != 16 || mfro.get(4..8)? != b"mfro" {
        return None;
    }
    Some(u64::from(u32_at(mfro, 12)?))
}

/// The `time` of every entry of the `tfra` for `track` in an `mfra` body. The spec makes it the
/// sample's presentation time in the `mdhd` timescale before the edit list, which is the decode
/// time plus composition offset the sample tables give.
fn random_access_times(mfra: &[u8], track: u32) -> Option<Vec<i64>> {
    let mut tfras = boxes(mfra).filter(|(kind, _)| kind == b"tfra").map(|(_, body)| body);
    let tfra = tfras.find(|tfra| u32_at(tfra, 4) == Some(track))?;
    let version = *tfra.first()?;
    let lengths = u32_at(tfra, 8)?;
    let count = usize::try_from(u32_at(tfra, 12)?).ok()?;
    // Each entry ends with the traf, trun and sample numbers, of 1 to 4 bytes each.
    let numbers = ((lengths >> 4 & 3) + 1) + ((lengths >> 2 & 3) + 1) + ((lengths & 3) + 1);
    let width = (if version == 1 { 16 } else { 8 }) + usize::try_from(numbers).ok()?;
    if count.checked_mul(width)? > tfra.len().checked_sub(16)? {
        return None;
    }
    (0..count)
        .map(|entry| {
            let at = 16 + entry * width;
            match version {
                1 => i64::try_from(u64_at(tfra, at)?).ok(),
                _ => Some(i64::from(u32_at(tfra, at)?)),
            }
        })
        .collect()
}

/// The first track of `moov` whose handler is `vide`.
fn video(moov: &[u8]) -> Option<Video> {
    let movie_timescale = movie_timescale(child(moov, b"mvhd")?)?;
    let mut traks = boxes(moov).filter(|(kind, _)| kind == b"trak").map(|(_, body)| body);
    let trak = traks.find(|trak| handler(trak) == Some(&b"vide"[..]))?;
    let id = track_id(child(trak, b"tkhd")?)?;
    let timescale = media_timescale(path(trak, &[b"mdia", b"mdhd"])?)?;
    let shift = match path(trak, &[b"edts", b"elst"]) {
        Some(elst) => shift(&edits(elst)?, movie_timescale, timescale)?,
        None => 0,
    };
    let keyframes = sample_keyframes(path(trak, &[b"mdia", b"minf", b"stbl"])?)?;
    Some(Video { id, timescale, shift, keyframes, fragmented: child(moov, b"mvex").is_some() })
}

/// The handler type of a `trak`: `vide`, `soun`, `subt` and so on.
fn handler(trak: &[u8]) -> Option<&[u8]> {
    path(trak, &[b"mdia", b"hdlr"])?.get(8..12)
}

/// The movie's ticks per second, from `mvhd`, which times empty edits.
fn movie_timescale(mvhd: &[u8]) -> Option<u32> {
    let at = if *mvhd.first()? == 1 { 20 } else { 12 };
    u32_at(mvhd, at)
}

/// The track's ticks per second, from `mdhd`, which times its samples and its edits' media times.
fn media_timescale(mdhd: &[u8]) -> Option<u32> {
    let at = if *mdhd.first()? == 1 { 20 } else { 12 };
    u32_at(mdhd, at).filter(|&timescale| timescale > 0)
}

/// The track's ID, from `tkhd`.
fn track_id(tkhd: &[u8]) -> Option<u32> {
    let at = if *tkhd.first()? == 1 { 20 } else { 12 };
    u32_at(tkhd, at)
}

/// One edit of an `elst`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Edit {
    /// How long the edit plays, in the movie timescale.
    duration: u64,
    /// Where in the media it starts, in the media timescale, or `EMPTY`.
    time: i64,
    /// The playback rate, as 16.16 fixed point.
    rate: i32,
}

/// The edits of an `elst`. Version 0 keeps 32-bit durations and media times, version 1 64-bit.
fn edits(elst: &[u8]) -> Option<Vec<Edit>> {
    let version = *elst.first()?;
    let count = usize::try_from(u32_at(elst, 4)?).ok()?;
    let width = if version == 1 { 20 } else { 12 };
    if count.checked_mul(width)? > elst.len().checked_sub(8)? {
        return None;
    }
    (0..count)
        .map(|entry| {
            let at = 8 + entry * width;
            let (duration, time, rate_at) = match version {
                1 => (u64_at(elst, at)?, i64_at(elst, at + 8)?, at + 16),
                _ => (u64::from(u32_at(elst, at)?), i64::from(i32_at(elst, at + 4)?), at + 8),
            };
            Some(Edit { duration, time, rate: i32_at(elst, rate_at)? })
        })
        .collect()
}

/// The ticks ffmpeg adds to a sample's decode time plus composition offset: a leading empty edit's
/// duration, converted to the media timescale with rounding as ffmpeg's `av_rescale` does, less
/// the one non-empty edit's media time. `None` for anything else: several non-empty edits, an
/// empty edit after the first, or a rate other than 1, whose timelines ffmpeg rewrites.
fn shift(edits: &[Edit], movie_timescale: u32, timescale: u32) -> Option<i64> {
    let (empty, rest) = match edits {
        [first, rest @ ..] if first.time == EMPTY => (first.duration, rest),
        _ => (0, edits),
    };
    let media_time = match rest {
        [] => 0,
        [only] if only.time >= 0 && only.rate == 0x1_0000 => only.time,
        _ => return None,
    };
    let empty = if empty == 0 {
        0
    } else {
        let movie = i128::from(movie_timescale);
        if movie == 0 {
            return None;
        }
        i64::try_from((i128::from(empty) * i128::from(timescale) + movie / 2) / movie).ok()?
    };
    empty.checked_sub(media_time)
}

/// The decode times plus composition offsets of the keyframes the sample tables list.
fn sample_keyframes(stbl: &[u8]) -> Option<Vec<i64>> {
    let durations = runs(child(stbl, b"stts")?)?;
    let offsets = match child(stbl, b"ctts") {
        Some(ctts) => runs(ctts)?,
        None => Vec::new(),
    };
    let sync = match child(stbl, b"stss") {
        Some(stss) => Some(sync_samples(stss)?),
        None => None,
    };
    keyframe_ticks(&durations, &offsets, sync.as_deref())
}

/// The `(count, value)` runs of an `stts` or `ctts`. Values are read as signed 32-bit numbers in
/// both versions of `ctts`, as ffmpeg reads them: some muxers write negative offsets into version
/// 0. No `stts` duration reaches 2^31 ticks in practice, so the same reading serves it.
fn runs(table: &[u8]) -> Option<Vec<(u32, i64)>> {
    let count = usize::try_from(u32_at(table, 4)?).ok()?;
    if count.checked_mul(8)? > table.len().checked_sub(8)? {
        return None;
    }
    (0..count).map(|run| Some((u32_at(table, 8 + run * 8)?, i64::from(i32_at(table, 12 + run * 8)?)))).collect()
}

/// The 1-based numbers of the sync samples an `stss` lists.
fn sync_samples(stss: &[u8]) -> Option<Vec<u32>> {
    let count = usize::try_from(u32_at(stss, 4)?).ok()?;
    if count.checked_mul(4)? > stss.len().checked_sub(8)? {
        return None;
    }
    (0..count).map(|sample| u32_at(stss, 8 + sample * 4)).collect()
}

/// The decode time plus composition offset of every sync sample, walking the samples in order.
/// With no `stss` every sample is a sync sample, as ISO 14496-12 says. Samples past the end of the
/// `ctts` have no offset.
fn keyframe_ticks(durations: &[(u32, i64)], offsets: &[(u32, i64)], sync: Option<&[u32]>) -> Option<Vec<i64>> {
    let samples: u64 = durations.iter().map(|&(count, _)| u64::from(count)).sum();
    if samples > MOST_SAMPLES {
        return None;
    }
    let mut offsets = offsets.iter().flat_map(|&(count, offset)| std::iter::repeat_n(offset, count as usize));
    let mut sync = sync.map(|sync| sync.iter().peekable());
    let mut keyframes = Vec::new();
    let (mut decode, mut number) = (0i64, 0u32);
    for &(count, duration) in durations {
        for _ in 0..count {
            number += 1;
            let offset = offsets.next().unwrap_or(0);
            let key = match &mut sync {
                None => true,
                Some(sync) => {
                    while sync.next_if(|&&listed| listed < number).is_some() {}
                    sync.next_if(|&&listed| listed == number).is_some()
                }
            };
            if key {
                keyframes.push(decode.checked_add(offset)?);
            }
            decode = decode.checked_add(duration)?;
        }
    }
    Some(keyframes)
}

/// A box's type, the length of its header, and its whole size, `None` when it runs to the end of
/// the file. A size of 1 means a 64-bit size follows the type.
fn header(bytes: &[u8]) -> Option<([u8; 4], u64, Option<u64>)> {
    let size = u32_at(bytes, 0)?;
    let kind: [u8; 4] = bytes.get(4..8)?.try_into().ok()?;
    match size {
        0 => Some((kind, 8, None)),
        1 => u64_at(bytes, 8).filter(|&large| large >= 16).map(|large| (kind, 16, Some(large))),
        size if size >= 8 => Some((kind, 8, Some(u64::from(size)))),
        _ => None,
    }
}

/// The whole boxes inside `bytes`, as type and body, up to the first one that is cut off.
fn boxes(mut bytes: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let (kind, length, size) = header(bytes)?;
        let size = match size {
            Some(size) => usize::try_from(size).ok()?,
            None => bytes.len(),
        };
        let body = bytes.get(usize::try_from(length).ok()?..size)?;
        bytes = bytes.get(size..)?;
        Some((kind, body))
    })
}

/// The body of the first box of type `kind` inside `bytes`.
fn child<'a>(bytes: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(bytes).find(|(found, _)| found == kind).map(|(_, body)| body)
}

/// The body of the box at `kinds` inside `bytes`, one level per type.
fn path<'a>(bytes: &'a [u8], kinds: &[&[u8; 4]]) -> Option<&'a [u8]> {
    kinds.iter().try_fold(bytes, |bytes, kind| child(bytes, kind))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn i32_at(bytes: &[u8], at: usize) -> Option<i32> {
    Some(i32::from_be_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(bytes.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

fn i64_at(bytes: &[u8], at: usize) -> Option<i64> {
    Some(i64::from_be_bytes(bytes.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::super::tests::Memory;
    use super::*;

    fn mp4_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [((8 + body.len()) as u32).to_be_bytes().to_vec(), kind.to_vec(), body.to_vec()].concat()
    }

    /// A box that opens with a version and flags.
    fn full_box(kind: &[u8; 4], version: u8, body: &[u8]) -> Vec<u8> {
        mp4_box(kind, &[vec![version, 0, 0, 0], body.to_vec()].concat())
    }

    fn be32(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|value| value.to_be_bytes()).collect()
    }

    fn ftyp() -> Vec<u8> {
        mp4_box(b"ftyp", b"isom\0\0\x02\0isomiso2avc1mp41")
    }

    /// An `mvhd` version 0 with `timescale`.
    fn mvhd(timescale: u32) -> Vec<u8> {
        full_box(b"mvhd", 0, &[be32(&[0, 0, timescale, 0]), vec![0; 80]].concat())
    }

    /// An `elst` version 0 of `(duration, media_time)` edits at rate 1.
    fn elst(edits: &[(u32, i32)]) -> Vec<u8> {
        let entries = edits.iter().map(|&(duration, time)| be32(&[duration, time as u32, 0x1_0000]));
        let body = [be32(&[edits.len() as u32]), entries.collect::<Vec<_>>().concat()].concat();
        mp4_box(b"edts", &full_box(b"elst", 0, &body))
    }

    fn stts(runs: &[(u32, u32)]) -> Vec<u8> {
        let entries = runs.iter().flat_map(|&(count, delta)| be32(&[count, delta]));
        full_box(b"stts", 0, &[be32(&[runs.len() as u32]), entries.collect()].concat())
    }

    fn ctts(version: u8, runs: &[(u32, i32)]) -> Vec<u8> {
        let entries = runs.iter().flat_map(|&(count, offset)| be32(&[count, offset as u32]));
        full_box(b"ctts", version, &[be32(&[runs.len() as u32]), entries.collect()].concat())
    }

    fn stss(samples: &[u32]) -> Vec<u8> {
        full_box(b"stss", 0, &[be32(&[samples.len() as u32]), be32(samples)].concat())
    }

    /// A `trak` with ID `id`, `handler`, an `mdhd` `timescale`, maybe an edit list, and `tables`
    /// inside its `stbl`.
    fn trak(id: u32, handler: &[u8; 4], timescale: u32, edits: Option<Vec<u8>>, tables: &[Vec<u8>]) -> Vec<u8> {
        let tkhd = full_box(b"tkhd", 0, &[be32(&[0, 0, id, 0, 0]), vec![0; 60]].concat());
        let mdhd = full_box(b"mdhd", 0, &be32(&[0, 0, timescale, 0, 0]));
        let hdlr = full_box(b"hdlr", 0, &[be32(&[0]), handler.to_vec(), vec![0; 13]].concat());
        let stbl = mp4_box(b"stbl", &tables.concat());
        let mdia = mp4_box(b"mdia", &[mdhd, hdlr, mp4_box(b"minf", &stbl)].concat());
        mp4_box(b"trak", &[tkhd, edits.unwrap_or_default(), mdia].concat())
    }

    fn moov(timescale: u32, traks: &[Vec<u8>]) -> Vec<u8> {
        mp4_box(b"moov", &[mvhd(timescale), traks.concat()].concat())
    }

    /// Six samples of 1001 ticks at 24000 a second, keyframes at samples 1 and 4.
    fn plain_trak() -> Vec<u8> {
        trak(1, b"vide", 24_000, None, &[stts(&[(6, 1001)]), stss(&[1, 4])])
    }

    /// The reader's answer for `file` when only its first `head` bytes were read up front.
    async fn keyframes(file: Vec<u8>, head: usize) -> Option<Vec<f64>> {
        let head = file[..head.min(file.len())].to_vec();
        read(&Memory(file), &head).await
    }

    #[tokio::test]
    async fn moov_is_read_before_the_media() {
        let file = [ftyp(), moov(1000, &[plain_trak()]), mp4_box(b"mdat", &[0; 4096])].concat();
        // Sample 4 decodes at 3 × 1001 = 3003 ticks of 1/24000 s.
        assert_eq!(keyframes(file, 4096).await, Some(vec![0.0, 0.125125]));
    }

    #[tokio::test]
    async fn moov_is_found_after_the_media() {
        let file =
            [ftyp(), mp4_box(b"free", &[0; 8]), mp4_box(b"mdat", &[0; 4096]), moov(1000, &[plain_trak()])].concat();
        assert_eq!(keyframes(file, 64).await, Some(vec![0.0, 0.125125]));
    }

    #[tokio::test]
    async fn a_box_with_a_64_bit_size_is_walked_over() {
        let mdat = [be32(&[1]), b"mdat".to_vec(), (16u64 + 4096).to_be_bytes().to_vec(), vec![0; 4096]].concat();
        let file = [ftyp(), mdat, moov(1000, &[plain_trak()])].concat();
        assert_eq!(keyframes(file, 64).await, Some(vec![0.0, 0.125125]));
    }

    #[tokio::test]
    async fn b_frames_take_their_composition_offset_less_the_edit_start() {
        // Eight frames 40 ticks apart at 1000 a second. Sample 1 shows at 0 + 80 and sample 5 at
        // 160 + 200; the edit starts the media at 80, so they show at 0 and 280 ticks.
        let offsets = ctts(0, &[(1, 80), (1, 200), (2, 0), (1, 200), (3, 40)]);
        let video = trak(1, b"vide", 1000, Some(elst(&[(320, 80)])), &[stts(&[(8, 40)]), offsets, stss(&[1, 5])]);
        assert_eq!(keyframes([ftyp(), moov(1000, &[video])].concat(), 4096).await, Some(vec![0.0, 0.28]));
    }

    #[tokio::test]
    async fn signed_composition_offsets_count_below_zero() {
        // Version 1 offsets: sample 1 shows at 0 + 40 and sample 5 at 160 + 40, less the edit's
        // 40: 0 and 160 ticks of 1/1000 s. Samples 3, 4 and 6 to 8 show 40 ticks before they decode.
        let offsets = ctts(1, &[(1, 40), (1, 120), (2, -40), (1, 40), (3, -40)]);
        let video = trak(1, b"vide", 1000, Some(elst(&[(320, 40)])), &[stts(&[(8, 40)]), offsets, stss(&[1, 5])]);
        assert_eq!(keyframes([ftyp(), moov(1000, &[video])].concat(), 4096).await, Some(vec![0.0, 0.16]));
    }

    #[tokio::test]
    async fn without_stss_every_sample_is_a_keyframe() {
        let video = trak(1, b"vide", 1000, None, &[stts(&[(3, 1000)])]);
        assert_eq!(keyframes([ftyp(), moov(1000, &[video])].concat(), 4096).await, Some(vec![0.0, 1.0, 2.0]));
    }

    #[tokio::test]
    async fn a_leading_empty_edit_delays_the_track() {
        // The empty edit is 300 ticks of the movie's 1/600 s: 0.5 s, or 45000 ticks of 1/90000 s.
        // Samples 1 and 3 decode at 0 and 18000, so they show at 45000 and 63000: 0.5 and 0.7 s.
        let edits = elst(&[(300, -1), (900, 0)]);
        let video = trak(1, b"vide", 90_000, Some(edits), &[stts(&[(5, 9000)]), stss(&[1, 3])]);
        assert_eq!(keyframes([ftyp(), moov(600, &[video])].concat(), 4096).await, Some(vec![0.5, 0.7]));
    }

    #[tokio::test]
    async fn two_non_empty_edits_have_no_list() {
        let edits = elst(&[(300, 0), (300, 6000)]);
        let video = trak(1, b"vide", 1000, Some(edits), &[stts(&[(8, 1000)]), stss(&[1, 5])]);
        assert_eq!(keyframes([ftyp(), moov(1000, &[video])].concat(), 4096).await, None);
    }

    #[tokio::test]
    async fn the_video_track_is_found_after_an_audio_track() {
        let audio = trak(1, b"soun", 48_000, None, &[stts(&[(10, 1024)])]);
        let video = trak(2, b"vide", 1000, None, &[stts(&[(6, 500)]), stss(&[1, 5])]);
        // Sample 5 decodes at 4 × 500 = 2000 ticks of 1/1000 s.
        assert_eq!(keyframes([ftyp(), moov(1000, &[audio, video])].concat(), 4096).await, Some(vec![0.0, 2.0]));
    }

    /// A fragmented file: a `moov` with `mvex` and no samples, one `moof` and `mdat`, then `tail`.
    fn fragmented(tail: Vec<u8>) -> Vec<u8> {
        let video = trak(1, b"vide", 24_000, None, &[stts(&[]), stss(&[])]);
        let audio = trak(2, b"soun", 48_000, None, &[stts(&[])]);
        let mvex = mp4_box(b"mvex", &full_box(b"trex", 0, &be32(&[1, 1, 0, 0, 0])));
        let moov = mp4_box(b"moov", &[mvhd(1000), video, audio, mvex].concat());
        [ftyp(), moov, mp4_box(b"moof", &[0; 64]), mp4_box(b"mdat", &[0; 4096]), tail].concat()
    }

    /// A version 1 `tfra` for `track` with 1-byte traf, trun and sample numbers.
    fn tfra(track: u32, times: &[u64]) -> Vec<u8> {
        let entries = times
            .iter()
            .flat_map(|&time| [time.to_be_bytes().to_vec(), 0u64.to_be_bytes().to_vec(), vec![1, 1, 1]].concat());
        full_box(b"tfra", 1, &[be32(&[track, 0, times.len() as u32]), entries.collect()].concat())
    }

    #[tokio::test]
    async fn a_fragmented_file_is_read_from_its_mfra() {
        let tfras = [tfra(2, &[0, 96_000]), tfra(1, &[0, 48_048, 96_096])].concat();
        let mfro = full_box(b"mfro", 0, &be32(&[0]));
        let length = (8 + tfras.len() + mfro.len()) as u32;
        let mfra = mp4_box(b"mfra", &[tfras, full_box(b"mfro", 0, &be32(&[length]))].concat());
        // 48048 and 96096 ticks of 1/24000 s are 2.002 and 4.004 s. The audio's entries don't count.
        assert_eq!(keyframes(fragmented(mfra), 1024).await, Some(vec![0.0, 2.002, 4.004]));
    }

    #[tokio::test]
    async fn a_fragmented_file_without_mfra_has_no_list() {
        assert_eq!(keyframes(fragmented(mp4_box(b"free", &[0; 16])), 1024).await, None);
    }

    #[test]
    fn edit_lists_shift_by_their_one_media_time() {
        let edit = |duration, time| Edit { duration, time, rate: 0x1_0000 };
        let read = [
            shift(&[], 600, 90_000),
            shift(&[edit(100, 1001)], 600, 24_000),
            shift(&[edit(1, -1), edit(100, 0)], 600, 90_000),
            shift(&[edit(100, 0), edit(1, -1)], 600, 90_000),
            shift(&[Edit { rate: 0x2_0000, ..edit(100, 0) }], 600, 90_000),
        ];
        // One movie tick of 1/600 s is 150 ticks of 1/90000 s.
        assert_eq!(read, [Some(0), Some(-1001), Some(150), None, None]);
    }
}
