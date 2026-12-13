//! Keyframes of a Matroska or WebM file, from its Cues.
//!
//! A Cue point names a time and, per track, the cluster holding a keyframe at that time. Its
//! `CueTime` is the keyframe block's timestamp in Segment ticks of `TimestampScale` nanoseconds.
//! ffmpeg's Matroska demuxer gives a block exactly that timestamp as its pts, on a time base of
//! `TimestampScale` / 1e9 s, and `-copyts` keeps it, so `CueTime` × `TimestampScale` / 1e9 is the
//! time ffmpeg gives the keyframe.

use super::{LARGEST_READ, ReadAt, prefix, range};

/// The EBML header that opens the file.
const EBML: u64 = 0x1A45_DFA3;
/// The Segment, which holds everything else.
const SEGMENT: u64 = 0x1853_8067;
/// Where the Segment's other level-1 elements are, relative to the Segment's body.
const SEEK_HEAD: u64 = 0x114D_9B74;
/// One entry of a SeekHead.
const SEEK: u64 = 0x4DBB;
/// The ID of the element a Seek points at.
const SEEK_ID: u64 = 0x53AB;
/// Where the element a Seek points at starts, relative to the Segment's body.
const SEEK_POSITION: u64 = 0x53AC;
/// The Segment's information.
const INFO: u64 = 0x1549_A966;
/// Nanoseconds per Segment tick.
const TIMESTAMP_SCALE: u64 = 0x2A_D7B1;
/// The tracks.
const TRACKS: u64 = 0x1654_AE6B;
/// One track.
const TRACK_ENTRY: u64 = 0xAE;
/// The number blocks and Cues name the track by.
const TRACK_NUMBER: u64 = 0xD7;
/// What the track holds: 1 is video.
const TRACK_TYPE: u64 = 0x83;
/// A deprecated factor on the track's timestamps, 1.0 in every file made this century.
const TRACK_TIMESTAMP_SCALE: u64 = 0x2331_4F;
/// The index of keyframes.
const CUES: u64 = 0x1C53_BB6B;
/// One time in the index.
const CUE_POINT: u64 = 0xBB;
/// The time of a Cue point, in Segment ticks.
const CUE_TIME: u64 = 0xB3;
/// Where a track's keyframe at a Cue point's time is.
const CUE_TRACK_POSITIONS: u64 = 0xB7;
/// The track a `CueTrackPositions` is about.
const CUE_TRACK: u64 = 0xF7;
/// The `TrackType` of video.
const VIDEO: u64 = 1;
/// Nanoseconds per tick when the Info gives no `TimestampScale`: the spec's default.
const DEFAULT_SCALE: u64 = 1_000_000;
/// Bytes read where a SeekHead points: enough for the element whole when it is small, as most Cues
/// are, so one read does.
const FIRST_LOOK: u64 = 64 * 1024;

/// A level-1 element whose header is in the head: its ID, where its body starts in the file, and
/// its body's size.
#[derive(Debug, PartialEq)]
struct Element {
    id: u64,
    body: u64,
    size: u64,
}

/// What the head says of the Segment: where its body starts and ends in the file, the level-1
/// elements the head shows, and the SeekHeads' entries as ID and position.
struct Layout {
    start: u64,
    end: u64,
    walked: Vec<Element>,
    seeks: Vec<(u64, u64)>,
}

/// The times of the first video track's Cue points, in seconds, in the Cues' order.
pub(super) async fn read(file: &impl ReadAt, head: &[u8]) -> Option<Vec<f64>> {
    let (start, end) = segment(head, file.size())?;
    let walked = level_one(head, start, end);
    let mut seeks = Vec::new();
    for element in walked.iter().filter(|element| element.id == SEEK_HEAD) {
        seeks.extend(seek_entries(&body(file, head, element, end).await?));
    }
    // A SeekHead may point at a second one, often at the end of the file, which then lists the
    // Cues. Its entries count too, but a SeekHead it points at in turn is not followed.
    if let Some(&(_, position)) = seeks.iter().find(|&&(id, _)| id == SEEK_HEAD) {
        let second = at(file, head, start.checked_add(position)?, SEEK_HEAD, end).await?;
        seeks.extend(seek_entries(&second));
    }
    let layout = Layout { start, end, walked, seeks };
    let scale = timestamp_scale(&find(file, head, &layout, INFO).await?)?;
    let track = video_track(&find(file, head, &layout, TRACKS).await?)?;
    let cues = find(file, head, &layout, CUES).await?;
    let seconds = |time: u64| (u128::from(time) * u128::from(scale)) as f64 / 1e9;
    Some(cue_times(&cues, track).into_iter().map(seconds).collect())
}

