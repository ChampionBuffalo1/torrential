//! Where the segments of a file start, and the playlists that list them. Every run of ffmpeg and
//! every rendition cuts at the same starts, so what one run wrote always fits what another did.

use std::collections::HashSet;

/// Seconds a segment aims to run.
pub const TARGET: f64 = 4.0;
/// A last segment shorter than this joins the one before it, so a player is never sent a sliver.
const SHORTEST_LAST: f64 = 1.0;
/// How far before a mark a keyframe may sit and still count as on it. Index times are rounded, so
/// a keyframe exactly on a mark can read a hair before it.
const NOISE: f64 = 0.001;

/// Where each segment of one file starts, the same for every run and every rendition.
#[derive(Clone, Debug, PartialEq)]
pub struct Segments {
    /// Seconds, rising, the first always 0.
    starts: Vec<f64>,
    duration: f64,
}

impl Segments {
    /// For a copied picture, which can only be cut at a keyframe: segment 0 starts at 0, and each
    /// next one at the first keyframe at or after the previous start plus `TARGET`. Segments so run
    /// from `TARGET` to `TARGET` plus one keyframe gap. Keyframes at or before 0, or at or after
    /// `duration`, are ignored.
    pub fn at_keyframes(keyframes: &[f64], duration: f64) -> Self {
        let duration = sane(duration);
        let mut inside: Vec<f64> = keyframes.iter().copied().filter(|t| *t > 0.0 && *t < duration).collect();
        inside.sort_by(f64::total_cmp);
        let mut starts = vec![0.0];
        let mut last = 0.0;
        for keyframe in inside {
            if keyframe >= last + TARGET - NOISE {
                starts.push(keyframe);
                last = keyframe;
            }
        }
        Self::ending(starts, duration)
    }

    /// For an encoded picture, whose keyframes ffmpeg forces where we ask: every `TARGET` seconds
    /// from 0.
    pub fn every_target(duration: f64) -> Self {
        let duration = sane(duration);
        let starts =
            (0..=u32::MAX).map(|n| f64::from(n) * TARGET).take_while(|start| *start == 0.0 || *start < duration);
        Self::ending(starts.collect(), duration)
    }

    /// The segments from `starts`, with a short last one joined to the one before.
    fn ending(mut starts: Vec<f64>, duration: f64) -> Self {
        if starts.len() > 1 && starts.last().is_some_and(|last| duration - last < SHORTEST_LAST) {
            starts.pop();
        }
        Self { starts, duration }
    }

    pub fn count(&self) -> u32 {
        u32::try_from(self.starts.len()).unwrap_or(u32::MAX)
    }

    /// Where segment `n` starts, in seconds. Past the last segment, the end of the file.
    pub fn start(&self, n: u32) -> f64 {
        self.starts.get(n as usize).copied().unwrap_or(self.duration)
    }

    /// Where segment `n` ends: where the next one starts, or the end of the file for the last.
    pub fn end(&self, n: u32) -> f64 {
        self.starts.get(n as usize + 1).copied().unwrap_or(self.duration)
    }

    pub fn starts(&self) -> &[f64] {
        &self.starts
    }

    /// The segment holding `t` seconds: the first for a time before it, the last for one past it.
    pub fn holding(&self, t: f64) -> u32 {
        let after = self.starts.partition_point(|start| *start <= t);
        u32::try_from(after.saturating_sub(1)).unwrap_or(u32::MAX)
    }

    /// Seconds the longest segment runs.
    pub fn longest(&self) -> f64 {
        (0..self.count()).map(|n| self.end(n) - self.start(n)).fold(0.0, f64::max)
    }
}

/// A duration a playlist can be made of: a file whose length can't be read runs no time.
fn sane(duration: f64) -> f64 {
    if duration.is_finite() { duration.max(0.0) } else { 0.0 }
}

/// The longest gap between keyframes, counting from 0 and to `duration`. A copied picture's
/// segments run at least this long somewhere.
pub fn widest_gap(keyframes: &[f64], duration: f64) -> f64 {
    let duration = sane(duration);
    let mut times: Vec<f64> = keyframes.iter().copied().filter(|t| *t > 0.0 && *t < duration).collect();
    times.sort_by(f64::total_cmp);
    times.insert(0, 0.0);
    times.push(duration);
    times.windows(2).map(|pair| pair[1] - pair[0]).fold(0.0, f64::max)
}

