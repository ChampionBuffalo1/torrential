//! Keyframes of an AVI file, from its OpenDML index or else its legacy `idx1`.
//!
//! AVI frames carry no timestamps. ffmpeg's AVI demuxer counts a video stream's frames from the
//! stream header's `dwStart` and times frame n at (`dwStart` + n) × `dwScale` / `dwRate` seconds,
//! on a time base of `dwScale` / `dwRate`, so each index entry of the stream is one frame, and the
//! entry's position gives its time.

use super::{LARGEST_READ, ReadAt, prefix, range};

/// The most top-level chunks walked looking for the headers and `idx1`. Real files have a handful.
const MOST_CHUNKS: usize = 4096;
/// The most frames the OpenDML index may list. A day of video at 60 frames a second is 5.2 million.
const MOST_FRAMES: u64 = 10_000_000;
/// `AVIIF_KEYFRAME` in an `idx1` entry's flags.
const KEYFRAME: u32 = 0x10;
/// The bit of an OpenDML index entry's size that marks a frame that is not a keyframe.
const NOT_KEYFRAME: u32 = 0x8000_0000;
/// `AVI_INDEX_OF_INDEXES`: an OpenDML super index, which points at standard indexes.
const INDEX_OF_INDEXES: u8 = 0x00;
/// `AVI_INDEX_OF_CHUNKS`: an OpenDML standard index, which lists frames.
const INDEX_OF_CHUNKS: u8 = 0x01;

/// The first video stream, as far as its keyframes need.
#[derive(Debug, PartialEq)]
struct Stream {
    /// Its position among the streams, which names its chunks: `00dc` for stream 0.
    number: usize,
    /// `dwScale`: the time base's numerator.
    scale: u32,
    /// `dwRate`: the time base's denominator.
    rate: u32,
    /// `dwStart`: the number of the stream's first frame.
    start: u32,
    /// Where its OpenDML standard indexes are, and their sizes, from its super index.
    indexes: Vec<(u64, u32)>,
}

/// The first video stream's keyframe times, in seconds.
pub(super) async fn read(file: &impl ReadAt, head: &[u8]) -> Option<Vec<f64>> {
    // A file over a gigabyte goes on in `AVIX` RIFFs past this end, which only OpenDML reaches.
    let riff_end = u64::from(u32_le(head, 4)?).checked_add(8)?.min(file.size());
    let mut stream = None;
    let mut at: u64 = 12;
    for _ in 0..MOST_CHUNKS {
        if at.checked_add(8)? > riff_end {
            return None;
        }
        let bytes = prefix(file, head, at, 12).await?;
        let size = u64::from(u32_le(&bytes, 4)?);
        let (body, end) = (at + 8, at.checked_add(8 + size)?);
        match (bytes.get(..4)?, bytes.get(8..12)) {
            (b"LIST", Some(b"hdrl")) => {
                let found = video_stream(&range(file, head, body + 4, end).await?)?;
                // OpenDML covers the whole file, `idx1` only its first gigabyte.
                if let Some(frames) = open_dml(file, head, &found).await {
                    return seconds(&found, &frames);
                }
                stream = Some(found);
            }
            (b"idx1", _) => {
                let stream = stream?;
                let frames = legacy_index(&range(file, head, body, end).await?, stream.number)?;
                return seconds(&stream, &frames);
            }
            _ => {}
        }
        // Chunks are padded to an even length.
        at = end.checked_add(size & 1)?;
    }
    None
}

/// The keyframes' frame numbers from the stream's OpenDML standard indexes, read in the super
/// index's order. `None` when it has none, or one cannot be read.
async fn open_dml(file: &impl ReadAt, head: &[u8], stream: &Stream) -> Option<Vec<u64>> {
    if stream.indexes.is_empty() {
        return None;
    }
    let mut keyframes = Vec::new();
    let mut frames = 0u64;
    for &(offset, size) in &stream.indexes {
        let keys = standard_index(&chunk_body(file, head, offset, u64::from(size)).await?, stream.number)?;
        let first = frames;
        frames = frames.checked_add(keys.len() as u64)?;
        if frames > MOST_FRAMES {
            return None;
        }
        keyframes.extend(keys.iter().enumerate().filter(|&(_, &key)| key).map(|(n, _)| first + n as u64));
    }
    Some(keyframes)
}

