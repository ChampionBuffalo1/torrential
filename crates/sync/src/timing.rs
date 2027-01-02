//! Times all subtitle lines together with the forward-backward method (Rabiner 1989,
//! "A Tutorial on Hidden Markov Models").
//! A state is a playback speed and a shift, or "lost" (the line is not in this film).
//! The numbers were chosen on old public-domain films.
//!
//! `scores` is one speech score per frame from film frame `first`, with `None` for sound not heard yet.

use crate::{FRAME, Line, SPEEDS};

/// How one line is timed. A line written at `t` belongs at `t * SPEEDS[speed] + shift`.
#[derive(Clone, Copy, Debug)]
pub struct Timed {
    /// From 0 to 1.
    pub sure: f32,
    pub speed: usize,
    pub shift: f32,
}

const SHIFTS: usize = 1201;
/// Shift index of zero shift, half of `SHIFTS`.
const SHIFT_CENTER: usize = SHIFTS / 2;
/// Seconds between neighbouring shifts.
const SHIFT_STEP: f64 = 0.1;
const STATES: usize = SPEEDS.len() * SHIFTS;
/// Probability of each speed before seeing any sound.
const PRIOR: [f64; SPEEDS.len()] = [0.8, 0.1, 0.1];
const BLOCK: usize = 9375;
const MARGIN: usize = 4687;

/// Probability of staying at the same shift from one line to the next.
const STAY: f64 = 1.0 - 2.0 * SLIDE;
/// Probability of sliding to a neighbouring shift.
const SLIDE: f64 = 0.01;
/// Probability of jumping to a random speed and shift.
const JUMP: f64 = 0.001;
/// Probability of a line being lost after being found.
const LOSE: f64 = 0.002;
/// Probability of finding a lost line at a speed.
const FIND: f64 = 0.02;
/// Probability that the first line is lost.
const HALF_LOST: f64 = 0.5;
/// Seconds of quiet sound looked at before a line.
const QUIET_SPAN: f64 = 4.0;
/// Shortest line, in seconds.
const MIN_LEN: f64 = 0.3;
/// Longest line, in seconds.
const MAX_LEN: f64 = 8.0;
/// Limit on the evidence for one line, in either direction.
const EVIDENCE_CAP: f64 = 30.0;
/// Shift neighbours on each side summed into `sure` and `shift`.
const NEIGHBOURS: usize = 3;

/// How fast a shift may drift, in seconds per second. The first does not drift.
const DRIFTS: [f64; 9] = [0.0, -0.14, -0.09, -0.05, -0.02, 0.02, 0.05, 0.09, 0.14];
const DRIFT_STATES: usize = DRIFTS.len() * SHIFTS;
/// Probability that a steady shift starts to drift at a line.
const START: f64 = 0.1;
/// Probability that a drift stops at a line.
const STOP: f64 = 0.02;
/// Probability that a drift changes to each neighbouring pace at a line.
const TURN: f64 = 0.1;
/// Probability of sliding to a neighbouring shift while drifting.
const DRIFT_SLIDE: f64 = 0.05;
/// Shift neighbours on each side summed for a line that may drift.
const DRIFT_NEIGHBOURS: usize = 6;
/// A shift drifts for at most this long between two lines, in seconds.
const DRIFT_FOR: f64 = 15.0;

const SPEECH: [f32; 20] = [
    -0.643708, -0.357030, -0.251228, -0.211171, -0.151710, -0.132641, -0.110712, -0.098026, -0.074671, -0.052480,
    -0.006558, 0.034809, 0.068629, 0.114080, 0.139939, 0.188127, 0.210404, 0.251278, 0.273229, 0.309677,
];
const QUIET: [f32; 20] = [
    0.622825, 0.436089, 0.339658, 0.297572, 0.228155, 0.203888, 0.174634, 0.157006, 0.123100, 0.089003, 0.011831,
    -0.066665, -0.138500, -0.248476, -0.319473, -0.472969, -0.555740, -0.734178, -0.848748, -1.081361,
];