/// The body of the Segment's level-1 element `id`: one the head shows, or else one a SeekHead
/// points at.
async fn find(file: &impl ReadAt, head: &[u8], layout: &Layout, id: u64) -> Option<Vec<u8>> {
    if let Some(element) = layout.walked.iter().find(|element| element.id == id) {
        return body(file, head, element, layout.end).await;
    }
    let &(_, position) = layout.seeks.iter().find(|&&(seek, _)| seek == id)?;
    at(file, head, layout.start.checked_add(position)?, id, layout.end).await
}

/// The body of an element the head shows, read past the head when it runs on.
async fn body(file: &impl ReadAt, head: &[u8], element: &Element, end: u64) -> Option<Vec<u8>> {
    let stop = element.body.checked_add(element.size)?;
    if stop > end || element.size > LARGEST_READ {
        return None;
    }
    range(file, head, element.body, stop).await
}

/// The body of the element at `position` in the file, which must be an `id`. One read when the
/// element is small, two when it is not.
async fn at(file: &impl ReadAt, head: &[u8], position: u64, id: u64, end: u64) -> Option<Vec<u8>> {
    if position >= end {
        return None;
    }
    let first = prefix(file, head, position, FIRST_LOOK.min(end - position)).await?;
    let (found, Some(size), length) = header(&first)? else {
        return None;
    };
    let body = position.checked_add(length as u64)?;
    let stop = body.checked_add(size)?;
    if found != id || stop > end || size > LARGEST_READ {
        return None;
    }
    let have = first.get(length..)?;
    if let Some(whole) = usize::try_from(size).ok().and_then(|size| have.get(..size)) {
        return Some(whole.to_vec());
    }
    let mut whole = have.to_vec();
    whole.extend(range(file, head, body + have.len() as u64, stop).await?);
    Some(whole)
}

/// Where the Segment's body starts and ends in the file. A Segment of unknown size, as a live
/// recording leaves, runs to the end of the file.
fn segment(head: &[u8], file_size: u64) -> Option<(u64, u64)> {
    let (EBML, Some(size), length) = header(head)? else {
        return None;
    };
    let at = length.checked_add(usize::try_from(size).ok()?)?;
    let (SEGMENT, size, length) = header(head.get(at..)?)? else {
        return None;
    };
    let start = u64::try_from(at.checked_add(length)?).ok()?;
    let end = match size {
        Some(size) => start.checked_add(size)?.min(file_size),
        None => file_size,
    };
    Some((start, end))
}

/// The Segment's level-1 elements whose headers are in the head, in order. The walk stops at an
/// element of unknown size, a Cluster being written live, since nothing says where it ends.
fn level_one(head: &[u8], start: u64, end: u64) -> Vec<Element> {
    let mut walked = Vec::new();
    let mut at = start;
    while at < end {
        let Some(bytes) = usize::try_from(at).ok().and_then(|at| head.get(at..)) else { break };
        let Some((id, Some(size), length)) = header(bytes) else { break };
        let body = at + length as u64;
        walked.push(Element { id, body, size });
        let Some(next) = body.checked_add(size) else { break };
        at = next;
    }
    walked
}

/// The entries of a SeekHead, as the ID each points at and its position.
fn seek_entries(seek_head: &[u8]) -> Vec<(u64, u64)> {
    let entries = elements(seek_head).filter(|&(id, _)| id == SEEK);
    entries
        .filter_map(|(_, seek)| {
            let (mut target, mut position) = (None, None);
            for (id, body) in elements(seek) {
                match id {
                    SEEK_ID => target = uint(body),
                    SEEK_POSITION => position = uint(body),
                    _ => {}
                }
            }
            Some((target?, position?))
        })
        .collect()
}

/// Nanoseconds per Segment tick, from the Info.
fn timestamp_scale(info: &[u8]) -> Option<u64> {
    let scale = match elements(info).find(|&(id, _)| id == TIMESTAMP_SCALE) {
        Some((_, body)) => uint(body)?,
        None => DEFAULT_SCALE,
    };
    (scale > 0).then_some(scale)
}