/// The body of the chunk at `offset`, whose size with its header is thought to be `size`. One read
/// when that is right, two when it is not.
async fn chunk_body(file: &impl ReadAt, head: &[u8], offset: u64, size: u64) -> Option<Vec<u8>> {
    let first = prefix(file, head, offset, size.clamp(8, LARGEST_READ)).await?;
    let length = u32_le(&first, 4)?;
    let have = first.get(8..)?;
    if let Some(body) = have.get(..usize::try_from(length).ok()?) {
        return Some(body.to_vec());
    }
    let start = offset.checked_add(8)?;
    range(file, head, start, start.checked_add(u64::from(length))?).await
}

/// The first video stream in the body of `hdrl` (after its list type). `None` when there is none,
/// or its time base has a zero in it.
fn video_stream(hdrl: &[u8]) -> Option<Stream> {
    let strls = chunks(hdrl).filter_map(|(id, body)| match (&id, body.get(..4)) {
        (b"LIST", Some(b"strl")) => body.get(4..),
        _ => None,
    });
    let is_video = |strl: &[u8]| child(strl, b"strh").and_then(|strh| strh.get(..4)) == Some(&b"vids"[..]);
    let (number, strl) = strls.enumerate().find(|&(_, strl)| is_video(strl))?;
    let strh = child(strl, b"strh")?;
    let (scale, rate, start) = (u32_le(strh, 20)?, u32_le(strh, 24)?, u32_le(strh, 28)?);
    if scale == 0 || rate == 0 {
        return None;
    }
    let indexes = child(strl, b"indx").map(super_index).unwrap_or_default();
    Some(Stream { number, scale, rate, start, indexes })
}

/// Where the standard indexes an OpenDML super index (`indx`) points at are, and their sizes. Empty
/// when the `indx` is not a super index.
fn super_index(indx: &[u8]) -> Vec<(u64, u32)> {
    let (Some(4), Some(&0), Some(&INDEX_OF_INDEXES), Some(count)) =
        (u16_le(indx, 0), indx.get(2), indx.get(3), u32_le(indx, 4))
    else {
        return Vec::new();
    };
    let entries = indx.get(24..).unwrap_or_default().chunks_exact(16).take(count as usize);
    entries.filter_map(|entry| Some((u64_le(entry, 0)?, u32_le(entry, 8)?))).collect()
}

/// Whether each frame an OpenDML standard index (`ix00`) lists is a keyframe, in order. Its frames
/// must be stream `number`'s. A frame of no bytes, a dropped one, counts but is no keyframe, as in
/// ffmpeg.
fn standard_index(index: &[u8], number: usize) -> Option<Vec<bool>> {
    let (Some(2), Some(&0), Some(&INDEX_OF_CHUNKS), Some(count)) =
        (u16_le(index, 0), index.get(2), index.get(3), u32_le(index, 4))
    else {
        return None;
    };
    if index.get(8..10)? != digits(number)? {
        return None;
    }
    let entries = index.get(24..)?.chunks_exact(8);
    if entries.len() < usize::try_from(count).ok()? {
        return None;
    }
    let sizes = entries.take(count as usize).map(|entry| u32_le(entry, 4));
    sizes.map(|size| size.map(|size| size & NOT_KEYFRAME == 0 && size & !NOT_KEYFRAME != 0)).collect()
}

/// The keyframes' frame numbers from an `idx1`. Every entry of stream `number` is one of its frames
/// except palette changes (`pc`), which ffmpeg skips too.
fn legacy_index(idx1: &[u8], number: usize) -> Option<Vec<u64>> {
    let digits = digits(number)?;
    let mut keyframes = Vec::new();
    let mut frame = 0u64;
    for entry in idx1.chunks_exact(16) {
        if entry.get(..2)? != digits || entry.get(2..4)? == b"pc" {
            continue;
        }
        if u32_le(entry, 4)? & KEYFRAME != 0 && u32_le(entry, 12)? != 0 {
            keyframes.push(frame);
        }
        frame += 1;
    }
    Some(keyframes)
}