/// Ranks frames within each 150 s block against the surrounding frames and turns
/// the scores into speech and quiet values. Unheard frames stay at zero.
fn blocked_scores(scores: &[Option<u8>], first: usize) -> (Vec<f32>, Vec<f32>) {
    let mut speech = vec![0.0; scores.len()];
    let mut quiet = vec![0.0; scores.len()];
    if scores.is_empty() {
        return (speech, quiet);
    }
    let end = first + scores.len();
    for block in first / BLOCK..=(end - 1) / BLOCK {
        let b_start = block * BLOCK;
        let b_end = b_start + BLOCK;
        let r_start = b_start.saturating_sub(MARGIN).max(first);
        let r_end = (b_end + MARGIN).min(end);
        let mut window: Vec<u8> = scores[r_start - first..r_end - first].iter().filter_map(|&v| v).collect();
        if window.is_empty() {
            continue;
        }
        window.sort_unstable();
        let n = window.len() as f64;
        for frame in b_start.max(first)..b_end.min(end) {
            let Some(v) = scores[frame - first] else {
                continue;
            };
            let below = window.partition_point(|&x| x < v);
            let eq = window.partition_point(|&x| x <= v) - below;
            let rank = (below as f64 + 0.5 * eq as f64) / n;
            let bin = ((rank * 20.0).floor() as usize).min(19);
            speech[frame - first] = SPEECH[bin];
            quiet[frame - first] = QUIET[bin];
        }
    }
    (speech, quiet)
}

fn prefix(values: &[f32]) -> Vec<f64> {
    let mut out = Vec::with_capacity(values.len() + 1);
    let mut sum = 0.0;
    out.push(sum);
    for &v in values {
        sum += v as f64;
        out.push(sum);
    }
    out
}

fn range_sum(pref: &[f64], first: usize, x: i64, y: i64) -> f64 {
    let last = pref.len() as i64 - 1;
    let lo = (x - first as i64).clamp(0, last) as usize;
    let hi = (y - first as i64).clamp(0, last) as usize;
    if hi <= lo { 0.0 } else { pref[hi] - pref[lo] }
}

fn frame(t: f64) -> i64 {
    (t / FRAME).round() as i64
}

/// Evidence for placing line `i` at speed `q` and `shift` (in frames), from the
/// speech during the line and the quiet just before it.
fn evidence(
    prefixes: (&[f64], &[f64]),
    first: usize,
    lines: &[Line],
    weight: f64,
    i: usize,
    q: f64,
    shift: i64,
) -> f64 {
    let (sp, qu) = prefixes;
    let line = lines[i];
    let x = line.start * q;
    let y = (line.end * q).clamp(x + MIN_LEN, x + MAX_LEN);
    let g = if i == 0 {
        x - QUIET_SPAN
    } else {
        let prev = lines[i - 1];
        (prev.end.clamp(prev.start + MIN_LEN, prev.start + MAX_LEN) * q).clamp(x - QUIET_SPAN, x)
    };
    let (fx, fy, fg) = (frame(x) + shift, frame(y) + shift, frame(g) + shift);
    let e = (range_sum(sp, first, fx, fy) + range_sum(qu, first, fg, fx)) * FRAME * weight;
    e.clamp(-EVIDENCE_CAP, EVIDENCE_CAP)
}

fn likelihoods(scores: &[Option<u8>], first: usize, lines: &[Line], weight: f64, speeds: &[f64]) -> Vec<f32> {
    let states = speeds.len() * SHIFTS;
    let (speech, quiet) = blocked_scores(scores, first);
    let (sp, qu) = (prefix(&speech), prefix(&quiet));
    let shift_frames: Vec<i64> = (0..SHIFTS).map(|s| frame((s as f64 - SHIFT_CENTER as f64) * SHIFT_STEP)).collect();
    let mut likes = vec![0.0f32; lines.len() * states];
    for i in 0..lines.len() {
        for (k, &q) in speeds.iter().enumerate() {
            for s in 0..SHIFTS {
                let e = evidence((&sp, &qu), first, lines, weight, i, q, shift_frames[s]);
                likes[i * states + k * SHIFTS + s] = e.exp() as f32;
            }
        }
    }
    likes
}

