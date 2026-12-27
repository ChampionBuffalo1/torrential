use crate::{FRAME, Line, SPEEDS, Timed, time_lines};

/// A stretch of the video, in video seconds, where a line written at `t` shows at `t * speed + shift`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub from: f64,
    pub to: f64,
    pub shift: f64,
    pub speed: f64,
}

/// What is known so far about one subtitle on one sound track.
#[derive(Default)]
pub struct Follower {
    parts: Vec<Part>,
    fits: bool,
    sure_ahead: bool,
}

/// Confidence needed to place a line in a part.
const SURE: f32 = 0.9;
/// Weight of the first pass that decides whether the subtitle belongs to the film.
const FIRST_WEIGHT: f64 = 1.0;
/// Weight of the pass that times the lines once the subtitle fits.
const WEIGHT: f64 = 1.8;
/// Largest shift difference that still counts as the same timing.
const SAME: f64 = 0.15;
/// Longest gap between lines of one part, in seconds.
const APART: f64 = 60.0;
/// How far behind the viewer old lines are ignored, in seconds.
const BEHIND: f64 = 600.0;
/// How far around the viewer lines are still considered, in seconds.
const REACH: f64 = 60.0;
/// How far behind the viewer the first fitting line may sit, in seconds.
const TRAIL: f64 = 30.0;

#[derive(Clone, Copy, PartialEq)]
struct Timing {
    speed: f64,
    shift: f64,
}

fn heard(scores: &[Option<u8>], first: usize) -> Option<(f64, f64)> {
    let i = scores.iter().position(|s| s.is_some())?;
    let j = scores.iter().rposition(|s| s.is_some())?;
    Some((((first + i) as f64) * FRAME, ((first + j + 1) as f64) * FRAME))
}

fn timing_of(t: Timed) -> Timing {
    Timing { speed: SPEEDS[t.speed], shift: t.shift as f64 }
}

fn shown_start(t: &Timed, written: f64) -> f64 {
    written * SPEEDS[t.speed] + t.shift as f64
}

/// Extends the last part when the new one has the same timing and sits close enough.
fn extends(out: &mut [Part], part: &Part) -> bool {
    let Some(last) = out.last_mut() else {
        return false;
    };
    if last.speed != part.speed || last.shift != part.shift || part.from > last.to + APART {
        return false;
    }
    if part.to > last.to {
        last.to = part.to;
    }
    true
}

/// Builds the new parts from sure lines, carrying the timing forward between lines and from old parts.
fn parts_from(lines: &[Line], timed: &[Timed], old: &[Part]) -> Vec<Part> {
    let mut current = None;
    if let Some((line, t)) = lines.iter().zip(timed).find(|(_, t)| t.sure >= SURE) {
        let shown = shown_start(t, line.start);
        if let Some(part) = old.iter().rev().find(|p| p.from <= shown + SAME) {
            current = Some(Timing { speed: part.speed, shift: part.shift });
        }
    }
    let mut out: Vec<Part> = Vec::new();
    for (line, t) in lines.iter().zip(timed) {
        if t.sure < SURE {
            continue;
        }
        let own = timing_of(*t);
        let timing = match current {
            Some(c) if c.speed == own.speed && (c.shift - own.shift).abs() < SAME => c,
            _ => {
                current = Some(own);
                own
            }
        };
        let from = line.start * timing.speed + timing.shift;
        let to = line.end * timing.speed + timing.shift;
        let part = Part { from, to, shift: timing.shift, speed: timing.speed };
        if extends(&mut out, &part) {
            continue;
        }
        while let Some(last) = out.last_mut() {
            if from < last.to {
                if last.from >= from {
                    out.pop();
                } else {
                    last.to = from;
                    break;
                }
            } else {
                break;
            }
        }
        out.push(part);
    }
    out
}

