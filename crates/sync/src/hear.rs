/// Scores how much each 16 ms of 16 kHz mono sound resembles speech, from 0 to 255.
/// A last frame shorter than 16 ms is dropped.
pub fn hear(samples: &[i16]) -> Vec<u8> {
    let mut detector = earshot::Detector::default_boxed();
    samples
        .as_chunks::<256>()
        .0
        .iter()
        .map(|frame| {
            let score = detector.predict_i16(frame);
            (score * 255.0).round().clamp(0.0, 255.0) as u8
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::hear;
    use crate::FRAMES_PER_PIECE;

    #[test]
    fn hear_scores_every_full_frame_and_drops_the_remainder() {
        let noise: Vec<i16> = {
            let mut state = 0x1234_5678u32;
            (0..480_000)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 17;
                    state ^= state << 5;
                    (state >> 16) as i16
                })
                .collect()
        };
        let alternating: Vec<i16> = (0..480_000).map(|i| if i % 2 == 0 { i16::MAX } else { i16::MIN }).collect();
        let inputs: [Vec<i16>; 4] = [vec![0; 480_000], noise, alternating, vec![i16::MIN; 480_000]];
        for samples in &inputs {
            assert_eq!(hear(samples).len(), FRAMES_PER_PIECE);
        }

        let long: Vec<i16> = (0..480_000 + 255).map(|_| 0).collect();
        assert_eq!(hear(&long).len(), FRAMES_PER_PIECE);
        assert!(hear(&[]).is_empty());
        assert_eq!(hear(&inputs[1]), hear(&inputs[1]));
    }
}