/// The number of the first video track. `None` when there is none, or when it scales its own
/// timestamps, which ffmpeg folds into the time base and the Cues do not.
fn video_track(tracks: &[u8]) -> Option<u64> {
    let is_video = |entry: &[u8]| elements(entry).any(|(id, body)| id == TRACK_TYPE && uint(body) == Some(VIDEO));
    let (_, entry) = elements(tracks).find(|&(id, entry)| id == TRACK_ENTRY && is_video(entry))?;
    if let Some((_, scale)) = elements(entry).find(|&(id, _)| id == TRACK_TIMESTAMP_SCALE)
        && float(scale)? != 1.0
    {
        return None;
    }
    let (_, number) = elements(entry).find(|&(id, _)| id == TRACK_NUMBER)?;
    uint(number).filter(|&number| number > 0)
}

/// The `CueTime` of every Cue point that places a keyframe of `track`. A point whose positions
/// name no track breaks the spec, which makes `CueTrack` mandatory, and is skipped.
fn cue_times(cues: &[u8], track: u64) -> Vec<u64> {
    let points = elements(cues).filter(|&(id, _)| id == CUE_POINT);
    points
        .filter_map(|(_, point)| {
            let mut time = None;
            let mut ours = false;
            for (id, body) in elements(point) {
                match id {
                    CUE_TIME => time = uint(body),
                    CUE_TRACK_POSITIONS => {
                        ours |= elements(body).any(|(id, body)| id == CUE_TRACK && uint(body) == Some(track));
                    }
                    _ => {}
                }
            }
            time.filter(|_| ours)
        })
        .collect()
}

/// The whole elements at the start of `bytes`, as ID and body, up to the first one that is cut off
/// or of unknown size. Void and CRC elements come out as any other, and callers skip them.
fn elements(mut bytes: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    std::iter::from_fn(move || {
        let (id, size, length) = header(bytes)?;
        let size = usize::try_from(size?).ok()?;
        let rest = bytes.get(length..)?;
        let body = rest.get(..size)?;
        bytes = rest.get(size..)?;
        Some((id, body))
    })
}

/// An element's ID, its body's size (`None` for the unknown-size marker, all value bits set), and
/// the length of the header. IDs take 1 to 4 bytes, sizes 1 to 8.
fn header(bytes: &[u8]) -> Option<(u64, Option<u64>, usize)> {
    let id_width = width(*bytes.first()?).filter(|&n| n <= 4)?;
    let id = uint(bytes.get(..id_width)?)?;
    let size_width = width(*bytes.get(id_width)?)?;
    let mask = (1u64 << (7 * size_width)) - 1;
    let size = uint(bytes.get(id_width..id_width + size_width)?)? & mask;
    Some((id, (size != mask).then_some(size), id_width + size_width))
}

/// The byte length of an EBML variable-length integer, from its first byte.
fn width(first: u8) -> Option<usize> {
    (first != 0).then(|| first.leading_zeros() as usize + 1)
}

/// A big-endian unsigned integer of up to 8 bytes. An empty one is 0, as EBML says.
fn uint(bytes: &[u8]) -> Option<u64> {
    (bytes.len() <= 8).then(|| bytes.iter().fold(0, |n, &b| n << 8 | u64::from(b)))
}

