// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The transcript the review tools cut on: every character with a start and
//! an end, the sentences the punctuation divides it into, and the measurement
//! of how far those times are from a reference.
//!
//! Two sources make one transcript. SenseVoice supplies the text: what was
//! said, with its punctuation and its colloquial words. Fa-zh supplies the
//! times: given the text and the sound, it puts a boundary on every character.
//! [`Transcript::fuse`] is the two together, and it refuses the pairing when
//! the aligner's characters are not the ones the transcript has, because
//! times that belong to some other text would cut the picture at the wrong
//! place - quietly.
//!
//! [`Transcript::coarse`] is the same transcript without an aligner, built
//! from the decoder's own token spans. It is what a machine with only the one
//! model can offer, and the measurement in [`Transcript::deviation`] is what
//! says whether that is good enough: on the sample in `experiments/model-ab`
//! it is 174 ms out at the mean and 2.0 s at worst, against the 100 ms a
//! character-level cut needs.
//!
//! Times are milliseconds from the start of the clip, as both models report
//! them. Turning them into Concat's document time happens at the command that
//! builds the edit, not here, so nothing in this crate rounds twice.

use serde::{Deserialize, Serialize};

use crate::sensevoice::is_spoken;
use crate::{Fail, Heard};

/// One character of the transcript, and when it was said.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Char {
    /// The character itself: a spoken one, or the punctuation after it.
    pub ch: char,
    /// Milliseconds from the start of the clip.
    pub start_ms: f64,
    /// Milliseconds from the start of the clip. Equal to `start_ms` for
    /// punctuation, which takes no time of its own: it sits at the end of the
    /// character it follows.
    pub end_ms: f64,
}

/// One character's times, as an aligner reports them.
///
/// Fa-zh answers with exactly this: a character and its two boundaries. The
/// same shape serves as the reference a transcript is measured against.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Aligned {
    /// The character the times belong to.
    pub ch: char,
    /// Milliseconds from the start of the clip.
    pub start_ms: f64,
    /// Milliseconds from the start of the clip.
    pub end_ms: f64,
}

/// One sentence: the characters from the last sentence-final punctuation
/// (or the start) up to the next one, included.
///
/// The pause analysis works one sentence at a time, because a candidate that
/// spans two sentences would cut a thought in half.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sentence {
    /// The sentence's text, its closing punctuation included.
    pub text: String,
    /// Milliseconds from the start of the clip: its first character's start.
    pub start_ms: f64,
    /// Milliseconds from the start of the clip: its last character's end.
    pub end_ms: f64,
}

/// A whole transcript: the text, every character timed, and the sentences
/// those characters make.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transcript {
    /// The text, without the model's tags and without the spaces a
    /// non-normalised reading leaves between characters.
    pub text: String,
    /// Every character in order, spaces left out.
    pub chars: Vec<Char>,
    /// The sentences the punctuation divides the characters into.
    pub sentences: Vec<Sentence>,
}

/// How far a transcript's times are from a reference, in milliseconds.
///
/// `start_ms` and `end_ms` are the mean error of each boundary; `mae_ms` is
/// the mean over both, and the three are what `experiments/model-ab` reports
/// so a run here can be compared with the table there. `p95_ms` and `max_ms`
/// are where a single bad character lives: a mean under tolerance with one
/// character a second out still cuts that character's word in the wrong
/// place.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Deviation {
    /// How many characters were compared.
    pub chars: usize,
    /// Mean absolute error of the start boundaries.
    pub start_mae_ms: f64,
    /// Mean absolute error of the end boundaries.
    pub end_mae_ms: f64,
    /// Mean absolute error over both boundaries.
    pub mae_ms: f64,
    /// The error the worst twentieth of the boundaries reach.
    pub p95_ms: f64,
    /// The worst error.
    pub max_ms: f64,
}

