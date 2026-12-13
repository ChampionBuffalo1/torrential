//! Reading the boxes an MP4 file is made of.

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
pub mod made {
    pub fn mp4_box(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
        let body: Vec<u8> = parts.concat();
        [&(body.len() as u32 + 8).to_be_bytes()[..], kind, &body].concat()
    }

    /// What ffmpeg writes to its pipe for one rendition of a film `duration` seconds long: an init
    /// of one track in milliseconds, of sample entry `entry`, then one fragment at each of `starts`,
    /// a keyframe followed by `bytes` of media.
    pub fn ffmpeg_output(entry: &[u8; 4], starts: &[f64], duration: f64, bytes: usize) -> Vec<u8> {
        let tkhd = mp4_box(b"tkhd", &[&[0; 12], &1u32.to_be_bytes(), &[0; 4]]);
        let mdhd = mp4_box(b"mdhd", &[&[0; 12], &1000u32.to_be_bytes(), &[0; 8]]);
        let stsd = mp4_box(b"stsd", &[&[0; 8], &mp4_box(entry, &[&[0; 8]])]);
        let minf = mp4_box(b"minf", &[&mp4_box(b"stbl", &[&stsd])]);
        let trak = mp4_box(b"trak", &[&tkhd, &mp4_box(b"mdia", &[&mdhd, &minf])]);
        let trex = mp4_box(b"trex", &[&[0; 4], &1u32.to_be_bytes(), &[0; 16]]);
        let moov = mp4_box(b"moov", &[&mp4_box(b"mvhd", &[&[0; 100]]), &trak, &mp4_box(b"mvex", &[&trex])]);
        let mut written = [mp4_box(b"ftyp", &[b"iso5"]), moov].concat();
        let ends = starts.iter().skip(1).copied().chain([duration]);
        for (&start, end) in starts.iter().zip(ends) {
            let millis = |t: f64| (t * 1000.0).round() as u64;
            // The data is the moof's, and the first sample is a keyframe.
            let tfhd = mp4_box(b"tfhd", &[&0x02_0000u32.to_be_bytes(), &1u32.to_be_bytes()]);
            let tfdt = mp4_box(b"tfdt", &[&[1, 0, 0, 0], &millis(start).to_be_bytes()]);
            let duration = (millis(end) - millis(start)) as u32;
            let trun = mp4_box(
                b"trun",
                &[
                    &0x0000_0305u32.to_be_bytes(),
                    &1u32.to_be_bytes(),
                    &0u32.to_be_bytes(),
                    &0x0200_0000u32.to_be_bytes(),
                    &duration.to_be_bytes(),
                    &(bytes as u32).to_be_bytes(),
                ],
            );
            let traf = mp4_box(b"traf", &[&tfhd, &tfdt, &trun]);
            let moof = mp4_box(b"moof", &[&mp4_box(b"mfhd", &[&[0; 8]]), &traf]);
            written.extend(moof);
            written.extend(mp4_box(b"mdat", &[&vec![(start as u8).wrapping_mul(7); bytes]]));
        }
        written
    }
}
