//! Reading the boxes an MP4 file is made of.

use std::collections::HashMap;

/// The earliest time, in seconds, any track of the first fragment of `segment` starts at, by the
/// timescales `init` gives each track.
pub(super) fn start_of(init: &[u8], segment: &[u8]) -> Option<f64> {
    let moov = child(init, b"moov")?;
    let mut scales = HashMap::new();
    for trak in children(moov, b"trak") {
        let tkhd = child(trak, b"tkhd")?;
        let id = uint(tkhd.get(if tkhd.first()? == &1 { 20..24 } else { 12..16 })?);
        let mdhd = child(child(trak, b"mdia")?, b"mdhd")?;
        let scale = uint(mdhd.get(if mdhd.first()? == &1 { 20..24 } else { 12..16 })?);
        scales.insert(id, scale);
    }
    let moof = child(segment, b"moof")?;
    let mut earliest: Option<f64> = None;
    for traf in children(moof, b"traf") {
        let id = uint(child(traf, b"tfhd")?.get(4..8)?);
        let tfdt = child(traf, b"tfdt")?;
        let base = uint(tfdt.get(if tfdt.first()? == &1 { 4..12 } else { 4..8 })?);
        let scale = *scales.get(&id).filter(|scale| **scale > 0)?;
        let start = base as f64 / scale as f64;
        earliest = Some(earliest.map_or(start, |e| e.min(start)));
    }
    earliest
}

/// The big-endian number `bytes` hold.
pub(super) fn uint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |n, &b| n << 8 | u64::from(b))
}

/// The boxes directly inside `data`: each one's type and contents.
pub(super) fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let size = uint(data.get(..4)?);
        let kind = data.get(4..8)?;
        let (head, size) = match size {
            0 => (8, data.len() as u64),
            1 => (16, uint(data.get(8..16)?)),
            size => (8, size),
        };
        let size = usize::try_from(size).ok().filter(|size| *size >= head && *size <= data.len())?;
        let body = &data[head..size];
        data = &data[size..];
        Some((kind, body))
    })
}

/// The contents of the first box of type `kind` directly inside `data`.
pub(super) fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    children(data, kind).next()
}

/// The contents of every box of type `kind` directly inside `data`.
pub(super) fn children<'a>(data: &'a [u8], kind: &[u8; 4]) -> impl Iterator<Item = &'a [u8]> {
    boxes(data).filter(move |(found, _)| *found == kind).map(|(_, body)| body)
}

/// Boxes built in tests.
#[cfg(test)]
pub(super) mod made {
    pub fn mp4_box(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
        let body: Vec<u8> = parts.concat();
        [&(body.len() as u32 + 8).to_be_bytes()[..], kind, &body].concat()
    }

    pub fn track(id: u32, scale: u32) -> Vec<u8> {
        let tkhd = mp4_box(b"tkhd", &[&[0; 12], &id.to_be_bytes(), &[0; 4]]);
        let mdhd = mp4_box(b"mdhd", &[&[0; 12], &scale.to_be_bytes(), &[0; 8]]);
        mp4_box(b"trak", &[&tkhd, &mp4_box(b"mdia", &[&mdhd])])
    }

    pub fn fragment(id: u32, base: u64) -> Vec<u8> {
        let tfhd = mp4_box(b"tfhd", &[&[0, 2, 0, 0], &id.to_be_bytes()]);
        let tfdt = mp4_box(b"tfdt", &[&[1, 0, 0, 0], &base.to_be_bytes()]);
        mp4_box(b"traf", &[&tfhd, &tfdt])
    }
}

#[cfg(test)]
mod tests {
    use super::made::*;
    use super::*;

    #[test]
    fn a_segment_starts_at_its_earliest_track() {
        let init = [mp4_box(b"ftyp", &[b"iso5"]), mp4_box(b"moov", &[&track(1, 16_000), &track(2, 48_000)])].concat();
        let segment = [
            mp4_box(b"styp", &[b"msdf"]),
            mp4_box(b"moof", &[&mp4_box(b"mfhd", &[&[0; 8]]), &fragment(2, 960_000), &fragment(1, 318_672)]),
            mp4_box(b"mdat", &[&[0; 32]]),
        ]
        .concat();
        assert_eq!(start_of(&init, &segment), Some(19.917));
        assert_eq!(start_of(&init, b"not an mp4"), None);
        assert_eq!(start_of(&segment, &segment), None, "a segment holds no track list");
    }
}