fn scale_by_row(row: &mut [f32], extra: f64) -> f64 {
    let sum: f64 = row.iter().map(|&v| v as f64).sum::<f64>() + extra;
    if sum > 0.0 {
        for v in row {
            *v = (*v as f64 / sum) as f32;
        }
    }
    sum
}

/// Spreads probability to the same and neighbouring shifts of one speed.
fn slide(row: &[f32], base: usize, s: usize) -> f64 {
    STAY * row[base + s] as f64
        + SLIDE * if s > 0 { row[base + s - 1] as f64 } else { 0.0 }
        + SLIDE * if s + 1 < SHIFTS { row[base + s + 1] as f64 } else { 0.0 }
}

fn forward(likes: &[f32], n: usize) -> (Vec<f32>, Vec<f32>, f64) {
    let mut fit = 0.0;
    let mut fwd = vec![0.0f32; n * STATES];
    let mut fwd_lost = vec![0.0f32; n];
    for (k, &prior) in PRIOR.iter().enumerate() {
        for s in 0..SHIFTS {
            let j = k * SHIFTS + s;
            fwd[j] = (HALF_LOST * prior / SHIFTS as f64 * likes[j] as f64) as f32;
        }
    }
    let sum = scale_by_row(&mut fwd[..STATES], HALF_LOST);
    fwd_lost[0] = (HALF_LOST / sum) as f32;
    fit += sum.ln();

    for i in 1..n {
        let prev = &fwd[(i - 1) * STATES..i * STATES];
        let prev_lost = fwd_lost[i - 1] as f64;
        let mut next = vec![0.0f32; STATES];
        let mut all_sum = 0.0f64;
        for (k, &prior) in PRIOR.iter().enumerate() {
            let base = k * SHIFTS;
            let sum_v: f64 = prev[base..base + SHIFTS].iter().map(|&v| v as f64).sum();
            all_sum += sum_v;
            for s in 0..SHIFTS {
                let m = slide(prev, base, s);
                let p =
                    m * (1.0 - JUMP - LOSE) + sum_v * JUMP / SHIFTS as f64 + prev_lost * FIND * prior / SHIFTS as f64;
                next[base + s] = (p * likes[i * STATES + base + s] as f64) as f32;
            }
        }
        let next_lost = prev_lost * (1.0 - FIND) + all_sum * LOSE;
        let sum = scale_by_row(&mut next, next_lost);
        fwd[i * STATES..(i + 1) * STATES].copy_from_slice(&next);
        fwd_lost[i] = (next_lost / sum) as f32;
        fit += sum.ln();
    }
    (fwd, fwd_lost, fit)
}

fn backward_step(x: &[f32], x_lost: f64, out: &mut [f32]) -> f64 {
    let mut sum_all = 0.0;
    for (k, &prior) in PRIOR.iter().enumerate() {
        let base = k * SHIFTS;
        let sum_x: f64 = x[base..base + SHIFTS].iter().map(|&v| v as f64).sum();
        let mean = sum_x / SHIFTS as f64;
        for s in 0..SHIFTS {
            let m = slide(x, base, s);
            out[base + s] = (m * (1.0 - JUMP - LOSE) + mean * JUMP + x_lost * LOSE) as f32;
        }
        sum_all += mean * prior * FIND;
    }
    x_lost * (1.0 - FIND) + sum_all
}

fn result_at(fw: &[f32], fw_lost: f32, bw: &[f32], bw_lost: f32) -> Timed {
    let mut denom = fw_lost as f64 * bw_lost as f64;
    let mut best = 0usize;
    let mut best_p = -1.0f64;
    for j in 0..STATES {
        let p = fw[j] as f64 * bw[j] as f64;
        denom += p;
        if p > best_p {
            best_p = p;
            best = j;
        }
    }
    let (k, s) = (best / SHIFTS, best % SHIFTS);
    let (lo, hi) = (s.saturating_sub(NEIGHBOURS), (s + NEIGHBOURS).min(SHIFTS - 1));
    let (mut mass, mut weighted) = (0.0, 0.0);
    for j in lo..=hi {
        let p = fw[k * SHIFTS + j] as f64 * bw[k * SHIFTS + j] as f64;
        mass += p;
        weighted += p * (j as f64 - SHIFT_CENTER as f64) * SHIFT_STEP;
    }
    Timed {
        sure: if denom > 0.0 { (mass / denom) as f32 } else { 0.0 },
        speed: k,
        shift: if mass > 0.0 { (weighted / mass) as f32 } else { 0.0 },
    }
}

