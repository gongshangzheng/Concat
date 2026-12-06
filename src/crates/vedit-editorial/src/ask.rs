// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! What was asked for, and the stretches of the transcript it means.
//!
//! Three ways to say "take this out", because there are three ways a person
//! says it while reviewing a read-aloud: these characters, this gap, or
//! everything but these characters. Each resolves to the same thing - a list of
//! spans on the transcript's clock - and the plan after this is one code path.

use vedit_speech::Transcript;
use vedit_speech::candidates::{Candidate, Span};

use crate::plan::Fail;

/// What to take out.
#[derive(Clone, PartialEq, Debug)]
pub enum Selection {
    /// The characters `[from, to)`, counted the way [`Transcript::chars`] counts
    /// them, spaces left out. The cut runs from the first one's start to the
    /// last one's end.
    Chars {
        /// The first character to delete.
        from: usize,
        /// One past the last.
        to: usize,
    },
    /// The candidates with these indices, as `vedit_speech::candidates` gave
    /// them: the cut runs over each one's `suggested` span.
    Candidates {
        /// Which candidates, in any order; a repeat counts once.
        indices: Vec<usize>,
    },
    /// Everything but these characters: the ranges are what stays, and the gaps
    /// between them - and everything before the first and after the last - is
    /// what the cut takes.
    Keep {
        /// The ranges to keep, `[from, to)` each, in any order.
        ranges: Vec<(usize, usize)>,
    },
}

impl Selection {
    /// The spans on the transcript's clock this asks to take out, in time order
    /// and merged, in milliseconds from the start of the anchor clip's sound.
    ///
    /// `candidates` is read only by [`Selection::Candidates`]; it is the list
    /// the indices were given against, and an index past its end is refused
    /// rather than guessed at.
    pub fn resolve(
        &self,
        transcript: &Transcript,
        candidates: &[Candidate],
    ) -> Result<Vec<Span>, Fail> {
        let chars = transcript.chars.len();
        let mut spans = match self {
            Selection::Chars { from, to } => {
                if *from >= *to || *to > chars {
                    return Err(Fail::CharsOutOfRange {
                        from: *from,
                        to: *to,
                        chars,
                    });
                }
                let first = &transcript.chars[*from];
                let last = &transcript.chars[to - 1];
                vec![Span {
                    start_ms: first.start_ms,
                    end_ms: last.end_ms,
                }]
            }
            Selection::Candidates { indices } => {
                let mut out = Vec::with_capacity(indices.len());
                for index in indices {
                    let candidate = candidates.get(*index).ok_or(Fail::CandidateOutOfRange {
                        index: *index,
                        candidates: candidates.len(),
                    })?;
                    out.push(candidate.suggested);
                }
                out
            }
            Selection::Keep { ranges } => {
                if ranges.is_empty() {
                    return Err(Fail::NothingToDelete {
                        why: "every character is kept",
                    });
                }
                for (from, to) in ranges {
                    if *from >= *to || *to > chars {
                        return Err(Fail::CharsOutOfRange {
                            from: *from,
                            to: *to,
                            chars,
                        });
                    }
                }
                let mut keep: Vec<(usize, usize)> = ranges.clone();
                keep.sort_unstable();
                // The characters before the first range, between two of them,
                // and after the last: each gap's span runs from its first
                // character's start to its last one's end.
                let mut out = Vec::new();
                let mut at = 0;
                for (from, to) in keep {
                    if from > at {
                        out.push(gap(transcript, at, from));
                    }
                    at = at.max(to);
                }
                if at < chars {
                    out.push(gap(transcript, at, chars));
                }
                if out.is_empty() {
                    return Err(Fail::NothingToDelete {
                        why: "every character is kept",
                    });
                }
                out
            }
        };
        spans.retain(|span| span.end_ms > span.start_ms);
        for span in &spans {
            if !span.start_ms.is_finite() || !span.end_ms.is_finite() {
                return Err(Fail::NotATime { ms: span.start_ms });
            }
        }
        Ok(merge(spans))
    }
}

/// The span the characters `[from, to)` of `transcript` take.
fn gap(transcript: &Transcript, from: usize, to: usize) -> Span {
    let first = &transcript.chars[from];
    let last = &transcript.chars[to - 1];
    Span {
        start_ms: first.start_ms,
        end_ms: last.end_ms,
    }
}

/// The spans in time order, with the ones that touch or overlap made one.
///
/// Two ways of asking for the same stretch - a deleted word and the pause after
/// it, a run of characters and the gap before it - would otherwise make two
/// cuts whose corners meet, and a cut whose end is another's start has a
/// zero-length piece between them that no command can name.
fn merge(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_by(|a, b| a.start_ms.total_cmp(&b.start_ms));
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        match out.last_mut() {
            Some(last) if span.start_ms <= last.end_ms + HALF_A_MILLISECOND => {
                last.end_ms = last.end_ms.max(span.end_ms);
            }
            _ => out.push(span),
        }
    }
    out
}