/// A media playlist, of the picture or of one audio track, whose URIs are `<prefix>init.mp4` and
/// `<prefix><n>.m4s`, relative to the playlist's own URL. `begin` is where a player starts, when
/// it should not start at 0.
pub fn media_playlist(segments: &Segments, prefix: &str, begin: Option<f64>) -> String {
    // RFC 8216 4.3.3.1: every duration rounded to the nearest second must be at most the target,
    // which rounding the longest up always is.
    let target = (segments.longest().ceil() as u64).max(1);
    let mut text = format!(
        "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:{target}\n\
         #EXT-X-INDEPENDENT-SEGMENTS\n"
    );
    if let Some(begin) = begin {
        text.push_str(&format!("#EXT-X-START:TIME-OFFSET={begin:.3},PRECISE=YES\n"));
    }
    text.push_str(&format!("#EXT-X-MAP:URI=\"{prefix}init.mp4\"\n"));
    for n in 0..segments.count() {
        text.push_str(&format!("#EXTINF:{:.3},\n{prefix}{n}.m4s\n", segments.end(n) - segments.start(n)));
    }
    text.push_str("#EXT-X-ENDLIST\n");
    text
}

/// One audio track as the multivariant playlist names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioEntry {
    /// The track's stream number in the file, which its rendition's URI carries.
    pub stream: u32,
    pub name: String,
    pub language: Option<String>,
    pub channels: u32,
    /// The track a player picks unless told otherwise.
    pub default: bool,
}

/// The playlist a player opens first: the picture as one variant and every audio track as a
/// rendition of it, so switching track changes only the sound. `begin` is where the player starts;
/// hls.js takes it from this playlist rather than from the media playlists.
pub fn multivariant(video_codec: &str, bandwidth: u64, audio: &[AudioEntry], begin: f64) -> String {
    let mut text = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n".to_string();
    text.push_str(&format!("#EXT-X-START:TIME-OFFSET={begin:.3},PRECISE=YES\n"));
    // Exactly one rendition of a group is the default.
    let default = audio.iter().position(|entry| entry.default).unwrap_or(0);
    let mut names = HashSet::new();
    for (i, entry) in audio.iter().enumerate() {
        let name = unique(&quoted(&entry.name), &mut names);
        let language = match &entry.language {
            Some(language) => format!("LANGUAGE=\"{}\",", quoted(language)),
            None => String::new(),
        };
        text.push_str(&format!(
            "#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"{name}\",{language}DEFAULT={},AUTOSELECT=YES,\
             CHANNELS=\"{}\",URI=\"audio/{}.m3u8\"\n",
            if i == default { "YES" } else { "NO" },
            entry.channels,
            entry.stream,
        ));
    }
    let video_codec = quoted(video_codec);
    if audio.is_empty() {
        text.push_str(&format!("#EXT-X-STREAM-INF:BANDWIDTH={bandwidth},CODECS=\"{video_codec}\"\n"));
    } else {
        text.push_str(&format!(
            "#EXT-X-STREAM-INF:BANDWIDTH={bandwidth},CODECS=\"{video_codec},mp4a.40.2\",AUDIO=\"audio\"\n"
        ));
    }
    text.push_str("video.m3u8\n");
    text
}

/// `value` fit for a quoted string, which RFC 8216 4.2 says holds no double quote, CR or LF.
fn quoted(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            '"' => '\'',
            '\r' | '\n' => ' ',
            c => c,
        })
        .collect()
}