/// Puts the new parts over the old ones, cutting old parts at the edges of the new stretch.
fn merge(old: &[Part], new: Vec<Part>) -> Vec<Part> {
    let mut all = Vec::new();
    if new.is_empty() {
        all.extend_from_slice(old);
    } else {
        let lo = new[0].from;
        let hi = new[new.len() - 1].to;
        for &part in old {
            if part.to <= lo || part.from >= hi {
                all.push(part);
            } else {
                if part.from < lo {
                    all.push(Part { to: lo, ..part });
                }
                if part.to > hi {
                    all.push(Part { from: hi, ..part });
                }
            }
        }
        all.extend(new);
    }
    all.sort_by(|a, b| a.from.partial_cmp(&b.from).unwrap_or(std::cmp::Ordering::Equal));
    let mut out: Vec<Part> = Vec::with_capacity(all.len());
    for part in all {
        if extends(&mut out, &part) {
            continue;
        }
        out.push(part);
    }
    out
}

impl Follower {
    /// Goes on from parts found earlier, as after a restart.
    pub fn from_parts(parts: Vec<Part>) -> Self {
        let fits = !parts.is_empty();
        Self { parts, fits, sure_ahead: false }
    }

    /// Updates the known parts from one look at `at` video seconds, using the sound heard in `scores`.
    /// The first sure line in view decides once whether the subtitle belongs to the film.
    pub fn look(&mut self, scores: &[Option<u8>], first: usize, lines: &[Line], at: f64) {
        let Some((heard_from, heard_to)) = heard(scores, first) else {
            return;
        };
        let lo = lines.partition_point(|l| l.start * SPEEDS[1] < (at - BEHIND).max(heard_from) - REACH);
        let hi = lines.partition_point(|l| l.start * SPEEDS[2] < heard_to);
        if lo >= hi {
            return;
        }
        let used = &lines[lo..hi];
        let mut fresh = None;
        if !self.fits {
            let first_times = time_lines(scores, first, used, FIRST_WEIGHT);
            self.sure_ahead = first_times.iter().any(|t| t.sure >= SURE);
            let found = first_times.iter().enumerate().find(|&(i, t)| {
                t.sure >= SURE && {
                    let start = shown_start(t, used[i].start);
                    start >= at - TRAIL && start < at + REACH
                }
            });
            let Some((i, timed)) = found else {
                return;
            };
            self.fits = true;
            fresh = Some((i, *timed));
        }
        let mut timed = time_lines(scores, first, used, WEIGHT);
        if let Some((i, early)) = fresh
            && timed[i].sure < SURE
        {
            timed[i] = early;
        }
        let new_parts = parts_from(used, &timed, &self.parts);
        self.parts = merge(&self.parts, new_parts);
    }

    pub fn parts(&self) -> &[Part] {
        &self.parts
    }

    /// Whether a line was ever timed, or is sure further on, where the viewer has not come yet.
    pub fn matches(&self) -> bool {
        self.fits || self.sure_ahead
    }