/// How far apart two spans may be and still be one cut: half a millisecond, the
/// unit the times arrive in and a twenty-fifth of a frame at 30 fps.
const HALF_A_MILLISECOND: f64 = 0.5;

#[cfg(test)]
mod tests {
    use super::*;
    use vedit_speech::Char;

    fn transcript(text: &str) -> Transcript {
        let mut at = 0.0;
        let chars = text
            .chars()
            .map(|ch| {
                let start = at;
                at += 100.0;
                Char {
                    ch,
                    start_ms: start,
                    end_ms: at,
                }
            })
            .collect();
        Transcript::from_chars(chars).expect("times in order")
    }

    #[test]
    fn a_transcript_of_no_characters_keeps_nothing_which_is_nothing_to_delete() {
        let t = transcript("");
        let fail = Selection::Keep {
            ranges: vec![(0, 1)],
        }
        .resolve(&t, &[])
        .expect_err("there is no character to keep");
        assert!(fail.to_string().contains("of the 0"), "{fail}");
    }

    fn candidate(start_ms: f64, end_ms: f64) -> Candidate {
        Candidate {
            kind: vedit_speech::candidates::Kind::Pause,
            source: Span { start_ms, end_ms },
            suggested: Span {
                start_ms: start_ms + 60.0,
                end_ms: end_ms - 60.0,
            },
            sentence: 0,
            energy_db: None,
        }
    }

    #[test]
    fn characters_resolve_to_the_first_start_and_the_last_end() {
        let t = transcript("你好世界");
        let spans = Selection::Chars { from: 1, to: 3 }
            .resolve(&t, &[])
            .expect("inside the transcript");
        assert_eq!(
            spans,
            [Span {
                start_ms: 100.0,
                end_ms: 300.0
            }]
        );
    }

    #[test]
    fn a_candidate_resolves_to_its_suggestion() {
        let t = transcript("你好");
        let spans = Selection::Candidates { indices: vec![0] }
            .resolve(&t, &[candidate(100.0, 400.0)])
            .expect("one candidate");
        assert_eq!(
            spans,
            [Span {
                start_ms: 160.0,
                end_ms: 340.0
            }]
        );
    }

    #[test]
    fn keeping_ranges_takes_the_gaps_between_them() {
        let t = transcript("一二三四五");
        let spans = Selection::Keep {
            ranges: vec![(1, 2), (3, 4)],
        }
        .resolve(&t, &[])
        .expect("two ranges");
        assert_eq!(
            spans,
            [
                Span {
                    start_ms: 0.0,
                    end_ms: 100.0
                },
                Span {
                    start_ms: 200.0,
                    end_ms: 300.0
                },
                Span {
                    start_ms: 400.0,
                    end_ms: 500.0
                },
            ]
        );
    }

    #[test]
    fn two_cuts_that_touch_are_one_cut() {
        // Two candidates whose suggestions meet at 300 ms: one cut, so no
        // zero-length piece is left between them for a command to name.
        let spans = merge(vec![
            Span {
                start_ms: 100.0,
                end_ms: 300.0,
            },
            Span {
                start_ms: 300.0,
                end_ms: 500.0,
            },
        ]);
        assert_eq!(
            spans,
            [Span {
                start_ms: 100.0,
                end_ms: 500.0
            }]
        );
    }

    #[test]
    fn two_cuts_apart_stay_two() {
        let spans = merge(vec![
            Span {
                start_ms: 100.0,
                end_ms: 300.0,
            },
            Span {
                start_ms: 400.0,
                end_ms: 500.0,
            },
        ]);
        assert_eq!(spans.len(), 2);
    }

    #[test]
    fn a_selection_past_the_transcript_says_which_characters() {
        let t = transcript("你好");
        let fail = Selection::Chars { from: 0, to: 9 }
            .resolve(&t, &[])
            .expect_err("past the end");
        assert!(fail.to_string().contains("of the 2"), "{fail}");
    }

    #[test]
    fn a_candidate_index_past_the_list_says_which_and_how_many() {
        let t = transcript("你好");
        let fail = Selection::Candidates { indices: vec![3] }
            .resolve(&t, &[candidate(0.0, 200.0)])
            .expect_err("one candidate only");
        assert!(fail.to_string().contains("3 of the 1"), "{fail}");
    }

    #[test]
    fn keeping_everything_is_nothing_to_delete() {
        let t = transcript("你好");
        let fail = Selection::Keep {
            ranges: vec![(0, 2)],
        }
        .resolve(&t, &[])
        .expect_err("nothing is taken");
        assert!(fail.to_string().contains("nothing to delete"), "{fail}");
    }
}
