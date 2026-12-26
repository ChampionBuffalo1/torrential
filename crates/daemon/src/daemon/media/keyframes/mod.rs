//! Where a video's keyframes are, read from the file's own index: Matroska's Cues, MP4's sample
//! tables and AVI's indexes. With the picture copied, HLS segments can start only at keyframes, so
//! each reader gives the times ffmpeg gives those frames with `-copyts`: the file's own clock.
//!
//! A file with no index read here, or one that cannot be trusted, has no list, and is
//! scanned by `media/scan.rs` instead. Every read is bounded, and the reads are few, as each may
//! wait for the torrent to fetch its pieces.

mod avi;
mod matroska;
mod mp4;

use std::future::Future;

/// The bytes read first. The probe has already fetched them, and they hold the headers of a
/// Matroska file, a fast-start MP4 and an AVI.
const HEAD: u64 = crate::playback::media::RUNTIME_BYTES;
/// The most bytes one index may take. The Cues of a long film are a few megabytes, so anything far
/// larger is damage, not an index.
const LARGEST_READ: u64 = 64 * 1024 * 1024;
/// Keyframes closer than this, in seconds, are one keyframe listed twice.
const SAME: f64 = 0.001;
/// Box types that open an MP4 or QuickTime file, as `FIRST_BOXES` in `playback/media.rs`.
const FIRST_BOXES: [&[u8]; 7] = [b"ftyp", b"moov", b"mdat", b"free", b"skip", b"wide", b"pnot"];
/// What every Matroska and WebM file starts with: the ID of its EBML header.
pub const EBML_MAGIC: [u8; 4] = [0x1A, 0x45, 0xDF, 0xA3];

/// Random access to a file's bytes, which may wait for a torrent to fetch them.
pub trait ReadAt {
    /// The file's length in bytes.
    fn size(&self) -> u64;
    /// Bytes `start..end`, clamped to the file.
    fn read_at(&self, start: u64, end: u64) -> impl Future<Output = std::io::Result<Vec<u8>>> + Send;
}

/// The containers whose index is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Matroska,
    Mp4,
    Avi,
}

/// The keyframe times of the file's first video track, in seconds, ascending and without repeats,
/// or `None` when the file keeps no index this module reads or the index cannot be trusted.
pub async fn read(file: &impl ReadAt) -> Option<Vec<f64>> {
    let head = file.read_at(0, HEAD.min(file.size())).await.ok()?;
    let times = match kind(&head)? {
        Kind::Matroska => matroska::read(file, &head).await?,
        Kind::Mp4 => mp4::read(file, &head).await?,
        Kind::Avi => avi::read(file, &head).await?,
    };
    tidy(times)
}

/// The container, from the file's first bytes. The name is not trusted: torrents carry MP4s named
/// `.mkv` and worse.
fn kind(head: &[u8]) -> Option<Kind> {
    if head.starts_with(&EBML_MAGIC) {
        Some(Kind::Matroska)
    } else if head.get(..4) == Some(&b"RIFF"[..]) && head.get(8..12) == Some(&b"AVI "[..]) {
        Some(Kind::Avi)
    } else if FIRST_BOXES.contains(&head.get(4..8)?) {
        Some(Kind::Mp4)
    } else {
        None
    }
}

/// `times` ascending, without values that are not numbers and without repeats, or `None` when
/// nothing is left. Indexes may list a keyframe twice, once per track position or fragment.
pub(super) fn tidy(mut times: Vec<f64>) -> Option<Vec<f64>> {
    times.retain(|time| time.is_finite());
    times.sort_by(f64::total_cmp);
    let mut kept: Vec<f64> = Vec::with_capacity(times.len());
    for time in times {
        if kept.last().is_none_or(|&last| time - last >= SAME) {
            kept.push(time);
        }
    }
    (!kept.is_empty()).then_some(kept)
}

