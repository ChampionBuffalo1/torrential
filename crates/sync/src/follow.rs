use crate::{FRAME, Line, SPEEDS, Timed, steady_fit, time_drifting, time_lines};

/// A stretch of video where a line written at `t` shows at `t * speed + shift`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub from: f64,
    pub to: f64,
    pub shift: f64,
    pub speed: f64,
}

/// What one look at the sound around the viewer found.
#[derive(Clone, Default)]
pub struct Found {
    /// Stretches with a sure timing, in order.
    pub parts: Vec<Part>,
    /// Whether the subtitle belongs to the film: a line timed, or sure ahead.
    pub matches: bool,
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
/// How far behind the viewer a line may sit and still say how the lines there are timed, in seconds.
const TRAIL: f64 = 30.0;
/// Shortest part near the viewer that a first timing may rest on, in seconds. One lone line is too little.
const LONE: f64 = 10.0;
/// Shortest part that may time lines away from it, in seconds.
const STEADY: f64 = 60.0;
/// Seconds behind and ahead of the viewer a drift is followed. It can be told from a steady timing once half of what is
/// ahead was heard.
pub const DRIFT_REACH: (f64, f64) = (300.0, 600.0);
/// How far from a line its drifting shift still holds, in seconds.
const DRIFT_HOLDS: f64 = 15.0;
/// Share of the lines without a steady timing from which a drift is looked for.
const UNTIMED: f64 = 0.1;
/// Fewer lines heard than this cannot show that a timing is steady.
const ENOUGH: usize = 10;
/// A line this far from its steady timing does not fit it, in seconds.
const MISFIT: f64 = 0.5;
/// How much better a drift must explain the sound than a steady timing. 73 steady subtitles stayed below 5.
const BETTER: f64 = 5.0;
/// How well a drift must explain the sound to show that the subtitle belongs to the film. Subtitles of other films
/// reached 48.7 in 419 looks.
const BELONGS: f64 = 50.0;
/// Confidence needed to time a line of a drift.
const DRIFT_SURE: f32 = 0.5;
/// More lines than this around the viewer are no dialogue, and take too much memory to time as a drift.
const MOST: usize = 1500;
/// How far apart the shifts of one part of a drift may be, in seconds.
const STAIR: f64 = 0.2;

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

/// Builds the parts from sure lines, carrying the timing forward between lines.
fn parts_from(lines: &[Line], timed: &[Timed]) -> Vec<Part> {
    let mut current: Option<Timing> = None;
    let mut out: Vec<Part> = Vec::new();
    for (line, t) in lines.iter().zip(timed) {
        if t.sure < SURE {
            continue;
        }
        let own = timing_of(*t);
        let timing = match current {
            Some(c) if c.speed == own.speed && (c.shift - own.shift).abs() < SAME => c,
            _ => own,
        };
        current = Some(timing);
        let from = line.start * timing.speed + timing.shift;
        let to = line.end * timing.speed + timing.shift;
        let part = Part { from, to, shift: timing.shift, speed: timing.speed };
        if extends(&mut out, &part) {
            continue;
        }
        while let Some(last) = out.last_mut()
            && from < last.to
        {
            if last.from < from {
                last.to = from;
                break;
            }
            out.pop();
        }
        if !extends(&mut out, &part) {
            out.push(part);
        }
    }
    out
}

/// Times the lines near `at` video seconds from `scores`. `fits` means this subtitle was timed on this sound
/// before, so no line near the viewer has to prove first that it belongs to the film.
pub fn look(scores: &[Option<u8>], first: usize, lines: &[Line], at: f64, fits: bool) -> Found {
    let Some((heard_from, heard_to)) = heard(scores, first) else {
        return Found { parts: Vec::new(), matches: fits };
    };
    let lo = lines.partition_point(|l| l.start * SPEEDS[1] < (at - BEHIND).max(heard_from) - REACH);
    let hi = lines.partition_point(|l| l.start * SPEEDS[2] < heard_to);
    if lo >= hi {
        return Found { parts: Vec::new(), matches: fits };
    }
    let used = &lines[lo..hi];
    let mut early = None;
    if !fits {
        let first_times = time_lines(scores, first, used, FIRST_WEIGHT);
        let found = first_times.iter().enumerate().find(|&(i, t)| {
            t.sure >= SURE && {
                let start = shown_start(t, used[i].start);
                start >= at - TRAIL && start < at + REACH
            }
        });
        let Some((i, timed)) = found else {
            let matches = first_times.iter().any(|t| t.sure >= SURE);
            return Found { parts: Vec::new(), matches };
        };
        early = Some((i, *timed));
    }
    let mut timed = time_lines(scores, first, used, WEIGHT);
    if let Some((i, early)) = early
        && timed[i].sure < SURE
    {
        timed[i] = early;
    }
    let mut parts = parts_from(used, &timed);
    if !fits {
        parts.retain(|p| !(p.near(at) && p.to - p.from < LONE));
        if !parts.iter().any(|p| p.near(at)) {
            return Found { parts: Vec::new(), matches: true };
        }
    }
    Found { parts, matches: true }
}

/// The timing around `at` when the shift keeps changing, which the steady timing in `found` cannot say.
/// `None` when the steady timing explains the lines. `fits` is as for `look`.
pub fn drift(
    scores: &[Option<u8>],
    first: usize,
    lines: &[Line],
    at: f64,
    fits: bool,
    found: &Found,
) -> Option<Vec<Part>> {
    let (heard_from, heard_to) = heard(scores, first)?;
    let (from, to) = ((at - DRIFT_REACH.0).max(heard_from), (at + DRIFT_REACH.1).min(heard_to));
    let used = &lines[lines.partition_point(|l| l.start < from - REACH)..];
    let used = &used[..used.partition_point(|l| l.start < to + REACH)];
    if used.is_empty() || used.len() > MOST || found.explains(used, (from, to)) {
        return None;
    }
    let (timed, fit) = time_drifting(scores, first, used, WEIGHT);
    let better = fit - steady_fit(scores, first, used, WEIGHT);
    if better < BETTER || !(fits || found.sure_at(at) || fit >= BELONGS) {
        return None;
    }
    let sure = used.iter().zip(timed).filter(|(_, t)| t.sure >= DRIFT_SURE);
    let parts = stairs(&sure.map(|(&line, t)| (line, f64::from(t.shift))).collect::<Vec<_>>());
    (!parts.is_empty()).then_some(parts)
}

/// Whether a steady timing explains nearly all the lines around `at`, for choosing among subtitles.
pub fn steady(scores: &[Option<u8>], first: usize, lines: &[Line], at: f64) -> bool {
    let near = |l: &&Line| (at - 2.0 * DRIFT_REACH.1..at + 2.0 * DRIFT_REACH.1).contains(&l.start);
    if lines.iter().filter(near).count() > 2 * MOST {
        return false;
    }
    let found = look(scores, first, lines, at, false);
    found.sure_at(at) && heard(scores, first).is_some_and(|heard| found.explains(lines, heard))
}

/// One part for each run of lines with nearly the same shift, up to the next run when it is close.
fn stairs(sure: &[(Line, f64)]) -> Vec<Part> {
    let mut out: Vec<Part> = Vec::new();
    let mut low_high = (0.0, 0.0);
    for (line, shift) in sure {
        let (from, to) = (line.start + shift, line.end + shift);
        if let Some(last) = out.last_mut() {
            let close = from <= last.to + 2.0 * DRIFT_HOLDS;
            let wider = (f64::min(low_high.0, *shift), f64::max(low_high.1, *shift));
            if close && wider.1 - wider.0 <= STAIR {
                low_high = wider;
                last.shift = (wider.0 + wider.1) / 2.0;
                last.to = last.to.max(to);
                continue;
            }
            last.to = if close { from.max(last.from) } else { last.to + DRIFT_HOLDS };
        }
        low_high = (*shift, *shift);
        let after = out.last().map_or(f64::MIN, |last| last.to);
        out.push(Part {
            from: if from <= after { from } else { (from - DRIFT_HOLDS).max(after) },
            to,
            shift: *shift,
            speed: 1.0,
        });
    }
    if let Some(last) = out.last_mut() {
        last.to += DRIFT_HOLDS;
    }
    out
}

impl Part {
    fn near(&self, at: f64) -> bool {
        self.from <= at + REACH && self.to >= at - TRAIL
    }
}

impl Found {
    /// Whether the lines at `at` are timed: by the part there, the next one, or one that just ended.
    pub fn sure_at(&self, at: f64) -> bool {
        self.parts.iter().any(|part| part.near(at))
    }