pub fn time_lines(scores: &[Option<u8>], first: usize, lines: &[Line], weight: f64) -> Vec<Timed> {
    let n = lines.len();
    if n == 0 {
        return Vec::new();
    }
    let likes = likelihoods(scores, first, lines, weight, &SPEEDS);
    let (fwd, fwd_lost, _) = forward(&likes, n);
    let mut results = vec![Timed { sure: 0.0, speed: 0, shift: 0.0 }; n];
    let mut beta = vec![1.0f32; STATES];
    let mut beta_lost = 1.0f64;
    for i in (0..n).rev() {
        results[i] = result_at(&fwd[i * STATES..(i + 1) * STATES], fwd_lost[i], &beta, beta_lost as f32);
        if i > 0 {
            let mut x = vec![0.0f32; STATES];
            for j in 0..STATES {
                x[j] = (beta[j] as f64 * likes[i * STATES + j] as f64) as f32;
            }
            let mut next_beta = vec![0.0f32; STATES];
            let next_lost = backward_step(&x, beta_lost, &mut next_beta);
            let sum = scale_by_row(&mut next_beta, next_lost);
            beta_lost = if sum > 0.0 { next_lost / sum } else { 0.0 };
            beta = next_beta;
        }
    }
    results
}

fn drift_prior(k: usize) -> f64 {
    if k == 0 { PRIOR[0] } else { (1.0 - PRIOR[0]) / (DRIFTS.len() - 1) as f64 }
}

/// Probability of going from one pace to another between two lines.
fn turn(from: usize, to: usize) -> f64 {
    let moving = DRIFTS.len() - 1;
    let sides = |k: usize| usize::from(k > 1) + usize::from(k < moving);
    match (from, to) {
        (0, 0) => 1.0 - START,
        (0, _) => START / moving as f64,
        (_, 0) => STOP,
        _ if from == to => 1.0 - STOP - TURN * sides(from) as f64,
        _ if from.abs_diff(to) == 1 => TURN,
        _ => 0.0,
    }
}

/// Lets each pace turn into the others, or the reverse when `back`.
fn turn_all(from: &[f32], back: bool) -> Vec<f32> {
    let mut out = vec![0.0f32; DRIFT_STATES];
    for (to, out) in out.chunks_exact_mut(SHIFTS).enumerate() {
        for (k, from) in from.chunks_exact(SHIFTS).enumerate() {
            let p = if back { turn(to, k) } else { turn(k, to) } as f32;
            if p > 0.0 {
                out.iter_mut().zip(from).for_each(|(out, &v)| *out += p * v);
            }
        }
    }
    out
}

/// Moves one pace's probabilities by `steps` shifts, which need not be whole, and slides them.
fn drifted(row: &[f32], steps: f64, slide: f64, out: &mut [f32]) {
    let whole = steps.floor();
    let part = (steps - whole) as f32;
    let whole = whole as i64;
    let at = |s: i64| usize::try_from(s).ok().and_then(|s| row.get(s)).copied().unwrap_or(0.0);
    let moved = |s: i64| (1.0 - part) * at(s - whole) + part * at(s - whole - 1);
    let (stay, slide) = ((1.0 - 2.0 * slide) as f32, slide as f32);
    let (mut before, mut here) = (moved(-1), moved(0));
    for (s, out) in out.iter_mut().enumerate() {
        let after = moved(s as i64 + 1);
        *out = stay * here + slide * (before + after);
        (before, here) = (here, after);
    }
}

fn drift_all(rows: &[f32], seconds: f64) -> Vec<f32> {
    let mut out = vec![0.0f32; DRIFT_STATES];
    for (k, out) in out.chunks_exact_mut(SHIFTS).enumerate() {
        let slide = if k == 0 { SLIDE } else { DRIFT_SLIDE };
        drifted(&rows[k * SHIFTS..][..SHIFTS], DRIFTS[k] * seconds / SHIFT_STEP, slide, out);
    }
    out
}