/// `name`, or `name (2)`, `name (3)`, … when an earlier track took it: names in a group must differ.
fn unique(name: &str, taken: &mut HashSet<String>) -> String {
    let mut candidate = name.to_string();
    let mut k = 2;
    while taken.contains(&candidate) {
        candidate = format!("{name} ({k})");
        k += 1;
    }
    taken.insert(candidate.clone());
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;

    fn starts(segments: &Segments) -> Vec<f64> {
        segments.starts().to_vec()
    }

    #[test]
    fn dense_keyframes_give_segments_of_the_target() {
        let keyframes: Vec<f64> = (1..20).map(f64::from).collect();
        let segments = Segments::at_keyframes(&keyframes, 20.0);
        assert_eq!(starts(&segments), [0.0, 4.0, 8.0, 12.0, 16.0]);
        assert_eq!((segments.count(), segments.end(4), segments.longest()), (5, 20.0, 4.0));
    }

    #[test]
    fn far_apart_keyframes_give_segments_as_long_as_their_gaps() {
        let segments = Segments::at_keyframes(&[10.0, 20.0, 30.0], 35.0);
        assert_eq!(starts(&segments), [0.0, 10.0, 20.0, 30.0]);
        assert_eq!(segments.longest(), 10.0);
    }

    #[test]
    fn a_single_keyframe_gives_one_or_two_segments() {
        let alone = Segments::at_keyframes(&[0.0], 30.0);
        assert_eq!((starts(&alone), alone.end(0)), (vec![0.0], 30.0), "a keyframe at 0 starts nothing new");
        assert_eq!(starts(&Segments::at_keyframes(&[5.0], 30.0)), [0.0, 5.0]);
        assert_eq!(starts(&Segments::at_keyframes(&[], 30.0)), [0.0]);
    }

    #[test]
    fn every_frame_a_keyframe_cuts_on_the_target() {
        let keyframes: Vec<f64> = (1..240).map(|k| f64::from(k) / 24.0).collect();
        assert_eq!(starts(&Segments::at_keyframes(&keyframes, 10.0)), [0.0, 4.0, 8.0]);
    }

    #[test]
    fn keyframes_past_the_end_are_ignored() {
        let segments = Segments::at_keyframes(&[4.0, 8.0, 10.0, 12.0, 50.0], 10.0);
        assert_eq!((starts(&segments), segments.end(2)), (vec![0.0, 4.0, 8.0], 10.0));
    }

    #[test]
    fn a_keyframe_a_hair_before_its_mark_still_counts() {
        let segments = Segments::at_keyframes(&[3.9996, 8.0], 12.0);
        assert_eq!(starts(&segments), [0.0, 3.9996, 8.0]);
        assert_eq!(starts(&Segments::at_keyframes(&[3.99, 8.0], 12.0)), [0.0, 8.0], "10 ms early is too early");
    }

    #[test]
    fn a_short_last_segment_joins_the_one_before() {
        let segments = Segments::at_keyframes(&[4.0, 8.0, 12.0], 12.5);
        assert_eq!((starts(&segments), segments.end(2)), (vec![0.0, 4.0, 8.0], 12.5));
        assert_eq!(starts(&Segments::at_keyframes(&[4.0, 8.0, 12.0], 13.0)), [0.0, 4.0, 8.0, 12.0]);
    }

    #[test]
    fn an_encoded_picture_starts_a_segment_every_target() {
        let ten = Segments::every_target(10.0);
        assert_eq!((starts(&ten), ten.end(2)), (vec![0.0, 4.0, 8.0], 10.0));
        let nine = Segments::every_target(9.5);
        assert_eq!((starts(&nine), nine.end(2)), (vec![0.0, 4.0, 8.0], 9.5));
        let eight = Segments::every_target(8.5);
        assert_eq!((starts(&eight), eight.end(1), eight.longest()), (vec![0.0, 4.0], 8.5, 4.5));
        assert_eq!(starts(&Segments::every_target(f64::NAN)), [0.0], "a length that can't be read");
    }

    #[test]
    fn the_segment_holding_a_time_is_clamped_to_the_first_and_last() {
        let segments = Segments::every_target(20.0);
        let held: Vec<u32> = [-1.0, 0.0, 3.99, 4.0, 19.9, 100.0].map(|t| segments.holding(t)).to_vec();
        assert_eq!(held, [0, 0, 0, 1, 4, 4]);
        assert_eq!(segments.start(9), 20.0, "past the last segment is the end");
    }

    #[test]
    fn the_widest_gap_counts_from_zero_and_to_the_end() {
        assert_eq!(widest_gap(&[4.0, 6.0, 16.0], 20.0), 10.0);
        assert_eq!(widest_gap(&[2.0, 4.0], 30.0), 26.0);
        assert_eq!(widest_gap(&[], 7.0), 7.0);
    }

    #[test]
    fn a_media_playlist_lists_every_segment_and_where_to_begin() {
        let segments = Segments::every_target(10.0);
        let head = "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-TARGETDURATION:4\n\
                    #EXT-X-INDEPENDENT-SEGMENTS\n";
        let body = "#EXT-X-MAP:URI=\"video/init.mp4\"\n\
                    #EXTINF:4.000,\nvideo/0.m4s\n#EXTINF:4.000,\nvideo/1.m4s\n#EXTINF:2.000,\nvideo/2.m4s\n\
                    #EXT-X-ENDLIST\n";
        assert_eq!(media_playlist(&segments, "video/", None), format!("{head}{body}"));
        assert_eq!(
            media_playlist(&segments, "video/", Some(4.0)),
            format!("{head}#EXT-X-START:TIME-OFFSET=4.000,PRECISE=YES\n{body}")
        );
    }

    #[test]
    fn the_target_duration_is_the_longest_segment_rounded_up() {
        let segments = Segments::at_keyframes(&[10.4], 20.0);
        let playlist = media_playlist(&segments, "", None);
        assert!(playlist.contains("#EXT-X-TARGETDURATION:11\n"), "{playlist}");
        assert!(playlist.contains("#EXTINF:10.400,\n0.m4s\n#EXTINF:9.600,\n1.m4s\n"), "{playlist}");
    }

    fn entry(stream: u32, name: &str, language: Option<&str>, channels: u32, default: bool) -> AudioEntry {
        AudioEntry { stream, name: name.to_string(), language: language.map(str::to_string), channels, default }
    }

    #[test]
    fn a_multivariant_playlist_without_audio_names_the_picture_alone() {
        assert_eq!(
            multivariant("avc1.640028", 5_000_000, &[], 0.0),
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-START:TIME-OFFSET=0.000,PRECISE=YES\n\
             #EXT-X-STREAM-INF:BANDWIDTH=5000000,CODECS=\"avc1.640028\"\nvideo.m3u8\n"
        );
    }

    #[test]
    fn a_lone_audio_track_is_the_default() {
        assert_eq!(
            multivariant("hvc1.1.6.L120.90", 8_000_000, &[entry(1, "English", Some("en"), 2, false)], 61.5),
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-START:TIME-OFFSET=61.500,PRECISE=YES\n\
             #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=YES,AUTOSELECT=YES,\
             CHANNELS=\"2\",URI=\"audio/1.m3u8\"\n\
             #EXT-X-STREAM-INF:BANDWIDTH=8000000,CODECS=\"hvc1.1.6.L120.90,mp4a.40.2\",AUDIO=\"audio\"\nvideo.m3u8\n"
        );
    }

    #[test]
    fn audio_tracks_get_unique_names_one_default_and_no_quotes() {
        let audio = [
            entry(1, "English", Some("en"), 6, false),
            entry(2, "English", Some("en"), 2, true),
            entry(4, "Director's \"cut\"\n", None, 2, false),
        ];
        assert_eq!(
            multivariant("avc1.640028", 5_000_000, &audio, 0.0),
            "#EXTM3U\n#EXT-X-VERSION:7\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-START:TIME-OFFSET=0.000,PRECISE=YES\n\
             #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"English\",LANGUAGE=\"en\",DEFAULT=NO,AUTOSELECT=YES,\
             CHANNELS=\"6\",URI=\"audio/1.m3u8\"\n\
             #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"English (2)\",LANGUAGE=\"en\",DEFAULT=YES,\
             AUTOSELECT=YES,CHANNELS=\"2\",URI=\"audio/2.m3u8\"\n\
             #EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Director's 'cut' \",DEFAULT=NO,AUTOSELECT=YES,\
             CHANNELS=\"2\",URI=\"audio/4.m3u8\"\n\
             #EXT-X-STREAM-INF:BANDWIDTH=5000000,CODECS=\"avc1.640028,mp4a.40.2\",AUDIO=\"audio\"\nvideo.m3u8\n"
        );
    }
}