    /// Whether the parts time nearly all the lines heard between two seconds.
    fn explains(&self, lines: &[Line], (from, to): (f64, f64)) -> bool {
        let (mut heard, mut timed) = (0usize, 0usize);
        for line in lines {
            let shown = |p: &Part| line.start * p.speed + p.shift;
            let away = |p: &Part| (p.from - shown(p)).max(shown(p) - p.to).max(0.0);
            let Some(part) = self.parts.iter().min_by(|a, b| away(a).total_cmp(&away(b))) else {
                return false;
            };
            if (from..to).contains(&shown(part)) {
                heard += 1;
                timed += usize::from(away(part) <= MISFIT);
            }
        }
        heard >= ENOUGH && timed as f64 >= heard as f64 * (1.0 - UNTIMED)
    }

    /// The steady part closest to `at`, at most `within` seconds away, stretched to reach `at`.
    pub fn closest(&self, at: f64, within: f64) -> Option<Part> {
        let mut best: Option<(f64, Part)> = None;
        for &part in &self.parts {
            if part.to - part.from < STEADY {
                continue;
            }
            let dist = if at < part.from {
                part.from - at
            } else if at > part.to {
                at - part.to
            } else {
                0.0
            };
            if dist > within {
                continue;
            }
            if best.is_none_or(|(d, _)| dist.total_cmp(&d).is_lt()) {
                best = Some((dist, part));
            }
        }
        best.map(|(_, part)| Part { from: part.from.min(at), to: part.to.max(at), ..part })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BACKGROUND: u8 = 10;
    const SPEECH: u8 = 240;
    /// Sound known on each side of the viewer, in seconds.
    const AROUND: f64 = 600.0;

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

    /// A first look at `at` with 10 minutes of sound on each side.
    fn look_at(scores: &[Option<u8>], lines: &[Line], at: f64) -> Found {
        let frame = |second: f64| ((second.max(0.0) / FRAME).round() as usize).min(scores.len());
        let (from, to) = (frame(at - AROUND), frame(at + AROUND));
        look(&scores[from..to], from, lines, at, false)
    }

    fn part_at(found: &Found, at: f64) -> Part {
        found.parts.iter().copied().find(|p| p.from <= at && at <= p.to).unwrap()
    }

    #[test]
    fn follows_a_late_subtitle() {
        let lines = lines(900.0, 1);
        let shown: Vec<_> = lines.iter().map(|l| (l.start - 5.0, l.end - 5.0)).collect();
        let found = look_at(&paint(900.0, &shown), &lines, 300.0);
        assert!(found.matches && found.sure_at(300.0));
        let p = part_at(&found, 300.0);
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
        let found = look(&scores, first, &lines, 3000.0, false);
        let p = part_at(&found, 3000.0);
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
        for at in (0..900).step_by(60) {
            let found = look_at(&scores, &sub, f64::from(at));
            assert!(found.parts.is_empty() && !found.matches, "at {at}");
        }
    }

    #[test]
    fn knows_a_late_subtitle_is_sure_ahead() {
        let lines: Vec<_> = lines(900.0, 9).into_iter().filter(|l| l.start >= 230.0).collect();
        let shown: Vec<_> = lines.iter().map(|l| (l.start, l.end)).collect();
        let scores = paint(900.0, &shown);
        let early = look_at(&scores, &lines, 60.0);
        assert!(early.parts.is_empty() && early.matches);
        assert!(look_at(&scores, &lines, 200.0).sure_at(200.0));
    }

    #[test]
    fn sees_a_jump_before_the_viewer_gets_there() {
        for (by, seed) in [(8.0, 5), (1.0, 6)] {
            let lines = lines(1200.0, seed);
            let moved = |l: &Line| if l.start < 600.0 { 0.0 } else { by };
            let shown: Vec<_> = lines.iter().map(|l| (l.start + moved(l), l.end + moved(l))).collect();
            let found = look_at(&paint(1200.0, &shown), &lines, 400.0);
            let (here, ahead) = (part_at(&found, 400.0), part_at(&found, 800.0));
            assert!(here.shift.abs() < SAME, "shift {}", here.shift);
            assert!((ahead.shift - by).abs() < SAME, "shift {}", ahead.shift);
            for pair in found.parts.windows(2) {
                assert!(pair[0].to <= pair[1].from, "{:?} overlaps {:?}", pair[0], pair[1]);
            }
        }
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
        let found = look_at(&scores, &lines, 300.0);
        for at in [300.0, 600.0] {
            let p = part_at(&found, at);
            assert!((p.shift - 2.0).abs() < SAME, "shift {} at {at}", p.shift);
        }
    }

    #[test]
    fn one_lone_line_is_no_first_timing() {
        let mut lines: Vec<_> = lines(900.0, 11).into_iter().filter(|l| l.start >= 300.0 && l.start < 410.0).collect();
        lines.push(Line { start: 700.0, end: 702.0 });
        let shown: Vec<_> = lines.iter().map(|l| (l.start, l.end)).collect();
        let scores = paint(900.0, &shown);
        let found = look(&scores, 0, &lines, 700.0, false);
        assert!(!found.sure_at(700.0));
        assert!(look(&scores, 0, &lines, 350.0, false).sure_at(350.0));
        assert!(look(&scores, 0, &lines, 700.0, true).sure_at(700.0));
    }

    #[test]
    fn the_closest_steady_part_reaches_the_viewer() {
        let p = |from, to| Part { from, to, shift: 2.0, speed: 1.0 };
        let found = |parts: Vec<Part>| Found { parts, matches: true };
        let same = |got: Option<Part>, from: f64, to: f64| {
            let got = got.unwrap();
            assert_eq!((got.from, got.to, got.shift, got.speed), (from, to, 2.0, 1.0));
        };
        let mut found_one = found(vec![p(100.0, 200.0)]);
        same(found_one.closest(50.0, 60.0), 50.0, 200.0);
        same(found_one.closest(250.0, 60.0), 100.0, 250.0);
        found_one.parts = vec![p(100.0, 200.0), p(300.0, 400.0)];
        same(found_one.closest(260.0, 60.0), 260.0, 400.0);
        same(found_one.closest(250.0, 60.0), 100.0, 250.0);
        found_one.parts = vec![p(100.0, 159.0), p(170.0, 300.0)];
        same(found_one.closest(120.0, 100.0), 120.0, 300.0);
        found_one.parts = vec![p(100.0, 200.0)];
        assert!(found_one.closest(261.0, 60.0).is_none());
    }

    #[test]
    fn a_part_counts_only_near_the_viewer() {
        let found = Found { parts: vec![Part { from: 100.0, to: 200.0, shift: 1.0, speed: 1.0 }], matches: true };
        assert!(!found.sure_at(39.9));
        assert!(found.sure_at(40.0));
        assert!(found.sure_at(230.0));
        assert!(!found.sure_at(230.1));
    }

    #[test]
    fn follows_a_shift_that_keeps_drifting() {
        let lines = lines(900.0, 12);
        // 2 s a minute, far too fast for a steady timing.
        let shift = |l: &Line| -2.0 - l.start * 0.033;
        let shown: Vec<_> = lines.iter().map(|l| (l.start + shift(l), l.end + shift(l))).collect();
        let scores = paint(900.0, &shown);
        for fits in [true, false] {
            let found = look(&scores, 0, &lines, 300.0, fits);
            let parts = drift(&scores, 0, &lines, 300.0, fits, &found).unwrap();
            for (line, &(at, _)) in lines.iter().zip(&shown).filter(|(_, (at, _))| (200.0..600.0).contains(at)) {
                let part = parts.iter().find(|p| p.from <= at && at <= p.to).unwrap();
                assert!((line.start + part.shift - at).abs() <= 0.5, "line at {at} moved by {}", part.shift);
            }
        }
    }

    #[test]
    fn only_a_subtitle_that_fits_throughout_is_steady() {
        let own = lines(900.0, 15);
        let moved = |by: fn(&Line) -> f64| -> Vec<(f64, f64)> {
            own.iter().map(|l| (l.start + by(l), l.end + by(l))).collect()
        };
        assert!(steady(&paint(900.0, &moved(|_| -5.0)), 0, &own, 300.0));
        assert!(!steady(&paint(900.0, &moved(|l| -2.0 - l.start * 0.033)), 0, &own, 300.0));
        assert!(!steady(&paint(900.0, &moved(|_| 0.0)), 0, &lines(900.0, 16), 300.0));
    }

    #[test]
    fn a_steady_subtitle_or_another_film_has_no_drift() {
        let own = lines(900.0, 13);
        let shown: Vec<_> = own.iter().map(|l| (l.start - 5.0, l.end - 5.0)).collect();
        let jumped: Vec<_> = own.iter().map(|l| if l.start < 400.0 { l.start } else { l.start + 8.0 }).collect();
        let jumped: Vec<_> = own.iter().zip(jumped).map(|(l, at)| (at, at + l.end - l.start)).collect();
        for (scores, sub) in
            [(paint(900.0, &shown), &own), (paint(900.0, &jumped), &own), (paint(900.0, &shown), &lines(900.0, 14))]
        {
            let found = look(&scores, 0, sub, 300.0, false);
            assert!(drift(&scores, 0, sub, 300.0, false, &found).is_none());
        }
    }
}
