//! Builds the commands that turn a download into what a browser plays.

use std::path::Path;

use torrential_core::filetype::{FileType, Kind};

use super::tracks::{Audio, Video};

/// Seconds between keyframes when the engine encodes the video, which is how far a seek can miss by.
const KEYFRAME_EVERY: f64 = 2.0;
/// How much faster than it plays ffmpeg reads a file it converts, once past the burst. A browser
/// that never pushes back on a stream, as Safari does not, would otherwise make ffmpeg convert the
/// whole film as fast as it can.
const READ_RATE: &str = "1.5";
/// Seconds of the file ffmpeg reads at full speed first: as much as the web player keeps ahead.
const READ_BURST: &str = "60";
/// How fast ffmpeg reads after the player held the stream back, until it is back on its pace. ffmpeg
/// 8 otherwise resumes at about `READ_RATE`, and a fragment runs from one keyframe to the next, so
/// the next one arrives seconds later and a player holding a few seconds runs dry.
const CATCH_UP: &str = "100";
const HIGHEST: (u32, u32) = (1920, 1080);

/// How an ffmpeg can pace its reading.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pacing {
    Unpaced,
    Paced,
    /// Paced, and reads at `CATCH_UP` after it was held back.
    CatchesUp,
}

/// The video the stream carries.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Picture {
    /// The file's own, untouched.
    Copy,
    /// Encoded again as H.264, for a codec the browser cannot decode.
    H264,
}

/// The encoder to use for `Picture::H264`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Encoder {
    /// Apple's hardware encoder.
    VideoToolbox,
    X264,
}

impl Encoder {
    pub const fn of_host() -> Encoder {
        if cfg!(target_os = "macos") { Encoder::VideoToolbox } else { Encoder::X264 }
    }
}

/// `probe` that never leaves the front of the file. ffprobe otherwise goes to a Matroska file's end
/// for its Tags, which may be the last piece to arrive.
pub fn probe_front(url: &str) -> Vec<String> {
    [strings(&["-seekable", "0"]), probe(url)].concat()
}

pub fn probe(url: &str) -> Vec<String> {
    strings(&["-v", "error", "-print_format", "json", "-show_format", "-show_streams", "-show_chapters", url])
}

/// A JPEG of the frame at `t` seconds, 240 pixels wide, written to stdout. ffmpeg reads the file on
/// disk and not through the engine, so it cannot make the engine fetch a piece.
pub fn thumbnail(path: &Path, t: f64) -> Vec<String> {
    let input = format!("file:{}", path.display());
    let mut args = strings(&["-v", "error", "-nostdin", "-ss", &seconds(t), "-i", &input]);
    args.extend(strings(&["-frames:v", "1", "-an", "-sn", "-dn", "-vf", "scale=240:-2", "-q:v", "5"]));
    args.extend(strings(&["-f", "mjpeg", "pipe:1"]));
    args
}

/// The audio track `stream` of the file on disk as 16 kHz mono samples, for `length` seconds from
/// `t`. Gaps become silence, so every sample keeps its time.
pub fn speech(path: &Path, stream: u32, t: f64, length: f64) -> Vec<String> {
    let input = format!("file:{}", path.display());
    let mut args = strings(&[
        "-v",
        "error",
        "-nostdin",
        "-threads",
        "1",
        "-ss",
        &seconds(t),
        "-t",
        &seconds(length),
        "-i",
        &input,
    ]);
    args.extend(strings(&[
        "-map",
        &format!("0:{stream}"),
        "-vn",
        "-sn",
        "-dn",
        "-af",
        "aresample=async=1:first_pts=0",
    ]));
    args.extend(strings(&["-ac", "1", "-ar", "16000", "-f", "s16le", "pipe:1"]));
    args
}

/// WebVTT of the subtitle track `stream` of a file on disk, of the part that `part` on stdin names.
/// Its times count from the second the part begins at, whatever keyframe ffmpeg started from.
/// `sound` is an audio track of the file.
pub fn written(stream: u32, sound: u32) -> Vec<String> {
    let mut args = strings(&["-v", "error", "-threads", "1", "-copyts", "-f", "concat", "-safe", "0"]);
    args.extend(strings(&["-protocol_whitelist", "file,pipe", "-i", "pipe:0"]));
    args.extend(strings(&["-map", &format!("0:{stream}"), "-c:s", "webvtt"]));
    args.extend(strings(&["-avoid_negative_ts", "disabled", "-f", "webvtt", "pipe:1"]));
    // Sound has a packet right after the part. Lines alone would be read up to the next one, however
    // far that is, and past what is on disk.
    args.extend(strings(&["-map", &format!("0:{sound}"), "-c", "copy", "-f", "null", "-"]));
    args
}