    /// Whether `at` is inside a confirmed part.
    pub fn confirmed(&self, at: f64) -> bool {
        self.parts.iter().any(|part| part.from <= at && at <= part.to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BACKGROUND: u8 = 10;
    const SPEECH: u8 = 240;
    /// Sound known ahead of the viewer when following, in seconds.
    const AHEAD: f64 = 600.0;

    fn rand(state: &mut u64) -> f64 {
        *state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((*state >> 33) as f64) / ((1u64 << 31) as f64)
    }

    fn lines(seconds: f64, seed: u64) -> Vec<Line> {
        let mut state = seed;
        let mut out = Vec::new();
        let mut t = 2.0;
        while t < seconds {
            let len = 1.0 + rand(&mut state) * 3.0;
            if t + len > seconds {
                break;
            }
            out.push(Line { start: t, end: t + len });
            let gap = 1.5 + rand(&mut state) * 5.5;
            t += len + gap;
        }
        out
    }

    fn paint_range(start_sec: f64, end_sec: f64, shown: &[(f64, f64)]) -> Vec<Option<u8>> {
        let frames = ((end_sec - start_sec) / FRAME).round() as usize;
        let mut scores = vec![Some(BACKGROUND); frames];
        for &(start, end) in shown {
            let lo = (((start - start_sec) / FRAME).round() as i64).clamp(0, frames as i64) as usize;
            let hi = (((end - start_sec) / FRAME).round() as i64).clamp(0, frames as i64) as usize;
            for v in &mut scores[lo..hi] {
                *v = Some(SPEECH);
            }
        }
        scores
    }

    fn paint(seconds: f64, shown: &[(f64, f64)]) -> Vec<Option<u8>> {
        paint_range(0.0, seconds, shown)
    }

    fn follow_all(scores: &[Option<u8>], first: usize, lines: &[Line], until: f64) -> Follower {
        let mut f = Follower::default();
        let mut at = 0.0;
        while at <= until {
            let end_frame = (((at + AHEAD) / FRAME).round() as usize).saturating_sub(first).min(scores.len());
            f.look(&scores[..end_frame], first, lines, at);
            at += 60.0;
        }
        f
    }

    fn part_at(f: &Follower, at: f64) -> Option<Part> {
        f.parts().iter().copied().find(|p| p.from <= at && at <= p.to)
    }

    #[test]
    fn follows_a_late_subtitle() {
        let lines = lines(900.0, 1);
        let shown: Vec<_> = lines.iter().map(|l| (l.start - 5.0, l.end - 5.0)).collect();
        let scores = paint(900.0, &shown);
        let f = follow_all(&scores, 0, &lines, 900.0);
        assert!(f.fits);
        assert!(f.confirmed(300.0));
        let p = part_at(&f, 300.0).unwrap();
        assert!((p.shift + 5.0).abs() < SAME, "shift {}", p.shift);
        assert!((p.speed - 1.0).abs() < 1e-9);
    }

    #[test]
    fn follows_a_fast_subtitle() {
        let lines = lines(3600.0, 2);
        let shown: Vec<_> = lines.iter().map(|l| (l.start * SPEEDS[1], l.end * SPEEDS[1])).collect();
        let first_sec = 2880.0;
        let first = (first_sec / FRAME).round() as usize;
        let scores = paint_range(first_sec, 3600.0, &shown);
        let mut f = Follower::default();
        f.look(&scores, first, &lines, 3000.0);
        assert!(f.fits);
        let p = part_at(&f, 3000.0).unwrap();
        assert!((p.speed - SPEEDS[1]).abs() < 1e-9, "speed {}", p.speed);
        for l in &lines {
            let speech = l.start * SPEEDS[1];
            if speech >= p.from && speech <= p.to {
                let shown = l.start * p.speed + p.shift;
                assert!((shown - speech).abs() < 0.3, "line at {} shown at {}", l.start, shown);
            }
        }
    }

    #[test]
    fn rejects_another_film() {
        let sub = lines(900.0, 3);
        let film = lines(900.0, 4);
        let shown: Vec<_> = film.iter().map(|l| (l.start, l.end)).collect();
        let scores = paint(900.0, &shown);
        let f = follow_all(&scores, 0, &sub, 900.0);
        assert!(f.parts().is_empty());
        assert!(!f.fits);
        assert!(!f.matches());
    }

    #[test]
    fn knows_a_late_subtitle_is_sure_ahead() {
        let lines: Vec<_> = lines(900.0, 9).into_iter().filter(|l| l.start >= 230.0).collect();
        let shown: Vec<_> = lines.iter().map(|l| (l.start, l.end)).collect();
        let scores = paint(660.0, &shown);
        let mut f = Follower::default();
        f.look(&scores, 0, &lines, 60.0);
        assert!(f.parts().is_empty());
        assert!(!f.fits);
        assert!(f.matches());
        let at = 200.0;
        let end_frame = (((at + AHEAD) / FRAME).round() as usize).min(scores.len());
        f.look(&scores[..end_frame], 0, &lines, at);
        assert!(!f.parts().is_empty());
    }

    #[test]
    fn follows_a_jump() {
        let lines = lines(900.0, 5);
        let shown: Vec<_> = lines
            .iter()
            .map(|l| if l.start < 400.0 { (l.start, l.end) } else { (l.start + 8.0, l.end + 8.0) })
            .collect();
        let scores = paint(900.0, &shown);
        let f = follow_all(&scores, 0, &lines, 900.0);
        let p300 = part_at(&f, 300.0).unwrap();
        let p600 = part_at(&f, 600.0).unwrap();
        assert!(p300.shift.abs() < SAME, "shift {}", p300.shift);
        assert!((p600.shift - 8.0).abs() < SAME, "shift {}", p600.shift);
        for pair in f.parts().windows(2) {
            assert!(pair[0].to <= pair[1].from, "{:?} overlaps {:?}", pair[0], pair[1]);
        }
    }

    #[test]
    fn follows_a_small_jump() {
        let lines = lines(1200.0, 6);
        let shown: Vec<_> = lines
            .iter()
            .map(|l| if l.start < 600.0 { (l.start, l.end) } else { (l.start + 1.0, l.end + 1.0) })
            .collect();
        let scores = paint(1200.0, &shown);
        let f = follow_all(&scores, 0, &lines, 1200.0);
        let last = lines.last().unwrap();
        let p = part_at(&f, last.start + 1.0).unwrap();
        assert!((p.shift - 1.0).abs() < SAME, "shift {}", p.shift);
    }

    #[test]
    fn follows_across_unheard_sound() {
        let lines = lines(900.0, 7);
        let shown: Vec<_> = lines.iter().map(|l| (l.start + 2.0, l.end + 2.0)).collect();
        let mut scores = paint(900.0, &shown);
        let lo = (390.0 / FRAME).round() as usize;
        let hi = (510.0 / FRAME).round() as usize;
        for v in &mut scores[lo..hi] {
            *v = None;
        }
        let f = follow_all(&scores, 0, &lines, 900.0);
        let before = part_at(&f, 300.0).unwrap();
        let after = part_at(&f, 600.0).unwrap();
        assert!((before.shift - 2.0).abs() < SAME, "shift {}", before.shift);
        assert!((after.shift - 2.0).abs() < SAME, "shift {}", after.shift);
    }

    #[test]
    fn goes_on_from_parts_found_earlier() {
        let lines = lines(900.0, 8);
        let shown: Vec<_> = lines.iter().map(|l| (l.start - 5.0, l.end - 5.0)).collect();
        let scores = paint(900.0, &shown);
        let original = follow_all(&scores, 0, &lines, 900.0);
        let early = part_at(&original, 100.0).unwrap();
        let mut restarted = Follower::from_parts(original.parts().to_vec());
        assert!(restarted.fits);
        let first_sec = 300.0;
        let first = (first_sec / FRAME).round() as usize;
        let late_scores = paint_range(first_sec, 900.0, &shown);
        let at = 600.0;
        let end_frame = (((at + AHEAD) / FRAME).round() as usize).saturating_sub(first).min(late_scores.len());
        restarted.look(&late_scores[..end_frame], first, &lines, at);
        assert_eq!(part_at(&restarted, 100.0), Some(early));
        assert!(restarted.confirmed(600.0));
        let late = part_at(&restarted, 600.0).unwrap();
        assert!((late.shift + 5.0).abs() < SAME, "shift {}", late.shift);
    }

    #[test]
    fn carries_on_from_the_old_part_in_video_time() {
        let lines = [Line { start: 970.0, end: 972.0 }, Line { start: 980.0, end: 982.0 }];
        let timed = [
            Timed { sure: 1.0, speed: 1, shift: 1.05 },
            Timed { sure: 1.0, speed: 1, shift: 1.05 },
        ];
        let old = [
            Part { from: 900.0, to: 960.0, shift: 1.0, speed: SPEEDS[1] },
            Part { from: 1000.0, to: 1012.0, shift: 1.1, speed: SPEEDS[1] },
        ];
        let got = parts_from(&lines, &timed, &old);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].shift, 1.1);
    }
}