/// The two digits that name stream `number`'s chunks.
fn digits(number: usize) -> Option<[u8; 2]> {
    (number < 100).then(|| [b'0' + (number / 10) as u8, b'0' + (number % 10) as u8])
}

/// The times of `frames` of `stream`, in seconds.
fn seconds(stream: &Stream, frames: &[u64]) -> Option<Vec<f64>> {
    let rate = f64::from(stream.rate);
    let time = |frame: u64| (u128::from(stream.start) + u128::from(frame)) * u128::from(stream.scale);
    Some(frames.iter().map(|&frame| time(frame) as f64 / rate).collect())
}

/// The whole chunks inside `bytes`, as ID and body, up to the first one that is cut off.
fn chunks(mut bytes: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    std::iter::from_fn(move || {
        let id: [u8; 4] = bytes.get(..4)?.try_into().ok()?;
        let size = usize::try_from(u32_le(bytes, 4)?).ok()?;
        let end = size.checked_add(8)?;
        let body = bytes.get(8..end)?;
        bytes = bytes.get(end.saturating_add(size & 1).min(bytes.len())..)?;
        Some((id, body))
    })
}

/// The body of the first chunk with ID `id` inside `bytes`.
fn child<'a>(bytes: &'a [u8], id: &[u8; 4]) -> Option<&'a [u8]> {
    chunks(bytes).find(|(found, _)| found == id).map(|(_, body)| body)
}

