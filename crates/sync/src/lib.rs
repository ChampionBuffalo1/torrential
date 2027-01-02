//! Moves subtitle lines onto the speech in a video.

mod follow;
mod hear;
mod timing;

pub use follow::{DRIFT_REACH, Found, Part, drift, look, steady};
pub use hear::hear;
use timing::{Timed, steady_fit, time_drifting, time_lines};

/// Seconds of sound behind one speech score.
pub const FRAME: f64 = 0.016;
/// Seconds of sound heard at a time, on a grid from the start of the film.
pub const PIECE: f64 = 30.0;
pub const FRAMES_PER_PIECE: usize = 1875;
/// How fast a subtitle may run against the video.
pub(crate) const SPEEDS: [f64; 3] = [1.0, 25.0 / 23.976, 23.976 / 25.0];

/// When a subtitle line is spoken, in seconds as written in the subtitle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub start: f64,
    pub end: f64,
}