impl Transcript {
    /// The transcript an aligner makes of what was heard.
    ///
    /// Every spoken character takes the aligner's times in order; punctuation
    /// takes no time and sits at the end of the character before it. A spoken
    /// character that the aligner does not have, or a different character in
    /// the same place, is [`Fail::AlignmentMismatch`]: the aligner was given
    /// some other text, and its times would land on the wrong characters.
    pub fn fuse(heard: &Heard, aligned: &[Aligned]) -> Result<Self, Fail> {
        let spoken: Vec<char> = heard.spoken().collect();
        if spoken.len() != aligned.len() {
            return Err(Fail::AlignmentMismatch {
                spoken: spoken.len(),
                aligned: aligned.len(),
                first_difference: first_difference(&spoken, aligned),
            });
        }
        if let Some((index, ours, theirs)) = spoken
            .iter()
            .zip(aligned)
            .enumerate()
            .find(|(_, (ours, theirs))| **ours != theirs.ch)
            .map(|(index, (ours, theirs))| (index, *ours, theirs.ch))
        {
            return Err(Fail::AlignmentMismatch {
                spoken: spoken.len(),
                aligned: aligned.len(),
                first_difference: Some(format!(
                    "character {index}, `{ours}` in the transcript and `{theirs}` from the aligner"
                )),
            });
        }

        let mut chars = Vec::with_capacity(heard.text.chars().count());
        let mut next = aligned.iter();
        let mut last_end = 0.0_f64;
        for ch in heard.text.chars() {
            if ch.is_whitespace() {
                continue;
            }
            let times = if is_spoken(ch) {
                let times = next.next().expect("the character counts were checked");
                last_end = times.end_ms;
                (times.start_ms, times.end_ms)
            } else {
                (last_end, last_end)
            };
            chars.push(Char {
                ch,
                start_ms: times.0,
                end_ms: times.1,
            });
        }
        Ok(Self::assemble(chars))
    }

    /// The transcript without an aligner, from the decoder's own token spans.
    ///
    /// A token covers as many characters as its text has, and its span is
    /// shared between them. This is the fallback the design names for a
    /// machine that will not carry the aligner: usable for a sentence, too
    /// coarse for a word, and [`Self::deviation`] is how a run shows it.
    pub fn coarse(heard: &Heard) -> Self {
        let mut pieces = Vec::with_capacity(heard.tokens.len());
        for token in &heard.tokens {
            let count = token.text.chars().count().max(1) as f64;
            let width = f64::from(token.end_ms.saturating_sub(token.start_ms)) / count;
            for (index, ch) in token.text.chars().enumerate() {
                if !is_spoken(ch) {
                    continue;
                }
                let start = f64::from(token.start_ms) + width * index as f64;
                pieces.push((start, start + width));
            }
        }

        let mut chars = Vec::with_capacity(heard.text.chars().count());
        let mut next = pieces.into_iter();
        let mut last_end = 0.0_f64;
        for ch in heard.text.chars() {
            if ch.is_whitespace() {
                continue;
            }
            let times = if is_spoken(ch) {
                let times = next.next().expect("a spoken character has a token");
                last_end = times.1;
                times
            } else {
                (last_end, last_end)
            };
            chars.push(Char {
                ch,
                start_ms: times.0,
                end_ms: times.1,
            });
        }
        Self::assemble(chars)
    }

    /// A transcript from its characters alone.
    ///
    /// The sentences are the punctuation's and the text is the characters in
    /// order, so a caller that has the per-character times of a transcript -
    /// the API is handed them over a call, they are not stored anywhere - gets
    /// the same object the models produce, and the gap analysis can trust that
    /// [`Self::sentences`] and [`Self::chars`] agree.
    ///
    /// A character whose time is not a number, one that ends before it starts,
    /// or one ordered before its neighbour is [`Fail::Transcript`]: a repaired
    /// time would put a cut on the wrong frame, quietly.
    pub fn from_chars(chars: Vec<Char>) -> Result<Self, Fail> {
        let mut last_start = f64::NEG_INFINITY;
        for (index, char) in chars.iter().enumerate() {
            if !char.start_ms.is_finite() || !char.end_ms.is_finite() {
                return Err(Fail::Transcript {
                    why: format!(
                        "character {index} is timed {} to {}, which is not a time",
                        char.start_ms, char.end_ms
                    ),
                });
            }
            if char.end_ms < char.start_ms {
                return Err(Fail::Transcript {
                    why: format!(
                        "character {index} ends at {} ms, before it starts at {} ms",
                        char.end_ms, char.start_ms
                    ),
                });
            }
            if char.start_ms < last_start {
                return Err(Fail::Transcript {
                    why: format!(
                        "character {index} starts at {} ms, before the character at {last_start} ms \
                         that precedes it",
                        char.start_ms
                    ),
                });
            }
            last_start = char.start_ms;
        }
        Ok(Self::assemble(chars))
    }