/// Bytes `start..end` of the file, from `head` when it holds them. `None` when they run past the
/// file's end or past `LARGEST_READ`, or the read fails.
async fn range(file: &impl ReadAt, head: &[u8], start: u64, end: u64) -> Option<Vec<u8>> {
    let held = usize::try_from(start).ok().zip(usize::try_from(end).ok()).and_then(|(from, to)| head.get(from..to));
    if let Some(bytes) = held {
        return Some(bytes.to_vec());
    }
    if start > end || end > file.size() || end - start > LARGEST_READ {
        return None;
    }
    let bytes = file.read_at(start, end).await.ok()?;
    (bytes.len() as u64 == end - start).then_some(bytes)
}

/// Up to `most` bytes from `start`, fewer where the file ends first: enough for a header whose
/// length is not known before it is read.
async fn prefix(file: &impl ReadAt, head: &[u8], start: u64, most: u64) -> Option<Vec<u8>> {
    let end = start.checked_add(most)?.min(file.size());
    range(file, head, start, end).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file held in memory.
    pub(super) struct Memory(pub(super) Vec<u8>);

    impl ReadAt for Memory {
        fn size(&self) -> u64 {
            self.0.len() as u64
        }

        fn read_at(&self, start: u64, end: u64) -> impl Future<Output = std::io::Result<Vec<u8>>> + Send {
            let end = usize::try_from(end).unwrap_or(usize::MAX).min(self.0.len());
            let start = usize::try_from(start).unwrap_or(usize::MAX).min(end);
            std::future::ready(Ok(self.0[start..end].to_vec()))
        }
    }

    #[test]
    fn the_first_bytes_name_the_container() {
        let matroska = [0x1A, 0x45, 0xDF, 0xA3, 0x9F, 0x42, 0x86, 0x81, 0x01];
        let avi = b"RIFF\x00\x10\x00\x00AVI LIST\x00\x01\x00\x00hdrl";
        let wav = b"RIFF\x00\x10\x00\x00WAVEfmt ";
        let mp4 = b"\x00\x00\x00\x18ftypisom\x00\x00\x02\x00";
        let moov_first = b"\x00\x00\x01\x00moov\x00\x00\x00\x6cmvhd";
        let free_first = b"\x00\x00\x00\x08free\x00\x00\x00\x08mdat";
        let ts = [0x47, 0x40, 0x00, 0x10].repeat(4);
        let read = [
            kind(&matroska),
            kind(avi),
            kind(wav),
            kind(mp4),
            kind(moov_first),
            kind(free_first),
            kind(&ts),
            kind(&[]),
        ];
        assert_eq!(
            read,
            [
                Some(Kind::Matroska),
                Some(Kind::Avi),
                None,
                Some(Kind::Mp4),
                Some(Kind::Mp4),
                Some(Kind::Mp4),
                None,
                None
            ]
        );
    }

    #[tokio::test]
    async fn a_transport_stream_has_no_list() {
        let ts = [0x47, 0x40, 0x00, 0x10].repeat(47 * 100);
        assert_eq!(read(&Memory(ts)).await, None);
        assert_eq!(read(&Memory(Vec::new())).await, None);
    }

    #[test]
    fn times_come_sorted_without_repeats_or_non_numbers() {
        // 2.0005 is within a millisecond of 2.0, and 4.0 is listed twice.
        let times = vec![4.0, 0.0, f64::NAN, 2.0, 2.0005, 4.0, f64::INFINITY, 6.006];
        assert_eq!(tidy(times), Some(vec![0.0, 2.0, 4.0, 6.006]));
    }

    #[test]
    fn an_empty_list_is_no_list() {
        assert_eq!(tidy(Vec::new()), None);
        assert_eq!(tidy(vec![f64::NAN]), None);
    }

    #[tokio::test]
    async fn reads_go_past_the_head_only_within_the_file_and_the_cap() {
        let file = Memory((0..=255).collect());
        let head = &file.0[..16];
        let read = [
            range(&file, head, 4, 8).await,
            range(&file, head, 250, 256).await,
            range(&file, head, 250, 257).await,
            range(&file, head, 8, 4).await,
            prefix(&file, head, 254, 16).await,
        ];
        assert_eq!(
            read,
            [Some(vec![4, 5, 6, 7]), Some(vec![250, 251, 252, 253, 254, 255]), None, None, Some(vec![254, 255])]
        );
    }
}
