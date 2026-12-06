// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Fa-zh's two output tensors, read into character times.
//!
//! The graph stops at the CIF peaks on purpose (`models/export-fa-zh-onnx.py`
//! says why): `us_alphas` is the weight each upsampled frame carries and
//! `us_peaks` is where the integration reached its threshold, and FunASR turns
//! those into times in Python, not in the graph:
//!
//! ```text
//! funasr/utils/timestamp_tools.py  ts_prediction_lfr6_standard
//! ```
//!
//! This module is that function, ported. It is not a convenience wrapper; every
//! constant in it is a constant there:
//!
//! - **One upsampled frame is 20 ms.** `TIME_RATE = 10.0 * 6 / 1000 / 3`: the
//!   front end's 10 ms shift, the splice's 6 (a 60 ms encoder frame), and the
//!   CIF's 3-times upsampling, so `2.0 / 100`.
//! - **A fire is shifted back 1.5 frames** (`force_time_shift = -1.5`), which
//!   is 30 ms early, because the peak a CIF fires marks the middle of the
//!   character and not its front.
//! - **A token may not be longer than 12 upsampled frames** (240 ms,
//!   `MAX_TOKEN_DURATION`). A longer gap is cut in two with a silence between
//!   the halves, and the silence is dropped from the answer, so the token's
//!   time stops early.
//! - **A leading silence is emitted when the first fire is past frame 5**, and
//!   a trailing one when more than 5 frames are left after the last fire; the
//!   trailing one also shortens the last token to the midpoint of the gap.
//!
//! The answer is one time per token, silences dropped - so a caller that gave
//! `ts_prediction_lfr6_standard` one token per character gets one time per
//! character, and a caller that gave it words gets one time per word. The count
//! is checked, not assumed: a mismatch is [`Fail::Fired`].

use crate::Fail;
use crate::transcript::Aligned;

/// Seconds per upsampled frame: 20 ms.
const TIME_RATE: f64 = 10.0 * 6.0 / 1000.0 / 3.0;

/// How far a fire is moved back, in upsampled frames.
const FORCE_TIME_SHIFT: f64 = -1.5;

/// The longest a token may last, in upsampled frames: 240 ms.
const MAX_TOKEN_DURATION: f64 = 12.0;

/// How many frames of silence at either end are worth their own entry.
const START_END_THRESHOLD: f64 = 5.0;

/// The threshold a CIF peak crosses, `1.0 - 1e-4`.
const THRESHOLD: f32 = 1.0 - 1e-4;

/// The characters' times from the aligner's two tensors.
///
/// `alphas` and `peaks` are the graph's `[1, 3T]` outputs for the one clip;
/// `chars` are the characters it was given, in order, and `tokens` is what its
/// tokenizer made of them. The answer is one [`Aligned`] per character, in
/// milliseconds.
pub fn timestamps(
    alphas: &[f32],
    peaks: &[f32],
    chars: &[char],
    tokens: &[String],
) -> Result<Vec<Aligned>, Fail> {
    if chars.is_empty() {
        return Ok(Vec::new());
    }
    if tokens.len() != chars.len() {
        return Err(Fail::Segmented {
            chars: chars.len(),
            tokens: tokens.len(),
        });
    }
    let expected = chars.len() + 1;
    let mut fire = fires(peaks);
    let mut alphas = alphas.to_vec();
    let mut peaks = peaks.to_vec();
    if fire.len() != expected {
        // The reference's repair: rescale the weights so the whole clip
        // integrates to one per character, and read the peaks off the
        // re-integrated weights instead.
        let sum: f32 = alphas.iter().sum();
        if sum != 0.0 {
            let scale = sum / expected as f32;
            alphas.iter_mut().for_each(|value| *value /= scale);
        }
        peaks = cif_without_hidden(&alphas, THRESHOLD);
        fire = fires(&peaks);
    }
    if fire.len() != expected {
        return Err(Fail::Fired {
            chars: chars.len(),
            peaks: fire.len(),
        });
    }

    let frames = peaks.len();
    let mut times: Vec<(String, [f64; 2])> = Vec::with_capacity(chars.len() + 2);
    if fire[0] > START_END_THRESHOLD {
        times.push(("<sil>".to_owned(), [0.0, fire[0] * TIME_RATE]));
    }
    for index in 0..fire.len() - 1 {
        let start = fire[index];
        let end = fire[index + 1];
        let token = tokens[index].clone();
        if end - start <= MAX_TOKEN_DURATION {
            times.push((token, [start * TIME_RATE, end * TIME_RATE]));
        } else {
            let split = start + MAX_TOKEN_DURATION;
            times.push((token, [start * TIME_RATE, split * TIME_RATE]));
            times.push(("<sil>".to_owned(), [split * TIME_RATE, end * TIME_RATE]));
        }
    }
    let tail = frames as f64 - fire[fire.len() - 1];
    if tail > START_END_THRESHOLD {
        let edge = (frames as f64 + fire[fire.len() - 1]) * 0.5;
        if let Some(last) = times.last_mut() {
            last.1[1] = edge * TIME_RATE;
        }
        times.push((
            "<sil>".to_owned(),
            [edge * TIME_RATE, frames as f64 * TIME_RATE],
        ));
    } else if let Some(last) = times.last_mut() {
        last.1[1] = frames as f64 * TIME_RATE;
    }

    let spoken: Vec<(String, [f64; 2])> = times
        .into_iter()
        .filter(|(token, _)| token != "<sil>")
        .collect();
    if spoken.len() != chars.len() {
        return Err(Fail::Fired {
            chars: chars.len(),
            peaks: spoken.len(),
        });
    }
    Ok(spoken
        .into_iter()
        .zip(chars)
        .map(|((_, [start, end]), ch)| Aligned {
            ch: *ch,
            // `res.append([int(timestamp[0] * 1000), int(timestamp[1] * 1000)])`:
            // whole milliseconds, truncated - which is what the reference this
            // is compared against holds.
            start_ms: (start * 1000.0) as i64 as f64,
            end_ms: (end * 1000.0) as i64 as f64,
        })
        .collect())
}