    /// How far this transcript's spoken-character times are from `reference`.
    pub fn deviation(&self, reference: &[Aligned]) -> Result<Deviation, Fail> {
        let ours: Vec<&Char> = self.chars.iter().filter(|c| is_spoken(c.ch)).collect();
        let spoken_count = ours.len();
        if spoken_count != reference.len() {
            let spoken: Vec<char> = ours.iter().map(|c| c.ch).collect();
            return Err(Fail::AlignmentMismatch {
                spoken: spoken_count,
                aligned: reference.len(),
                first_difference: first_difference(&spoken, reference),
            });
        }
        if let Some((index, ours, theirs)) = ours
            .iter()
            .zip(reference)
            .enumerate()
            .find(|(_, (ours, theirs))| ours.ch != theirs.ch)
            .map(|(index, (ours, theirs))| (index, ours.ch, theirs.ch))
        {
            return Err(Fail::AlignmentMismatch {
                spoken: spoken_count,
                aligned: reference.len(),
                first_difference: Some(format!(
                    "character {index}, `{ours}` in the transcript and `{theirs}` from the reference"
                )),
            });
        }

        let mut errors = Vec::with_capacity(ours.len() * 2);
        let mut start_total = 0.0;
        let mut end_total = 0.0;
        for (ours, theirs) in ours.iter().zip(reference) {
            let start = (ours.start_ms - theirs.start_ms).abs();
            let end = (ours.end_ms - theirs.end_ms).abs();
            start_total += start;
            end_total += end;
            errors.push(start);
            errors.push(end);
        }
        let count = ours.len().max(1) as f64;
        errors.sort_by(|a, b| a.partial_cmp(b).expect("times are finite"));
        let p95 = errors[((errors.len() as f64 * 0.95) as usize).min(errors.len() - 1)];
        Ok(Deviation {
            chars: ours.len(),
            start_mae_ms: start_total / count,
            end_mae_ms: end_total / count,
            mae_ms: (start_total + end_total) / (count * 2.0),
            p95_ms: p95,
            max_ms: *errors.last().expect("one character at least"),
        })
    }

    /// The sentences of `chars`, and the text they add up to.
    fn assemble(chars: Vec<Char>) -> Self {
        let text: String = chars.iter().map(|c| c.ch).collect();
        let mut sentences = Vec::new();
        let mut start = 0;
        for (index, char) in chars.iter().enumerate() {
            if !ends_sentence(char.ch) {
                continue;
            }
            sentences.push(Sentence {
                text: chars[start..=index].iter().map(|c| c.ch).collect(),
                start_ms: chars[start].start_ms,
                end_ms: char.end_ms,
            });
            start = index + 1;
        }
        if start < chars.len() {
            sentences.push(Sentence {
                text: chars[start..].iter().map(|c| c.ch).collect(),
                start_ms: chars[start].start_ms,
                end_ms: chars[chars.len() - 1].end_ms,
            });
        }
        Self {
            text,
            chars,
            sentences,
        }
    }
}

impl Deviation {
    /// Whether every character is inside `tolerance_ms` of its reference.
    ///
    /// The mean is not the test: one character a second out is enough to cut
    /// that word in half, and it barely moves a mean over fifty-four.
    pub fn within(&self, tolerance_ms: f64) -> bool {
        self.max_ms <= tolerance_ms
    }
}

/// Whether `ch` ends a sentence: the full stop, the question mark and the
/// exclamation mark, in either alphabet. A comma is a breath, not a boundary,
/// and the pause analysis looks inside those.
pub fn ends_sentence(ch: char) -> bool {
    matches!(ch, '。' | '！' | '？' | '.' | '!' | '?')
}