/// The list for ffmpeg's `concat` that names `path` from second `from` to `to` of its own clock.
pub fn part(path: &Path, from: f64, to: f64) -> String {
    let path = path.display().to_string().replace('\'', "'\\''");
    format!("ffconcat version 1.0\nfile 'file:{path}'\ninpoint {from:.3}\noutpoint {to:.3}\n")
}

pub fn packets(path: &Path, stream: u32) -> Vec<String> {
    let input = format!("file:{}", path.display());
    let mut args = strings(&["-v", "error", "-select_streams", &stream.to_string()]);
    args.extend(strings(&["-show_entries", "packet=pts_time,flags", "-of", "csv=p=0", &input]));
    args
}

/// Whether the ffmpeg that printed `version` for `-version` can pace its reading with a burst,
/// which ffmpeg 6.1 and later can. A build from ffmpeg's main branch names no release, and is newer.
pub fn paces(version: &str) -> bool {
    let Some(named) = version.lines().next().and_then(|line| line.strip_prefix("ffmpeg version ")) else {
        return false;
    };
    if named.starts_with("N-") {
        return true;
    }
    let numbers: Vec<u32> =
        named.trim_start_matches('n').split(['.', '-', ' ']).map_while(|part| part.parse().ok()).take(2).collect();
    match numbers[..] {
        [major, minor] => (major, minor) >= (6, 1),
        [major] => major > 6,
        _ => false,
    }
}

/// The picture of the file at `url` as fragmented MP4 on stdout, for an HLS run that starts at
/// `from` seconds, no seek at 0. `cuts` are the starts of the run's segments on: ffmpeg lands a
/// little before the first, and what comes before is dropped.
///
/// `-copyts` with `-avoid_negative_ts disabled` keeps the file's own timestamps, so runs that
/// began at different points give the same segments. A copied picture is fragmented at each
/// keyframe, which are the only places it can be cut. An encoded one gets a keyframe at each of
/// `cuts`, the first `MOST_CUTS` of them. They are a list and not an expression because ffmpeg
/// times an expression from the run's first frame, and a list on the file's own clock. Only an
/// encoded picture is paced: copying is disk work, and the engine stops reading the pipe once it
/// holds enough ahead of the player.
pub fn hls_video(
    url: &str,
    video: &Video,
    from: f64,
    cuts: &[f64],
    picture: Picture,
    encoder: Encoder,
    pacing: Pacing,
) -> Vec<String> {
    let mut args = strings(&["-v", "error", "-nostdin"]);
    args.extend(seek(from));
    if picture == Picture::H264 {
        args.extend(pace(pacing));
    }
    args.extend(strings(&["-copyts", "-i", url, "-map", &format!("0:{}", video.stream), "-an", "-sn", "-dn"]));
    let mut add = |more: &[&str]| args.extend(strings(more));
    match picture {
        Picture::Copy if video.codec == "hevc" => add(&["-c:v", "copy", "-tag:v", "hvc1"]),
        Picture::Copy => add(&["-c:v", "copy"]),
        Picture::H264 => {
            let (width, height) = HIGHEST;
            let fit = format!(
                "scale=w='min({width},iw)':h='min({height},ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,format=yuv420p"
            );
            let between = (video.fps.unwrap_or(24.0) * KEYFRAME_EVERY).round().max(1.0);
            let cuts: Vec<String> = cuts.iter().take(MOST_CUTS).map(|t| seconds(*t)).collect();
            let cuts = cuts.join(",");
            add(&["-vf", &fit, "-g", &format!("{between}"), "-force_key_frames", &cuts]);
            match encoder {
                Encoder::VideoToolbox => {
                    add(&["-c:v", "h264_videotoolbox", "-profile:v", "high", "-b:v", bitrate(video.height)])
                }
                Encoder::X264 => add(&["-c:v", "libx264", "-preset", "veryfast", "-crf", "21", "-profile:v", "high"]),
            }
        }
    }
    // `negative_cts_offsets` keeps a B-frame picture's times as they are, rather than shifting it
    // later against the sound.
    args.extend(fragmented("+frag_keyframe+negative_cts_offsets"));
    args
}

/// Keyframes forced in one run of an encoded picture: 4000 segments, over four hours. Their list is
/// one argument, which Linux caps at 128 KiB. A run that outlasts them makes a segment without a
/// keyframe at its start, which the engine refuses, and a run started there takes over.
const MOST_CUTS: usize = 4000;

