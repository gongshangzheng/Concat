// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Reading SenseVoice's emission: the greedy reading that gives the text, and
//! the forced alignment that gives each token its span.
//!
//! The graph answers with `logits`, one row per encoder frame and one column
//! per vocabulary entry (25055 of them). Two different questions are asked of
//! that one tensor:
//!
//! - **What was said** is [`greedy`]: the argmax of every frame, runs of the
//!   same id collapsed to one, blanks dropped. That is `sense_voice/model.py`
//!   `inference`'s own loop, and its output is the tagged line - the four
//!   `<|...|>` tags and then the transcript.
//! - **When it was said** is [`forced_align`]: the same emission aligned
//!   against the ids the text names, which is what
//!   `models/sense_voice/utils/ctc_alignment.py` does in FunASR and what
//!   `model.py` calls with `ignore_id=self.ignore_id` after zeroing the blank
//!   score on every frame whose argmax is blank.
//!
//! Both take the graph's raw logits. Only the alignment needs the probabilities,
//! so [`log_prob_of`] does the log-softmax for one frame over the handful of
//! ids the alignment cares about rather than over all 25055 - the emission for
//! twenty seconds is two thousand frames of a hundred megabytes, and the
//! alignment reads at most `2 * characters + 1` columns of it.
//!
//! The times come out of the alignment, not out of a spike detector: the
//! model's own `output_timestamp=True` path is the forced alignment below, and
//! its two quirks are reproduced on purpose, because a "cleaner" version
//! aligns the same text differently:
//!
//! 1. the four tag columns are skipped before the alignment starts (the
//!    frames at the front are the model's scratch space for them);
//! 2. on a frame whose argmax is blank, the blank's log probability is
//!    replaced by `0.0` - a value no probability can reach - which pulls the
//!    path onto blank frames between tokens.

/// The vocabulary's blank id, `self.blank_id` in `model.py`.
pub const BLANK: usize = 0;

/// The greedy reading of an emission: argmax per frame, repeats collapsed,
/// blanks dropped.
///
/// `logits` is `frames` rows of `vocab` values, row-major. The argmax is the
/// same on logits and on log probabilities, so nothing is normalised here.
pub fn greedy(logits: &[f32], frames: usize, vocab: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut previous = usize::MAX;
    for frame in 0..frames {
        let row = &logits[frame * vocab..(frame + 1) * vocab];
        let mut best = 0;
        let mut best_value = f32::NEG_INFINITY;
        for (id, &value) in row.iter().enumerate() {
            if value > best_value {
                best_value = value;
                best = id;
            }
        }
        if best != previous && best != BLANK {
            out.push(best);
        }
        previous = best;
    }
    out
}

/// One frame's argmax.
pub fn argmax(row: &[f32]) -> usize {
    let mut best = 0;
    let mut best_value = f32::NEG_INFINITY;
    for (id, &value) in row.iter().enumerate() {
        if value > best_value {
            best_value = value;
            best = id;
        }
    }
    best
}

/// The log probability of each id in `wanted` on one frame, and the frame's
/// argmax.
///
/// `wanted` is small and need not be sorted. The blank's score becomes `0.0`
/// when the frame's argmax is the blank, as `model.py` sets it before aligning.
pub fn log_prob_of(row: &[f32], wanted: &[usize]) -> (Vec<f32>, usize) {
    let mut maximum = f32::NEG_INFINITY;
    for &value in row {
        if value > maximum {
            maximum = value;
        }
    }
    let mut sum = 0.0f64;
    for &value in row {
        sum += f64::from(value - maximum).exp();
    }
    let norm = maximum as f64 + sum.ln();
    let best = argmax(row);
    let scores: Vec<f32> = wanted
        .iter()
        .map(|&id| {
            if id == BLANK && best == BLANK {
                0.0
            } else {
                (f64::from(row[id]) - norm) as f32
            }
        })
        .collect();
    (scores, best)
}