/// How well a timing explains the sound, as the log of how much likelier it makes it than lines of another film.
/// For `time_lines`, whose shifts are steady.
pub fn steady_fit(scores: &[Option<u8>], first: usize, lines: &[Line], weight: f64) -> f64 {
    let states = likelihoods(scores, first, lines, weight, &SPEEDS);
    if lines.is_empty() { 0.0 } else { forward(&states, lines.len()).2 }
}

/// Like `time_lines`, for lines whose shift may drift between them, and its fit. Only at the written speed.
pub fn time_drifting(scores: &[Option<u8>], first: usize, lines: &[Line], weight: f64) -> (Vec<Timed>, f64) {
    let n = lines.len();
    if n == 0 {
        return (Vec::new(), 0.0);
    }
    let mut fit = 0.0;
    let likes = likelihoods(scores, first, lines, weight, &SPEEDS[..1]);
    let gap = |i: usize| (lines[i].start - lines[i - 1].start).clamp(0.0, DRIFT_FOR);
    let keep = 1.0 - JUMP - LOSE;
    let mut fwd = vec![0.0f32; n * DRIFT_STATES];
    let mut fwd_lost = vec![0.0f64; n];
    for (j, v) in fwd[..DRIFT_STATES].iter_mut().enumerate() {
        *v = ((1.0 - HALF_LOST) * drift_prior(j / SHIFTS) / SHIFTS as f64 * likes[j % SHIFTS] as f64) as f32;
    }
    let sum = scale_by_row(&mut fwd[..DRIFT_STATES], HALF_LOST);
    fwd_lost[0] = HALF_LOST / sum;
    fit += sum.ln();
    for i in 1..n {
        let (past, rest) = fwd.split_at_mut(i * DRIFT_STATES);
        let prev = &past[(i - 1) * DRIFT_STATES..];
        let all: f64 = prev.iter().map(|&v| v as f64).sum();
        let moved = drift_all(&turn_all(prev, false), gap(i));
        let next = &mut rest[..DRIFT_STATES];
        for (j, v) in next.iter_mut().enumerate() {
            let jumped = (all * JUMP + fwd_lost[i - 1] * FIND) * drift_prior(j / SHIFTS) / SHIFTS as f64;
            *v = ((moved[j] as f64 * keep + jumped) * likes[i * SHIFTS + j % SHIFTS] as f64) as f32;
        }
        let lost = fwd_lost[i - 1] * (1.0 - FIND) + all * LOSE;
        let sum = scale_by_row(next, lost);
        fwd_lost[i] = lost / sum;
        fit += sum.ln();
    }
    let mut results = vec![Timed { sure: 0.0, speed: 0, shift: 0.0 }; n];
    let mut beta = vec![1.0f32; DRIFT_STATES];
    let mut beta_lost = 1.0f64;
    for i in (0..n).rev() {
        let mut shifts = vec![0.0f64; SHIFTS];
        for (j, (&f, &b)) in fwd[i * DRIFT_STATES..][..DRIFT_STATES].iter().zip(&beta).enumerate() {
            shifts[j % SHIFTS] += f as f64 * b as f64;
        }
        results[i] = likeliest(&shifts, fwd_lost[i] * beta_lost);
        if i == 0 {
            break;
        }
        let x: Vec<f32> = beta.iter().enumerate().map(|(j, &b)| b * likes[i * SHIFTS + j % SHIFTS]).collect();
        let anywhere: f64 =
            x.iter().enumerate().map(|(j, &v)| v as f64 * drift_prior(j / SHIFTS)).sum::<f64>() / SHIFTS as f64;
        // The reverse of a move is the move back.
        let mut next = turn_all(&drift_all(&x, -gap(i)), true);
        for v in &mut next {
            *v = (*v as f64 * keep + anywhere * JUMP + beta_lost * LOSE) as f32;
        }
        let lost = beta_lost * (1.0 - FIND) + anywhere * FIND;
        beta_lost = lost / scale_by_row(&mut next, lost);
        beta = next;
    }
    (results, fit)
}