/// Audio track `track` of the file at `url` as fragmented MP4 on stdout, from `from` seconds, no
/// seek at 0: as it is when it is AAC an MP4 can carry, else as stereo AAC. Each AAC frame is a
/// fragment of its own, so where a segment starts never depends on where the run began.
pub fn hls_audio(url: &str, track: &Audio, from: f64) -> Vec<String> {
    let mut args = strings(&["-v", "error", "-nostdin"]);
    // To the microsecond: an AAC frame is 21.333… ms at 48 kHz, and a start rounded to the
    // millisecond moves every frame of the run up to 16 samples off the frame grid.
    if from.is_finite() && from > 0.0 {
        args.extend(strings(&["-ss", &format!("{from:.6}")]));
    }
    args.extend(strings(&["-copyts", "-i", url, "-map", &format!("0:{}", track.stream), "-vn", "-sn", "-dn"]));
    let mut add = |more: &[&str]| args.extend(strings(more));
    if copies_audio(track) {
        add(&["-c:a", "copy"]);
    } else {
        add(&["-c:a", "aac", "-ac", "2", "-b:a", "192k"]);
    }
    // AAC priming puts the first audio of a run from zero before zero, and hls.js reads a
    // negative fragment time as invalid, so it never buffers that segment.
    add(&["-bsf:a", "noise=drop=lt(pts\\,0)"]);
    args.extend(fragmented("+frag_every_frame"));
    args
}

/// Whether an HLS run carries audio track `track` as it is: AAC whose settings are in the file's
/// header, which an MP4's init must hold.
pub fn copies_audio(track: &Audio) -> bool {
    track.codec == "aac" && track.described
}

/// The end of an HLS run's command: one track, no chapters (a chapter list would become a track
/// a Media Source buffer refuses), timestamps kept, fragmented MP4 on stdout with `fragments`.
/// Without `frag_discont` every run's fragments would count from zero, whatever `-copyts` says.
fn fragmented(fragments: &str) -> Vec<String> {
    let flags = format!("{fragments}+empty_moov+default_base_moof+frag_discont");
    strings(&["-map_chapters", "-1", "-map_metadata", "-1", "-avoid_negative_ts", "disabled"])
        .into_iter()
        .chain(strings(&["-f", "mp4", "-movflags", &flags, "pipe:1"]))
        .collect()
}

/// WebVTT of the subtitle track `stream` of the file at `url` from `t` seconds on, on the file's
/// own timeline. With `pacing`, ffmpeg reads no faster than the video plays, past a burst.
pub fn embedded_subtitles(url: &str, stream: u32, t: f64, pacing: Pacing) -> Vec<String> {
    let mut args = strings(&["-v", "error", "-nostdin"]);
    args.extend(seek(t));
    args.extend(pace(pacing));
    args.extend(strings(&["-copyts", "-i", url]));
    args.extend(strings(&["-map", &format!("0:{stream}"), "-c:s", "webvtt", "-avoid_negative_ts", "disabled"]));
    args.extend(strings(&["-flush_packets", "1", "-f", "webvtt", "pipe:1"]));
    args
}

/// WebVTT of a subtitle file read from stdin. `format` is ffmpeg's name for what the file is, when
/// its name says.
pub fn subtitle_file(format: Option<&str>) -> Vec<String> {
    let mut args = strings(&["-v", "error"]);
    if let Some(format) = format {
        args.extend(strings(&["-f", format]));
    }
    args.extend(strings(&["-i", "pipe:0", "-c:s", "webvtt", "-f", "webvtt", "pipe:1"]));
    args
}

/// ffmpeg's name for the format of a subtitle file, by its extension.
pub fn subtitle_format(name: &str) -> Option<&'static str> {
    FileType::of(name).filter(|t| t.kind == Some(Kind::Subtitle))?.ffmpeg
}

fn pace(pacing: Pacing) -> Vec<String> {
    let mut args = Vec::new();
    if pacing != Pacing::Unpaced {
        args.extend(strings(&["-readrate", READ_RATE, "-readrate_initial_burst", READ_BURST]));
    }
    if pacing == Pacing::CatchesUp {
        args.extend(strings(&["-readrate_catchup", CATCH_UP]));
    }
    args
}

/// Whether the ffmpeg whose `-h long` printed `help` can catch up after it was held back.
pub fn catches_up(help: &str) -> bool {
    help.lines().any(|line| line.starts_with("-readrate_catchup "))
}