/// The CTC forced alignment of `targets` against `log_probs`.
///
/// `log_probs` is `frames` rows of `columns` scores, one column per id the
/// caller cares about (see [`log_prob_of`]); `blank` is the blank's column and
/// `targets` are the columns of the tokens to align, in order. The answer is
/// the column each frame was taken to carry, `frames` long - the `alignments`
/// `ctc_forced_align` returns.
///
/// Mostly a column is the blank's. A target's column is never used for more
/// than one frame unless the token at that column is repeated, which is what
/// makes two `呃` two spans.
pub fn forced_align(
    log_probs: &[f32],
    frames: usize,
    columns: usize,
    blank: usize,
    targets: &[usize],
) -> Vec<usize> {
    const PAD: usize = 2;
    // The trellis's state labels, `_t_a_r_g_e_t_s_`: blank and target
    // alternating, blank at both ends, so state `2k + 1` is `targets[k]`.
    // They are columns, not ids: the trellis only ever holds columns, because
    // two tokens can share an id.
    let mut labels = Vec::with_capacity(2 * targets.len() + 1);
    for target in targets {
        labels.push(blank);
        labels.push(*target);
    }
    labels.push(blank);
    let states = labels.len();
    let padded = states + PAD;
    // A state may be entered from two back when its label differs from the
    // one two back, which is what makes a repeated character align as two.
    let skip: Vec<bool> = (0..padded)
        .map(|state| state >= PAD + 2 && labels[state - PAD] != labels[state - PAD - 2])
        .collect();
    let score =
        |frame: usize, state: usize| -> f32 { log_probs[frame * columns + labels[state - PAD]] };

    let minus_infinity = f32::NEG_INFINITY;
    let mut best = vec![minus_infinity; padded];
    let mut next = vec![minus_infinity; padded];
    let mut back = vec![0u8; frames * padded];
    if frames == 0 {
        return Vec::new();
    }
    // `best_score[:, padding_num + 0]` and `+ 1`: the first state (blank) and
    // the first target.
    best[PAD] = score(0, PAD);
    if states > 1 {
        best[PAD + 1] = score(0, PAD + 1);
    }
    for frame in 1..frames {
        next.iter_mut().for_each(|value| *value = minus_infinity);
        for state in PAD..padded {
            let same = best[state];
            let previous = best[state - 1];
            let skipped = if skip[state] {
                best[state - 2]
            } else {
                minus_infinity
            };
            let (best_value, from) = if same >= previous && same >= skipped {
                (same, 0u8)
            } else if previous >= skipped {
                (previous, 1)
            } else {
                (skipped, 2)
            };
            if best_value == minus_infinity {
                continue;
            }
            next[state] = score(frame, state) + best_value;
            back[frame * padded + state] = from;
        }
        std::mem::swap(&mut best, &mut next);
    }

    // The path ends in the last target's state, or in the blank after it.
    let last_target = PAD + 2 * targets.len() - 1;
    let last_blank = PAD + 2 * targets.len();
    let mut state = if best[last_target] >= best[last_blank] {
        last_target
    } else {
        last_blank
    };
    let mut path = vec![0usize; frames];
    for frame in (1..frames).rev() {
        path[frame] = state;
        state -= usize::from(back[frame * padded + state]);
    }
    path[0] = state;
    path.iter()
        .map(|&state| {
            if state < PAD {
                blank
            } else {
                labels[state - PAD]
            }
        })
        .collect()
}

/// One token's span, as the forced alignment read it: the token's id, and
/// its frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// The token's id in the vocabulary.
    pub id: usize,
    /// The frame it starts on, counted from the first frame after the tags.
    pub start: usize,
    /// The frame after it ends.
    pub end: usize,
}