/// Where the two sequences first part, for the error message.
fn first_difference(ours: &[char], theirs: &[Aligned]) -> Option<String> {
    if ours.len() != theirs.len() {
        return Some(format!(
            "they have {spoken} and {aligned} characters",
            spoken = ours.len(),
            aligned = theirs.len()
        ));
    }
    ours.iter()
        .zip(theirs)
        .enumerate()
        .find(|(_, (ours, theirs))| **ours != theirs.ch)
        .map(|(index, (ours, theirs))| {
            format!(
                "character {index}, `{ours}` in the transcript and `{theirs}` from the aligner",
                theirs = theirs.ch
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sensevoice::{Heard, Token};

    fn heard(text: &str, tokens: &[(&str, u32, u32)]) -> Heard {
        Heard {
            language: Some("zh".into()),
            emotion: None,
            event: None,
            itn: None,
            text: text.into(),
            tokens: tokens
                .iter()
                .map(|(text, start_ms, end_ms)| Token {
                    text: (*text).into(),
                    start_ms: *start_ms,
                    end_ms: *end_ms,
                })
                .collect(),
        }
    }

    #[test]
    fn punctuation_takes_no_time_and_sits_at_the_character_before_it() {
        let heard = heard(
            "你好，世界。",
            &[
                ("你", 0, 200),
                ("好", 200, 400),
                ("，", 400, 500),
                ("世", 500, 700),
                ("界", 700, 900),
                ("。", 900, 1000),
            ],
        );
        let aligned = [
            Aligned {
                ch: '你',
                start_ms: 0.0,
                end_ms: 180.0,
            },
            Aligned {
                ch: '好',
                start_ms: 190.0,
                end_ms: 380.0,
            },
            Aligned {
                ch: '世',
                start_ms: 520.0,
                end_ms: 700.0,
            },
            Aligned {
                ch: '界',
                start_ms: 710.0,
                end_ms: 880.0,
            },
        ];
        let transcript = Transcript::fuse(&heard, &aligned).expect("the characters line up");
        let comma = transcript
            .chars
            .iter()
            .find(|c| c.ch == '，')
            .expect("a comma");
        assert_eq!((comma.start_ms, comma.end_ms), (380.0, 380.0));
        assert_eq!(transcript.sentences.len(), 1);
        assert_eq!(transcript.sentences[0].text, "你好，世界。");
        assert_eq!(transcript.sentences[0].start_ms, 0.0);
        assert_eq!(transcript.sentences[0].end_ms, 880.0);
    }

    #[test]
    fn a_coarse_time_is_shared_across_a_multi_character_token() {
        let heard = heard("口播", &[("口播", 100, 300)]);
        let transcript = Transcript::coarse(&heard);
        assert_eq!(transcript.chars[0].start_ms, 100.0);
        assert_eq!(transcript.chars[0].end_ms, 200.0);
        assert_eq!(transcript.chars[1].start_ms, 200.0);
        assert_eq!(transcript.chars[1].end_ms, 300.0);
    }

    #[test]
    fn an_aligner_given_other_text_is_refused() {
        let heard = heard("口播", &[("口", 0, 100), ("播", 100, 200)]);
        let aligned = [
            Aligned {
                ch: '口',
                start_ms: 0.0,
                end_ms: 100.0,
            },
            Aligned {
                ch: '波',
                start_ms: 100.0,
                end_ms: 200.0,
            },
        ];
        let err = Transcript::fuse(&heard, &aligned).expect_err("a different character");
        let message = err.to_string();
        assert!(message.contains("character 1"), "{message}");
    }

    #[test]
    fn an_aligner_missing_characters_is_refused() {
        let heard = heard("口播", &[("口", 0, 100), ("播", 100, 200)]);
        let aligned = [Aligned {
            ch: '口',
            start_ms: 0.0,
            end_ms: 100.0,
        }];
        let err = Transcript::fuse(&heard, &aligned).expect_err("a shorter answer");
        assert!(matches!(
            err,
            Fail::AlignmentMismatch {
                spoken: 2,
                aligned: 1,
                ..
            }
        ));
    }

    #[test]
    fn tolerance_is_the_worst_character_not_the_mean() {
        let deviation = Deviation {
            chars: 50,
            start_mae_ms: 20.0,
            end_mae_ms: 20.0,
            mae_ms: 20.0,
            p95_ms: 40.0,
            max_ms: 320.0,
        };
        assert!(!deviation.within(100.0));
    }
}