fn bitrate(height: u32) -> &'static str {
    match height {
        0..=480 => "2M",
        481..=720 => "4M",
        _ => "8M",
    }
}

/// The seek that starts a conversion `t` seconds in. A conversion from the start has none: a seek
/// reads the file's index, which a Matroska file keeps at its end, and playing from the beginning
/// would wait for the last piece of the download.
fn seek(t: f64) -> Vec<String> {
    if t.is_finite() && t > 0.0 { strings(&["-ss", &seconds(t)]) } else { Vec::new() }
}

fn seconds(t: f64) -> String {
    format!("{:.3}", if t.is_finite() { t.max(0.0) } else { 0.0 })
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| arg.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "http://127.0.0.1:47919/ab/0/film.mkv";

    fn video(codec: &str) -> Video {
        Video {
            stream: 0,
            codec: codec.into(),
            mime: None,
            width: 3840,
            height: 2160,
            bit_depth: 10,
            hdr: false,
            fps: Some(23.976),
        }
    }

    fn audio(stream: u32, codec: &str, described: bool) -> Audio {
        Audio {
            stream,
            codec: codec.into(),
            channels: 6,
            language: None,
            title: None,
            default: false,
            described,
            start: 0,
            sample_rate: 48_000,
        }
    }

    /// Drops audio that would start before zero.
    const DROP: &str = "-bsf:a noise=drop=lt(pts\\,0)";
    const TAIL: &str = "-map_chapters -1 -map_metadata -1 -avoid_negative_ts disabled -f mp4 -movflags";

    #[test]
    fn a_copied_picture_is_cut_at_its_keyframes_and_never_paced() {
        let line = hls_video(URL, &video("hevc"), 2999.5, &[3000.0], Picture::Copy, Encoder::X264, Pacing::CatchesUp);
        assert_eq!(
            line.join(" "),
            format!(
                "-v error -nostdin -ss 2999.500 -copyts -i {URL} -map 0:0 -an -sn -dn -c:v copy -tag:v hvc1 {TAIL} \
                 +frag_keyframe+negative_cts_offsets+empty_moov+default_base_moof+frag_discont pipe:1"
            )
        );
        let from_zero = hls_video(URL, &video("h264"), 0.0, &[0.0], Picture::Copy, Encoder::X264, Pacing::Unpaced);
        assert!(from_zero.join(" ").starts_with(&format!("-v error -nostdin -copyts -i {URL} -map 0:0 -an")));
    }

    #[test]
    fn an_encoded_picture_gets_a_keyframe_at_every_segment_start_and_is_paced() {
        let fit = "-vf scale=w='min(1920,iw)':h='min(1080,ih)':force_original_aspect_ratio=decrease:\
                   force_divisible_by=2,format=yuv420p -g 48";
        let line = hls_video(
            URL,
            &video("mpeg4"),
            0.0,
            &[0.0, 4.0, 8.0],
            Picture::H264,
            Encoder::VideoToolbox,
            Pacing::Unpaced,
        );
        assert_eq!(
            line.join(" "),
            format!(
                "-v error -nostdin -copyts -i {URL} -map 0:0 -an -sn -dn {fit} \
                 -force_key_frames 0.000,4.000,8.000 -c:v h264_videotoolbox -profile:v high -b:v 8M \
                 {TAIL} +frag_keyframe+negative_cts_offsets+empty_moov+default_base_moof+frag_discont pipe:1"
            )
        );
        let cuts: Vec<f64> = (15..5000).map(|n| f64::from(n) * 4.0).collect();
        let paced = hls_video(URL, &video("vc1"), 59.5, &cuts, Picture::H264, Encoder::X264, Pacing::CatchesUp);
        let paced = paced.join(" ");
        assert!(
            paced.starts_with(&format!(
                "-v error -nostdin -ss 59.500 -readrate 1.5 -readrate_initial_burst 60 -readrate_catchup 100 \
                 -copyts -i {URL}"
            )),
            "{paced}"
        );
        assert!(paced.contains(&format!("{fit} -force_key_frames 60.000,64.000,68.000,")), "{paced}");
        assert!(paced.contains(" -c:v libx264 -preset veryfast -crf 21 -profile:v high "), "{paced}");
        let forced = paced.split(" -force_key_frames ").nth(1).unwrap().split(' ').next().unwrap();
        assert_eq!(forced.split(',').count(), MOST_CUTS);
        assert!(forced.ends_with(",16056.000"), "the first 4000 from 60 s");
        assert!(forced.len() < 64 * 1024, "one argument well under Linux's 128 KiB");
    }

    #[test]
    fn an_audio_track_is_copied_when_it_is_aac_an_mp4_can_carry_and_encoded_otherwise() {
        let tail = format!("{DROP} {TAIL} +frag_every_frame+empty_moov+default_base_moof+frag_discont pipe:1");
        assert_eq!(
            hls_audio(URL, &audio(2, "aac", true), 0.0).join(" "),
            format!("-v error -nostdin -copyts -i {URL} -map 0:2 -vn -sn -dn -c:a copy {tail}")
        );
        assert_eq!(
            hls_audio(URL, &audio(1, "ac3", true), 803.968).join(" "),
            format!(
                "-v error -nostdin -ss 803.968000 -copyts -i {URL} -map 0:1 -vn -sn -dn -c:a aac -ac 2 -b:a 192k {tail}"
            )
        );
        assert!(
            hls_audio(URL, &audio(1, "aac", false), 0.0).join(" ").contains(" -c:a aac -ac 2 -b:a 192k "),
            "AAC without its settings in the header cannot start an MP4"
        );
    }

    #[test]
    fn a_subtitle_track_is_read_at_one_and_a_half_times_its_speed_after_a_minute() {
        assert_eq!(
            embedded_subtitles(URL, 3, 0.0, Pacing::Paced).join(" "),
            format!(
                "-v error -nostdin -readrate 1.5 -readrate_initial_burst 60 -copyts -i {URL} -map 0:3 -c:s webvtt \
                 -avoid_negative_ts disabled -flush_packets 1 -f webvtt pipe:1"
            )
        );
        let help = "-readrate <speed>   read input at specified rate\n\
                    -readrate_catchup <speed>  Temporary readrate used to catch up if an input lags behind\n";
        assert!(catches_up(help));
        assert!(!catches_up("-readrate <speed>   read input at specified rate\n"));
    }

    #[test]
    fn only_ffmpeg_6_1_and_later_pace_their_reading() {
        let versions = [
            "ffmpeg version 6.1.1-3ubuntu5 Copyright (c) 2000-2023 the FFmpeg developers",
            "ffmpeg version n8.1.3-27-g8dca1586f4 Copyright (c) 2000-2026 the FFmpeg developers",
            "ffmpeg version 7.0 Copyright (c) 2000-2024 the FFmpeg developers",
            "ffmpeg version N-118185-g1e2bd3f44c-20250102 Copyright (c) 2000-2025 the FFmpeg developers",
            "ffmpeg version 6.0 Copyright (c) 2000-2023 the FFmpeg developers",
            "ffmpeg version 4.4.2-0ubuntu0.22.04.1 Copyright (c) 2000-2021 the FFmpeg developers",
            "ffmpeg version git-2024-01-02 Copyright",
            "",
        ];
        assert_eq!(versions.map(paces), [true, true, true, true, false, false, false, false]);
    }

    #[test]
    fn a_thumbnail_is_read_from_the_file_on_disk() {
        let args = thumbnail(Path::new("/downloads/Film (2024)/film.mkv"), 1230.0).join(" ");
        assert_eq!(
            args,
            "-v error -nostdin -ss 1230.000 -i file:/downloads/Film (2024)/film.mkv -frames:v 1 -an -sn -dn \
             -vf scale=240:-2 -q:v 5 -f mjpeg pipe:1"
        );
    }

    #[test]
    fn lines_inside_a_video_are_read_from_a_part_of_the_file_on_disk() {
        assert_eq!(
            written(3, 1).join(" "),
            "-v error -threads 1 -copyts -f concat -safe 0 -protocol_whitelist file,pipe -i pipe:0 -map 0:3 \
             -c:s webvtt -avoid_negative_ts disabled -f webvtt pipe:1 -map 0:1 -c copy -f null -"
        );
        assert_eq!(
            part(Path::new("/downloads/It's (2024)/film.mkv"), 130.0, 160.5),
            "ffconcat version 1.0\nfile 'file:/downloads/It'\\''s (2024)/film.mkv'\ninpoint 130.000\noutpoint 160.500\n"
        );
    }

    #[test]
    fn a_subtitle_files_name_says_its_format() {
        let formats = ["a.srt", "a.SSA", "a.en.vtt", "a.sub", "a"].map(subtitle_format);
        assert_eq!(formats, [Some("srt"), Some("ass"), Some("webvtt"), None, None]);
    }
}