/// The spans the aligned path gives the tokens, in order.
///
/// `path` is [`forced_align`]'s answer, whose values are **columns** of
/// `wanted`; `targets` are the columns the alignment was given, in the same
/// space, and `blank` is the blank's column. The ids the spans name are read
/// back through `wanted`, because the path cannot carry them: two targets with
/// the same id share a column, and the trellis only ever holds columns.
///
/// A frame starts a span when the path first holds its column after another
/// column, which is `groupby` in `model.py`. A token that the path never
/// visits yields no span - the caller checks the count, because a missing
/// token would put its neighbour's time on its characters.
pub fn spans(path: &[usize], wanted: &[usize], blank: usize, targets: &[usize]) -> Vec<Span> {
    let mut out = Vec::with_capacity(targets.len());
    let mut index = 0;
    let mut frame = 0;
    while frame < path.len() {
        let column = path[frame];
        let start = frame;
        while frame < path.len() && path[frame] == column {
            frame += 1;
        }
        if column != blank && Some(&column) == targets.get(index) {
            out.push(Span {
                id: wanted.get(column).copied().unwrap_or(usize::MAX),
                start,
                end: frame,
            });
            index += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An emission where frame `t`'s logit for `id` is `scores[t][id]`.
    fn emission(rows: &[&[(usize, f32)]], vocab: usize) -> Vec<f32> {
        let mut out = vec![-10.0f32; rows.len() * vocab];
        for (t, row) in rows.iter().enumerate() {
            for &(id, value) in row.iter() {
                out[t * vocab + id] = value;
            }
        }
        out
    }

    #[test]
    fn greedy_collapses_runs_and_drops_blanks() {
        let logits = emission(
            &[
                &[(1, 5.0)],
                &[(1, 4.0)],
                &[(0, 9.0)],
                &[(2, 1.0)],
                &[(2, 2.0)],
            ],
            3,
        );
        assert_eq!(greedy(&logits, 5, 3), vec![1, 2]);
    }

    #[test]
    fn a_path_that_repeats_a_character_keeps_both() {
        // Two targets with the same id must align to two runs, which needs
        // the skip between them to be forbidden.
        let rows: Vec<&[(usize, f32)]> = vec![
            &[(1, 5.0)],
            &[(1, 5.0)],
            &[(0, 5.0)],
            &[(1, 5.0)],
            &[(1, 5.0)],
        ];
        let logits = emission(&rows, 2);
        let wanted = [0, 1];
        let mut probs = Vec::new();
        for frame in 0..rows.len() {
            let (scores, _) = log_prob_of(&logits[frame * 2..(frame + 1) * 2], &wanted);
            probs.extend_from_slice(&scores);
        }
        let path = forced_align(&probs, rows.len(), 2, 0, &[1, 1]);
        let spans = spans(&path, &wanted, 0, &[1, 1]);
        assert_eq!(spans.len(), 2, "{path:?}");
        assert!(spans[0].end <= spans[1].start, "{spans:?}");
        assert!(spans.iter().all(|span| span.id == 1), "{spans:?}");
    }

    #[test]
    fn an_alignment_reads_every_token_it_was_given() {
        // Four frames, three targets: the path has to visit all three states.
        let rows: Vec<&[(usize, f32)]> = vec![&[(1, 9.0)], &[(2, 9.0)], &[(3, 9.0)], &[(0, 9.0)]];
        let logits = emission(&rows, 4);
        let wanted = [0, 1, 2, 3];
        let mut probs = Vec::new();
        for frame in 0..rows.len() {
            let (scores, _) = log_prob_of(&logits[frame * 4..(frame + 1) * 4], &wanted);
            probs.extend_from_slice(&scores);
        }
        let path = forced_align(&probs, rows.len(), wanted.len(), 0, &[1, 2, 3]);
        let spans = spans(&path, &wanted, 0, &[1, 2, 3]);
        assert_eq!(spans.len(), 3, "{path:?}");
        assert_eq!(spans[0].start, 0);
        assert_eq!(spans[2].end, 3);
        assert_eq!(
            spans.iter().map(|span| span.id).collect::<Vec<usize>>(),
            vec![1, 2, 3]
        );
    }

    #[test]
    fn a_frame_whose_argmax_is_blank_scores_blank_as_zero() {
        let row = [9.0f32, 1.0];
        let (scores, best) = log_prob_of(&row, &[0, 1]);
        assert_eq!(best, 0);
        assert_eq!(scores[0], 0.0, "the reference zeroes it before aligning");
        assert!(scores[1] < 0.0);
    }
}