/// The likeliest shift of a line, with the shifts next to it.
fn likeliest(shifts: &[f64], lost: f64) -> Timed {
    let best = (0..SHIFTS).max_by(|&a, &b| shifts[a].total_cmp(&shifts[b])).unwrap_or(SHIFT_CENTER);
    let (lo, hi) = (best.saturating_sub(DRIFT_NEIGHBOURS), (best + DRIFT_NEIGHBOURS).min(SHIFTS - 1));
    let mass: f64 = shifts[lo..=hi].iter().sum();
    let weighted: f64 = (lo..=hi).map(|s| shifts[s] * (s as f64 - SHIFT_CENTER as f64) * SHIFT_STEP).sum();
    let all = shifts.iter().sum::<f64>() + lost;
    Timed {
        sure: if all > 0.0 { (mass / all) as f32 } else { 0.0 },
        speed: 0,
        shift: if mass > 0.0 { (weighted / mass) as f32 } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn film(seconds: f64, speech: &[(f64, f64)]) -> Vec<Option<u8>> {
        let frames = (seconds / FRAME).round() as usize;
        let mut scores = vec![Some(10u8); frames];
        for &(start, end) in speech {
            let lo = ((start / FRAME).round() as usize).min(frames);
            let hi = ((end / FRAME).round() as usize).min(frames);
            for v in &mut scores[lo..hi] {
                *v = Some(240);
            }
        }
        scores
    }

    fn sample_lines() -> Vec<Line> {
        let starts =
            [12.0, 19.5, 24.0, 33.0, 41.5, 47.0, 58.0, 66.5, 71.0, 83.0, 90.5, 97.0, 110.0, 120.5, 132.0, 145.0, 157.0];
        let lens = [2.5, 2.8, 2.2, 3.0, 2.4, 2.6, 2.9, 2.3, 2.7, 2.5, 2.8, 2.2, 1.2, 2.0, 1.5, 2.2, 2.0];
        starts.iter().zip(lens).map(|(&start, end)| Line { start, end: start + end }).collect()
    }

    fn shifted_speech(lines: &[Line]) -> Vec<(f64, f64)> {
        lines.iter().map(|l| (l.start + 5.0, l.end + 5.0)).collect()
    }

    #[test]
    fn finds_lines_written_five_seconds_early() {
        let lines = sample_lines();
        let scores = film(220.0, &shifted_speech(&lines));
        let got = time_lines(&scores, 0, &lines, 1.0);
        assert_eq!(got.len(), lines.len());
        for t in got {
            assert!(t.sure >= 0.9, "sure {}", t.sure);
            assert_eq!(t.speed, 0);
            assert!((t.shift - 5.0).abs() < 0.15, "shift {}", t.shift);
        }
    }

    #[test]
    fn handles_unheard_frames() {
        let lines = sample_lines();
        let mut scores = film(220.0, &shifted_speech(&lines));
        let lo = (45.0 / FRAME).round() as usize;
        let hi = (60.0 / FRAME).round() as usize;
        for v in &mut scores[lo..hi] {
            *v = None;
        }
        let got = time_lines(&scores, 0, &lines, 1.0);
        for &i in &[0, 1, 2, 3, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16] {
            assert!(got[i].sure >= 0.9, "line {i} sure {}", got[i].sure);
            assert!((got[i].shift - 5.0).abs() < 0.15, "line {i} shift {}", got[i].shift);
        }
        let all_none = vec![None; scores.len()];
        let lost = time_lines(&all_none, 0, &lines, 1.0);
        assert!(lost.iter().all(|t| t.sure < 0.9));
    }

    #[test]
    fn counts_evidence_per_second_not_per_frame() {
        let line = Line { start: 10.0, end: 12.0 };
        let scores = film(30.0, &[(10.0, 12.0)]);
        let low = time_lines(&scores, 0, &[line], 1.0);
        let high = time_lines(&scores, 0, &[line], 1.8);
        let tiny = time_lines(&scores, 0, &[line], 0.01);
        assert!(low[0].sure < high[0].sure);
        assert!(tiny[0].sure < 0.1);
    }
}