fn u16_le(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn u32_le(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn u64_le(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::super::tests::Memory;
    use super::*;

    fn le32(values: &[u32]) -> Vec<u8> {
        values.iter().flat_map(|value| value.to_le_bytes()).collect()
    }

    fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let pad = vec![0; body.len() & 1];
        [id.to_vec(), le32(&[body.len() as u32]), body.to_vec(), pad].concat()
    }

    fn list(kind: &[u8; 4], children: &[Vec<u8>]) -> Vec<u8> {
        chunk(b"LIST", &[kind.to_vec(), children.concat()].concat())
    }

    fn riff(children: &[Vec<u8>]) -> Vec<u8> {
        chunk(b"RIFF", &[b"AVI ".to_vec(), children.concat()].concat())
    }

    /// A `strl` of `kind` with time base `scale` / `rate`, first frame `start`, and maybe an `indx`.
    fn strl(kind: &[u8; 4], scale: u32, rate: u32, start: u32, indx: Option<Vec<u8>>) -> Vec<u8> {
        let strh = [kind.to_vec(), vec![0; 16], le32(&[scale, rate, start, 0]), vec![0; 24]].concat();
        list(b"strl", &[chunk(b"strh", &strh), chunk(b"strf", &[0; 40]), indx.unwrap_or_default()])
    }

    fn hdrl(streams: &[Vec<u8>]) -> Vec<u8> {
        list(b"hdrl", &[vec![chunk(b"avih", &[0; 56])], streams.to_vec()].concat())
    }

    /// An `idx1` entry for chunk `id` with `flags` and a length of `length`.
    fn entry(id: &[u8; 4], flags: u32, length: u32) -> Vec<u8> {
        [id.to_vec(), le32(&[flags, 0, length])].concat()
    }

    /// The reader's answer for `file` when only its first `head` bytes were read up front.
    async fn keyframes(file: Vec<u8>, head: usize) -> Option<Vec<f64>> {
        let head = file[..head.min(file.len())].to_vec();
        read(&Memory(file), &head).await
    }

    #[tokio::test]
    async fn idx1_counts_only_the_video_streams_entries() {
        let streams = [strl(b"vids", 1, 25, 0, None), strl(b"auds", 1, 48_000, 0, None)];
        let entries = [
            entry(b"00dc", KEYFRAME, 100),
            entry(b"01wb", KEYFRAME, 50),
            entry(b"00dc", 0, 100),
            entry(b"01wb", KEYFRAME, 50),
            entry(b"00dc", 0, 100),
            entry(b"00pc", KEYFRAME, 8),
            entry(b"00dc", KEYFRAME, 100),
            entry(b"01wb", KEYFRAME, 50),
        ];
        let file =
            riff(&[hdrl(&streams), list(b"movi", &[chunk(b"JUNK", &[0; 4096])]), chunk(b"idx1", &entries.concat())]);
        // Video frames 0 and 3 are keyframes; the palette change is no frame. 3 / 25 = 0.12 s.
        assert_eq!(keyframes(file, 1024).await, Some(vec![0.0, 0.12]));
    }

    /// A standard index of stream 0 whose frames are keyframes or not.
    fn ix00(keys: &[bool]) -> Vec<u8> {
        let header = [vec![2, 0, 0, INDEX_OF_CHUNKS], le32(&[keys.len() as u32]), b"00dc".to_vec(), vec![0; 12]];
        let entries = keys.iter().map(|&key| le32(&[0, if key { 100 } else { NOT_KEYFRAME | 100 }]));
        chunk(b"ix00", &[header.concat(), entries.collect::<Vec<_>>().concat()].concat())
    }

    /// A super index pointing at chunks at `(offset, size)`.
    fn indx(indexes: &[(u64, u32)]) -> Vec<u8> {
        let header = [vec![4, 0, 0, INDEX_OF_INDEXES], le32(&[indexes.len() as u32]), b"00dc".to_vec(), vec![0; 12]];
        let entries = indexes.iter().map(|&(offset, size)| [offset.to_le_bytes().to_vec(), le32(&[size, 0])].concat());
        chunk(b"indx", &[header.concat(), entries.collect::<Vec<_>>().concat()].concat())
    }

    #[tokio::test]
    async fn open_dml_indexes_come_before_idx1() {
        let (first, second) = (ix00(&[true, false, false]), ix00(&[false, true]));
        let hdrl_of = |indexes: &[(u64, u32)]| hdrl(&[strl(b"vids", 1, 25, 0, Some(indx(indexes)))]);
        let at_first = (12 + hdrl_of(&[(0, 0); 2]).len() + 12) as u64;
        let junk = chunk(b"JUNK", &[0; 4096]);
        let at_second = at_first + (first.len() + junk.len()) as u64;
        let hdrl = hdrl_of(&[(at_first, first.len() as u32), (at_second, second.len() as u32)]);
        // An idx1 that calls every frame a keyframe, which the OpenDML index overrules.
        let idx1 = entry(b"00dc", KEYFRAME, 100).repeat(5);
        let file = riff(&[hdrl, list(b"movi", &[first, junk, second]), chunk(b"idx1", &idx1)]);
        // Frames 0 and 3 + 1 = 4 are keyframes: 0 and 4 / 25 = 0.16 s.
        assert_eq!(keyframes(file, 512).await, Some(vec![0.0, 0.16]));
    }

    #[tokio::test]
    async fn frames_count_from_dw_start() {
        let key = |n: usize| entry(b"00dc", if n % 24 == 0 { KEYFRAME } else { 0 }, 100);
        let entries: Vec<u8> = (0..30).flat_map(key).collect();
        let file =
            riff(&[hdrl(&[strl(b"vids", 1001, 24_000, 24, None)]), list(b"movi", &[]), chunk(b"idx1", &entries)]);
        // Frames 0 and 24 are numbers 24 and 48: 24 × 1001 / 24000 = 1.001 s, 48 × 1001 / 24000 = 2.002 s.
        assert_eq!(keyframes(file, 1024).await, Some(vec![1.001, 2.002]));
    }

    #[tokio::test]
    async fn a_zero_rate_has_no_list() {
        let entries = entry(b"00dc", KEYFRAME, 100);
        let file = riff(&[hdrl(&[strl(b"vids", 1, 0, 0, None)]), list(b"movi", &[]), chunk(b"idx1", &entries)]);
        assert_eq!(keyframes(file, 1024).await, None);
    }

    #[test]
    fn a_standard_index_marks_frames_that_are_not_keyframes() {
        let body = |index: Vec<u8>| index[8..].to_vec();
        assert_eq!(standard_index(&body(ix00(&[true, false, true])), 0), Some(vec![true, false, true]));
        assert_eq!(standard_index(&body(ix00(&[true])), 1), None);
    }
}