/// A big-endian float of 4 or 8 bytes.
fn float(bytes: &[u8]) -> Option<f64> {
    match *bytes {
        [a, b, c, d] => Some(f32::from_be_bytes([a, b, c, d]).into()),
        [a, b, c, d, e, f, g, h] => Some(f64::from_be_bytes([a, b, c, d, e, f, g, h])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::Memory;
    use super::*;

    const CLUSTER: u64 = 0x1F43_B675;
    const VOID: u64 = 0xEC;
    const AUDIO: u64 = 2;

    /// The fewest big-endian bytes that hold `n`, at least one.
    fn bytes_of(n: u64) -> Vec<u8> {
        let bytes = n.to_be_bytes();
        let skip = bytes.iter().take_while(|&&b| b == 0).count().min(7);
        bytes[skip..].to_vec()
    }

    /// An element with the shortest size field that holds its body's length.
    fn element(id: u64, body: &[u8]) -> Vec<u8> {
        let n = body.len() as u64;
        let width = (1..=8).find(|&w| n < (1u64 << (7 * w)) - 1).unwrap();
        let size = ((1u64 << (7 * width)) | n).to_be_bytes();
        [bytes_of(id), size[8 - width as usize..].to_vec(), body.to_vec()].concat()
    }

    fn ebml_header() -> Vec<u8> {
        element(EBML, &element(0x4282, b"webm"))
    }

    fn file(segment: &[u8]) -> Vec<u8> {
        [ebml_header(), element(SEGMENT, segment)].concat()
    }

    fn info_of(scale: Option<u64>) -> Vec<u8> {
        let scale = scale.map(|scale| element(TIMESTAMP_SCALE, &bytes_of(scale))).unwrap_or_default();
        element(INFO, &[scale, element(0x4489, &60_000.0f64.to_be_bytes())].concat())
    }

    /// Tracks of `(number, type)`.
    fn tracks_of(entries: &[(u64, u64)]) -> Vec<u8> {
        let entries = entries.iter().map(|&(number, kind)| {
            element(
                TRACK_ENTRY,
                &[element(TRACK_NUMBER, &bytes_of(number)), element(TRACK_TYPE, &bytes_of(kind))].concat(),
            )
        });
        element(TRACKS, &entries.collect::<Vec<_>>().concat())
    }

    /// Cues of `(time, track)`, where track 0 leaves `CueTrack` out.
    fn cues_of(points: &[(u64, u64)]) -> Vec<u8> {
        let points = points.iter().map(|&(time, track)| {
            let cue_track = if track == 0 { Vec::new() } else { element(CUE_TRACK, &bytes_of(track)) };
            let positions = element(CUE_TRACK_POSITIONS, &[cue_track, element(0xF1, &[0])].concat());
            element(CUE_POINT, &[element(CUE_TIME, &bytes_of(time)), positions].concat())
        });
        element(CUES, &points.collect::<Vec<_>>().concat())
    }

    /// A SeekHead of `(id, position)`. Positions take 8 bytes, so its length does not depend on them,
    /// and a SeekHead with every position 0 is as long as the real one.
    fn seek_head_of(seeks: &[(u64, u64)]) -> Vec<u8> {
        let seeks = seeks.iter().map(|&(id, position)| {
            element(SEEK, &[element(SEEK_ID, &bytes_of(id)), element(SEEK_POSITION, &position.to_be_bytes())].concat())
        });
        element(SEEK_HEAD, &seeks.collect::<Vec<_>>().concat())
    }

    fn filler(id: u64, length: usize) -> Vec<u8> {
        element(id, &vec![0; length])
    }

    /// The reader's answer for `file` when only its first `head` bytes were read up front.
    async fn keyframes(file: Vec<u8>, head: usize) -> Option<Vec<f64>> {
        let head = file[..head.min(file.len())].to_vec();
        read(&Memory(file), &head).await
    }

    #[tokio::test]
    async fn cues_are_found_through_the_seek_head() {
        let (info, tracks) = (info_of(None), tracks_of(&[(1, VIDEO)]));
        let (cluster, cues) = (filler(CLUSTER, 4096), cues_of(&[(0, 1), (2002, 1), (4004, 1)]));
        let at_info = seek_head_of(&[(INFO, 0), (TRACKS, 0), (CUES, 0)]).len() as u64;
        let at_tracks = at_info + info.len() as u64;
        let at_cues = at_tracks + (tracks.len() + cluster.len()) as u64;
        let seek_head = seek_head_of(&[(INFO, at_info), (TRACKS, at_tracks), (CUES, at_cues)]);
        let segment = [seek_head, info, tracks, cluster, cues].concat();
        // At the default 1,000,000 ns a tick, CueTime 2002 is 2.002 s.
        assert_eq!(keyframes(file(&segment), 256).await, Some(vec![0.0, 2.002, 4.004]));
    }

    #[tokio::test]
    async fn cues_are_found_through_a_second_seek_head() {
        let (info, tracks) = (info_of(None), tracks_of(&[(1, VIDEO)]));
        let (cluster, cues) = (filler(CLUSTER, 4096), cues_of(&[(0, 1), (5005, 1)]));
        let at_info = seek_head_of(&[(INFO, 0), (TRACKS, 0), (SEEK_HEAD, 0)]).len() as u64;
        let at_tracks = at_info + info.len() as u64;
        let at_cues = at_tracks + (tracks.len() + cluster.len()) as u64;
        let at_second = at_cues + cues.len() as u64;
        let first = seek_head_of(&[(INFO, at_info), (TRACKS, at_tracks), (SEEK_HEAD, at_second)]);
        let second = seek_head_of(&[(CUES, at_cues)]);
        let segment = [first, info, tracks, cluster, cues, second].concat();
        // CueTime 5005 ms is 5.005 s.
        assert_eq!(keyframes(file(&segment), 256).await, Some(vec![0.0, 5.005]));
    }

    #[tokio::test]
    async fn cues_the_head_holds_are_found_without_a_seek_head() {
        let cues = cues_of(&[(0, 1), (1001, 1), (3003, 1)]);
        let segment =
            [info_of(None), tracks_of(&[(1, VIDEO)]), filler(VOID, 100), cues, filler(CLUSTER, 4096)].concat();
        // 1001 and 3003 ms.
        assert_eq!(keyframes(file(&segment), 1024).await, Some(vec![0.0, 1.001, 3.003]));
    }

    #[tokio::test]
    async fn cue_times_follow_the_timestamp_scale() {
        let cues = cues_of(&[(0, 1), (25_000, 1), (50_000, 1)]);
        let segment = [info_of(Some(100_000)), tracks_of(&[(1, VIDEO)]), cues].concat();
        // 25,000 ticks of 100,000 ns are 2.5 s.
        assert_eq!(keyframes(file(&segment), 1024).await, Some(vec![0.0, 2.5, 5.0]));
    }

    #[tokio::test]
    async fn only_the_video_tracks_points_count() {
        let tracks = tracks_of(&[(1, AUDIO), (2, VIDEO)]);
        // The point at 3000 names no track and is skipped.
        let cues = cues_of(&[(0, 1), (0, 2), (1500, 1), (2000, 2), (3000, 0), (4000, 2)]);
        let segment = [info_of(None), tracks, cues].concat();
        assert_eq!(keyframes(file(&segment), 1024).await, Some(vec![0.0, 2.0, 4.0]));
    }

    #[tokio::test]
    async fn a_segment_of_unknown_size_runs_to_the_end_of_the_file() {
        let segment = [info_of(None), tracks_of(&[(1, VIDEO)]), cues_of(&[(0, 1), (4170, 1)])].concat();
        let unknown = [0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];
        let file = [ebml_header(), bytes_of(SEGMENT), unknown.to_vec(), segment].concat();
        // 4170 ms.
        assert_eq!(keyframes(file, 1024).await, Some(vec![0.0, 4.17]));
    }

    #[tokio::test]
    async fn a_file_without_cues_has_no_list() {
        let (info, tracks) = (info_of(None), tracks_of(&[(1, VIDEO)]));
        let at_info = seek_head_of(&[(INFO, 0), (TRACKS, 0)]).len() as u64;
        let seek_head = seek_head_of(&[(INFO, at_info), (TRACKS, at_info + info.len() as u64)]);
        let segment = [seek_head, info, tracks, filler(CLUSTER, 4096)].concat();
        assert_eq!(keyframes(file(&segment), 256).await, None);
    }

    #[tokio::test]
    async fn cues_past_the_end_of_the_file_are_no_list() {
        let (info, tracks) = (info_of(None), tracks_of(&[(1, VIDEO)]));
        let at_info = seek_head_of(&[(INFO, 0), (TRACKS, 0), (CUES, 0)]).len() as u64;
        let at_tracks = at_info + info.len() as u64;
        let seek_head = seek_head_of(&[(INFO, at_info), (TRACKS, at_tracks), (CUES, 1_000_000)]);
        let segment = [seek_head, info, tracks, filler(CLUSTER, 4096)].concat();
        assert_eq!(keyframes(file(&segment), 256).await, None);
    }

    #[test]
    fn sizes_take_one_to_eight_bytes_and_all_ones_is_unknown() {
        let read = [
            header(&[0xEC, 0x82]),
            header(&[0xEC, 0x40, 0x02]),
            header(&[0xEC, 0x01, 0, 0, 0, 0, 0, 0, 0x02]),
            header(&[0x18, 0x53, 0x80, 0x67, 0xFF]),
            header(&[0x18, 0x53, 0x80, 0x67, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]),
            header(&[0xEC, 0x00]),
        ];
        let segment = Some((SEGMENT, None, 5));
        let long_segment = Some((SEGMENT, None, 12));
        assert_eq!(
            read,
            [Some((VOID, Some(2), 2)), Some((VOID, Some(2), 3)), Some((VOID, Some(2), 9)), segment, long_segment, None]
        );
    }
}