/// Where the CIF fired: the frames whose peak crossed the threshold, each
/// moved back by [`FORCE_TIME_SHIFT`].
fn fires(peaks: &[f32]) -> Vec<f64> {
    peaks
        .iter()
        .enumerate()
        .filter(|(_, value)| **value >= THRESHOLD)
        .map(|(frame, _)| frame as f64 + FORCE_TIME_SHIFT)
        .collect()
}

/// `cif_wo_hidden`: integrate the weights and subtract one at every crossing,
/// which turns weights into a fresh set of peaks.
fn cif_without_hidden(alphas: &[f32], threshold: f32) -> Vec<f32> {
    let mut integrate = 0.0f32;
    let mut out = Vec::with_capacity(alphas.len());
    for alpha in alphas {
        integrate += alpha;
        out.push(integrate);
        if integrate >= threshold {
            integrate -= threshold;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Peaks that fire at `at`, and nowhere else.
    fn peaks_at(frames: usize, at: &[usize]) -> Vec<f32> {
        let mut peaks = vec![0.0f32; frames];
        for &frame in at {
            peaks[frame] = 1.0;
        }
        peaks
    }

    #[test]
    fn a_fire_is_moved_back_thirty_milliseconds() {
        // Two characters, three fires: the silence at the front, then one
        // per character. Fire at frame 100 is 2.0 s; shifted back 1.5 frames
        // it is 1.97 s, and 20 ms a frame from there.
        let chars = ['你', '好'];
        let tokens = vec!["你".to_owned(), "好".to_owned()];
        let peaks = peaks_at(300, &[10, 100, 160]);
        let times = timestamps(&vec![0.0; 300], &peaks, &chars, &tokens)
            .expect("two fires for two characters");
        assert_eq!(times.len(), 2);
        assert_eq!(times[0].ch, '你');
        assert_eq!(
            times[0].start_ms,
            ((10.0 - 1.5) * 0.02 * 1000.0) as i64 as f64
        );
        assert_eq!(
            times[1].start_ms,
            ((100.0 - 1.5) * 0.02 * 1000.0) as i64 as f64
        );
    }

    #[test]
    fn a_gap_between_fires_is_not_a_character() {
        // One character whose fire is followed by a long silence: the token
        // stops 12 frames after it starts, and the silence that follows is
        // dropped rather than reported as a character.
        let chars = ['好'];
        let tokens = vec!["好".to_owned()];
        let peaks = peaks_at(200, &[50, 100]);
        let times = timestamps(&vec![0.0; 200], &peaks, &chars, &tokens).expect("one character");
        assert_eq!(times.len(), 1);
        assert_eq!(
            times[0].end_ms - times[0].start_ms,
            (MAX_TOKEN_DURATION * TIME_RATE * 1000.0) as i64 as f64,
            "240 ms, the longest a token may last"
        );
    }

    #[test]
    fn too_few_fires_is_refused_not_guessed() {
        let chars = ['你', '好'];
        let tokens = vec!["你".to_owned(), "好".to_owned()];
        let peaks = peaks_at(100, &[20]);
        let err = timestamps(&vec![0.0; 100], &peaks, &chars, &tokens)
            .expect_err("one fire for two characters");
        assert!(matches!(err, Fail::Fired { .. }), "{err}");
    }
}
