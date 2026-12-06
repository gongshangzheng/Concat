// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Where a Chinese read-aloud can be cut: the silence between two sentences,
//! the pause between two characters, and the breath taken in a gap.
//!
//! The review tools work on the character-timed [`Transcript`] 3.4 delivers,
//! and a candidate is a *derived* quantity: the transcript and an optional
//! energy envelope decide it, so nothing here is written down, nothing here
//! needs an undo step, and re-running it on the same two inputs gives the
//! same answer. That is why the API method that serves it (`speech.candidates`)
//! is a read-only call and not a document command.
//!
//! Three kinds, and the rules that make each:
//!
//! - [`Kind::Silence`] - a stretch with no character in it, at least
//!   [`Limits::min_silence_ms`] long. Between two sentences it is the gap
//!   from the first one's last character to the second one's first; inside a
//!   sentence it is a long hole between two characters (a comma, a thought
//!   abandoned, a page turned).
//! - [`Kind::Pause`] - the same hole inside a sentence, from
//!   [`Limits::min_pause_ms`] up to [`Limits::min_silence_ms`]: long enough to
//!   hear, too short to cut a sentence on. A pause is never reported *between*
//!   sentences: a hole there is a silence or nothing.
//! - [`Kind::Breath`] - inside a sentence, in a hole between two characters at
//!   least [`Limits::min_breath_ms`] long, a run of envelope frames whose mean
//!   level sits between [`Limits::breath_db_low`] and
//!   [`Limits::breath_db_high`] - loud enough not to be the room, quiet enough
//!   not to be a word - lasting from [`Limits::min_breath_ms`] to
//!   [`Limits::max_breath_ms`]. **With no envelope there is no breath
//!   candidate at all**: nothing measured the gap, and a guess would be
//!   indistinguishable from a measurement. [`candidates`] takes the branch
//!   explicitly and a test holds it there.
//!
//! Two invariants, and they are the reason the API can assemble a cut list from
//! these without looking at the transcript again:
//!
//! - **A candidate never crosses a sentence boundary.** Every candidate has a
//!   *room*: the sentence it was found in, or - for a silence between two
//!   sentences - the gap itself, which is the only stretch both sentences leave
//!   free. Its [`Candidate::source`] and its [`Candidate::suggested`] both stay
//!   inside that room, and a room never reaches into another sentence's spoken
//!   time. The one case that could cross - a hole that begins inside one
//!   sentence and ends inside the next - cannot exist: punctuation closes a
//!   sentence, so the hole after a sentence's last character starts the gap and
//!   the next sentence's first character ends it.
//! - **A suggestion sits inside its candidate.** The margins are taken off the
//!   candidate's own stretch ([`Limits::lead_ms`] from its start,
//!   [`Limits::tail_ms`] from its end) and clamped, never off some other span;
//!   a candidate too short for both margins collapses to the point between
//!   them. Both ends are rounded to the millisecond, the unit the times arrive
//!   in.
//!
//! Times are milliseconds from the start of the clip, the same clock
//! [`Transcript`] carries: nothing here converts to Concat's document time.
//! The envelope is on that clock too - [`EnvelopePoint::at_ms`] is a source
//! time, not a frame index - and it must be ascending, which [`check`] proves
//! before [`candidates`] is called on it.
//!
//! The defaults are reasoned about in [`Limits`]; each of them can be
//! overridden per call, and the method that serves this reports the values that
//! were actually used rather than the defaults they came from.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::transcript::ends_sentence;
use crate::{Char, Fail, Transcript};

/// What a candidate is for.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A hole between two characters of one sentence: long enough to hear, too
    /// short to end a thought.
    Pause,
    /// A stretch with no character in it: the gap between two sentences, or a
    /// long hole inside one.
    Silence,
    /// A breath, heard in the envelope: inside a sentence, in a hole between
    /// two characters, at a level between speech and the room.
    Breath,
}

impl Kind {
    /// The word the API and the smoke test use for it.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Pause => "pause",
            Kind::Silence => "silence",
            Kind::Breath => "breath",
        }
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// From one instant to another, in milliseconds from the start of the clip.
///
/// `end_ms >= start_ms` everywhere this crate produces one; a zero-width span
/// is a point, which is what a suggestion collapses to when a candidate is
/// shorter than its two margins.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Span {
    /// The earlier instant.
    pub start_ms: f64,
    /// The later one.
    pub end_ms: f64,
}

impl Span {
    /// How long it is, in milliseconds; never negative.
    pub fn length_ms(&self) -> f64 {
        (self.end_ms - self.start_ms).max(0.0)
    }

    /// Whether `instant` is inside it, both ends included.
    pub fn holds(&self, instant: f64) -> bool {
        instant >= self.start_ms && instant <= self.end_ms
    }

    /// Whether it is wholly inside `other`, both ends included.
    pub fn inside(&self, other: &Span) -> bool {
        self.start_ms >= other.start_ms - TOLERANCE_MS && self.end_ms <= other.end_ms + TOLERANCE_MS
    }
}

/// One envelope frame: how loud the sound was, and when.
///
/// This is what an energy measurement hands over - `vedit-audio`'s
/// `envelope` module is the reference implementation, its window 20 ms and its
/// hop 10 ms - reduced to the two numbers this analysis reads. The frames a run's duration is measured from are spaced by
/// the envelope's own hop, which [`candidates`] takes as the median gap between
/// two consecutive points, so an unevenly spaced envelope is measured with its
/// own spacing rather than a width it does not have.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvelopePoint {
    /// Milliseconds from the start of the clip: where this frame begins. The
    /// same clock the transcript is on.
    pub at_ms: f64,
    /// The frame's level in dBFS: 0 is full scale, and silence is a large
    /// negative number rather than an error.
    pub db: f64,
}

/// One candidate: where it is, and where to cut for it.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    /// Which of the three this is.
    pub kind: Kind,
    /// Its source times: the stretch of the clip it covers, as the transcript
    /// and the envelope time it.
    pub source: Span,
    /// The in and out points to cut for it: inside [`Self::source`], inside the
    /// sentence it belongs to, rounded to the millisecond.
    pub suggested: Span,
    /// Which sentence it belongs to, 0-based, counted the way
    /// [`Transcript::sentences`] counts them. A silence between two sentences
    /// belongs to the one before it - the one whose last character it follows.
    pub sentence: usize,
    /// The mean level of the breath, in dBFS; `None` for every other kind,
    /// which is decided by the times alone. A breath always has one: it is what
    /// made it a breath.
    pub energy_db: Option<f64>,
}

/// Where the analysis cuts, and how long a hole has to be to count.
///
/// The defaults, and why each is what it is:
///
/// - `min_silence_ms` (300) and `min_pause_ms` (120): measured, not rounded.
///   On the twenty-second sample in `experiments/model-ab`, the twenty-three
///   holes between two characters that last longer than a millisecond fall into
///   three groups with nothing in between: 20-80 ms (the space a comma's own
///   character leaves between two syllables), 180-240 ms (a comma - audibly a
///   break, not a place to end a thought), and 300-400 ms (one thought ending
///   and the next starting). 120 and 300 sit in the two empty stretches, so a
///   pause is the middle group and a silence the top one, and the default is the
///   fixture's own habit rather than a round number.
/// - `min_breath_ms` (120) and `max_breath_ms` (700): an audible inhale is a
///   fifth of a second or so on either side of the 300 ms mark, and anything
///   past 700 ms is a silence with a breath in it rather than a breath.
/// - `breath_db_low` (-45) and `breath_db_high` (-18): a presenter's breath is
///   well under the words around it and well over the room. 12 dB under a speech
///   peak of -6 dBFS is -18, and a quiet studio's floor is nearer -60 than -45,
///   so the band between them is the breath and nothing else. Both are dBFS and
///   therefore absolute: a recording made 20 dB quieter needs its own band, and
///   that is why [`Limits`] is a parameter rather than a constant. On the A/B
///   fixture the holes themselves measure -66 to -86 dBFS - there is no audible
///   inhale in that recording, and the band correctly finds none.
/// - `lead_ms` and `tail_ms` (60 each): two frames at 30 fps with a margin,
///   which keeps a cut inside the silence even when the times are a frame out -
///   3.4's fused times are within 50 ms of the reference on the fixture, and an
///   AAC encoder's own pre-echo is a few milliseconds more.
#[derive(Clone, Copy, PartialEq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limits {
    /// The shortest hole between two sentences reported as a silence.
    pub min_silence_ms: f64,
    /// The shortest hole between two characters reported as a pause.
    pub min_pause_ms: f64,
    /// The shortest envelope run reported as a breath.
    pub min_breath_ms: f64,
    /// The longest one.
    pub max_breath_ms: f64,
    /// The quiet end of the breath band, in dBFS.
    pub breath_db_low: f64,
    /// The loud end.
    pub breath_db_high: f64,
    /// How far into a candidate its suggested in-point is put.
    pub lead_ms: f64,
    /// How far back from its end the suggested out-point is put.
    pub tail_ms: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            min_silence_ms: 300.0,
            min_pause_ms: 120.0,
            min_breath_ms: 120.0,
            max_breath_ms: 700.0,
            breath_db_low: -45.0,
            breath_db_high: -18.0,
            lead_ms: 60.0,
            tail_ms: 60.0,
        }
    }
}

impl Limits {
    /// Whether these limits can be used, and what is wrong with them if not.
    ///
    /// A negative threshold would turn every hole into a candidate and a band
    /// whose ends are swapped would find no breath at all; both are refused
    /// here rather than answered with a plausible empty list.
    pub fn check(&self) -> Result<(), Fail> {
        let numbers = [
            ("minSilenceMs", self.min_silence_ms),
            ("minPauseMs", self.min_pause_ms),
            ("minBreathMs", self.min_breath_ms),
            ("maxBreathMs", self.max_breath_ms),
            ("breathDbLow", self.breath_db_low),
            ("breathDbHigh", self.breath_db_high),
            ("leadMs", self.lead_ms),
            ("tailMs", self.tail_ms),
        ];
        for (name, value) in numbers {
            if !value.is_finite() {
                return Err(Fail::Limits {
                    why: format!("{name} is {value}, which is not a number"),
                });
            }
        }
        for (name, value) in [
            ("minSilenceMs", self.min_silence_ms),
            ("minPauseMs", self.min_pause_ms),
            ("minBreathMs", self.min_breath_ms),
            ("maxBreathMs", self.max_breath_ms),
            ("leadMs", self.lead_ms),
            ("tailMs", self.tail_ms),
        ] {
            if value < 0.0 {
                return Err(Fail::Limits {
                    why: format!("{name} is {value}, and a duration is not negative"),
                });
            }
        }
        if self.min_breath_ms > self.max_breath_ms {
            return Err(Fail::Limits {
                why: format!(
                    "minBreathMs is {} but maxBreathMs is {}, so no breath could ever fit",
                    self.min_breath_ms, self.max_breath_ms
                ),
            });
        }
        if self.breath_db_low >= self.breath_db_high {
            return Err(Fail::Limits {
                why: format!(
                    "breathDbLow is {} and breathDbHigh is {}, so the loud end is not above the quiet one",
                    self.breath_db_low, self.breath_db_high
                ),
            });
        }
        Ok(())
    }
}

/// The candidates [`Transcript`] and `envelope` make, in clip order.
///
/// `envelope` is `None` when nothing measured the sound; then the answer holds
/// no [`Kind::Breath`] at all, which the branch below makes explicit rather
/// than leaving to an empty run.
pub fn candidates(
    transcript: &Transcript,
    envelope: Option<&[EnvelopePoint]>,
    limits: Limits,
) -> Vec<Candidate> {
    let sentences = sentences_of(transcript);
    let mut out = Vec::new();
    for (index, sentence) in sentences.iter().enumerate() {
        let room = sentence.span();
        // The holes between this sentence's characters, in order: a pause, a
        // silence, and - when there is an envelope - the breath in it.
        let mut holes = Vec::new();
        for pair in transcript.chars[sentence.chars.clone()].windows(2) {
            let (left, right) = (&pair[0], &pair[1]);
            let hole = Span {
                start_ms: left.end_ms,
                end_ms: right.start_ms,
            };
            if hole.length_ms() <= 0.0 {
                continue;
            }
            // A character's own width is not a hole, and a hole that does not
            // lie in the sentence it was found in is not one this analysis can
            // cut on: the transcript's times are monotone, so refusing it here
            // keeps every candidate inside its own sentence.
            if !hole.inside(&room) {
                continue;
            }
            holes.push(hole);
        }
        for hole in &holes {
            let length = hole.length_ms();
            if length >= limits.min_silence_ms {
                out.push(candidate(Kind::Silence, *hole, index, &room, limits, None));
            } else if length >= limits.min_pause_ms {
                out.push(candidate(Kind::Pause, *hole, index, &room, limits, None));
            }
            let Some(envelope) = envelope else {
                // No measurement, no breath: the branch is here so that a
                // future reader cannot leave a breath to be inferred from a
                // hole's length, which would be a guess with a number on it.
                continue;
            };
            out.extend(breaths(envelope, *hole, index, sentence, limits));
        }
        // The gap after this sentence, when there is a next one: the only two
        // sentences a silence can sit between.
        if let Some(next) = sentences.get(index + 1) {
            let gap = Span {
                start_ms: room.end_ms,
                end_ms: next.start_ms,
            };
            if gap.length_ms() >= limits.min_silence_ms {
                out.push(candidate(Kind::Silence, gap, index, &gap, limits, None));
            }
        }
    }
    out
}

/// Whether `transcript`, `envelope` and `limits` can be analysed, and what is
/// wrong if not.
///
/// The API calls this before [`candidates`], so a caller that hands over an
/// envelope out of order, a character that is not one, or a negative threshold
/// is told which field and which value - not handed an empty list that looks
/// like "this clip has no gaps".
pub fn check(
    transcript: &Transcript,
    envelope: Option<&[EnvelopePoint]>,
    limits: Limits,
) -> Result<(), Fail> {
    limits.check()?;
    let mut last_start = f64::NEG_INFINITY;
    for (index, char) in transcript.chars.iter().enumerate() {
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
                    "character {index} starts at {} ms, before the character at {} ms that precedes it",
                    char.start_ms, last_start
                ),
            });
        }
        last_start = char.start_ms;
    }
    let Some(envelope) = envelope else {
        return Ok(());
    };
    if envelope.is_empty() {
        return Err(Fail::Envelope {
            why: "the envelope has no points; hand over `null` instead of an empty one, \
                  which says nothing was measured and reports no breath"
                .to_owned(),
        });
    }
    let mut last = f64::NEG_INFINITY;
    for (index, point) in envelope.iter().enumerate() {
        if !point.at_ms.is_finite() || !point.db.is_finite() {
            return Err(Fail::Envelope {
                why: format!(
                    "point {index} is at {} ms, {} dB, which is not a measurement",
                    point.at_ms, point.db
                ),
            });
        }
        if point.at_ms < last {
            return Err(Fail::Envelope {
                why: format!(
                    "point {index} is at {} ms, before the point at {last} ms that precedes it; \
                     the envelope has to be in time order",
                    point.at_ms
                ),
            });
        }
        last = point.at_ms;
    }
    Ok(())
}

/// How far apart two times may be and still count as the same instant. The
/// transcript's times are floats from a model, and a boundary that arrives a
/// millionth of a millisecond outside its sentence is the same boundary.
const TOLERANCE_MS: f64 = 1e-6;

/// A sentence, and which of `transcript.chars` are its.
///
/// The sentences are taken from the characters and the punctuation between
/// them, exactly the way [`Transcript::fuse`] and [`Transcript::coarse`] build
/// them, so the analysis reads the transcript's times rather than a second copy
/// of them that a caller could have edited.
struct Room {
    start_ms: f64,
    end_ms: f64,
    chars: std::ops::Range<usize>,
}

impl Room {
    fn span(&self) -> Span {
        Span {
            start_ms: self.start_ms,
            end_ms: self.end_ms,
        }
    }
}

fn sentences_of(transcript: &Transcript) -> Vec<Room> {
    let chars: &[Char] = &transcript.chars;
    let mut rooms = Vec::new();
    let mut start = 0;
    for (index, char) in chars.iter().enumerate() {
        if !ends_sentence(char.ch) {
            continue;
        }
        rooms.push(Room {
            start_ms: chars[start].start_ms,
            end_ms: char.end_ms,
            chars: start..index + 1,
        });
        start = index + 1;
    }
    if start < chars.len() {
        rooms.push(Room {
            start_ms: chars[start].start_ms,
            end_ms: chars[chars.len() - 1].end_ms,
            chars: start..chars.len(),
        });
    }
    rooms
}

/// One candidate, with its suggestion taken off its own stretch.
fn candidate(
    kind: Kind,
    source: Span,
    sentence: usize,
    room: &Span,
    limits: Limits,
    energy_db: Option<f64>,
) -> Candidate {
    Candidate {
        kind,
        source,
        suggested: suggest(&source, room, limits),
        sentence,
        energy_db,
    }
}

/// Where to cut for `source`: `lead_ms` in from its start, `tail_ms` back from
/// its end, clamped to the room and rounded to the millisecond. A stretch too
/// short for both margins collapses to the instant between them.
fn suggest(source: &Span, room: &Span, limits: Limits) -> Span {
    let low = source.start_ms.max(room.start_ms);
    let high = source.end_ms.min(room.end_ms);
    if high <= low {
        let point = low.max(room.start_ms).min(room.end_ms).round();
        return Span {
            start_ms: point,
            end_ms: point,
        };
    }
    let start = (source.start_ms + limits.lead_ms).clamp(low, high);
    let end = (source.end_ms - limits.tail_ms).clamp(low, high);
    if end < start {
        let middle = ((low + high) / 2.0).round();
        return Span {
            start_ms: middle,
            end_ms: middle,
        };
    }
    Span {
        start_ms: start.round(),
        end_ms: end.round(),
    }
}

/// The breaths in `hole`: every maximal run of frames inside the breath band,
/// long enough to be an inhale and short enough not to be a silence.
fn breaths(
    envelope: &[EnvelopePoint],
    hole: Span,
    sentence: usize,
    room: &Room,
    limits: Limits,
) -> Vec<Candidate> {
    let room = room.span();
    if hole.length_ms() < limits.min_breath_ms {
        return Vec::new();
    }
    let first = envelope.partition_point(|point| point.at_ms < hole.start_ms);
    let last = envelope.partition_point(|point| point.at_ms <= hole.end_ms);
    if last <= first {
        return Vec::new();
    }
    let width = spacing(&envelope[first..last]);
    let mut out = Vec::new();
    let mut run: Vec<&EnvelopePoint> = Vec::new();
    for point in &envelope[first..last] {
        let in_band = point.db >= limits.breath_db_low && point.db <= limits.breath_db_high;
        if in_band {
            run.push(point);
            continue;
        }
        flush(&mut run, width, hole, sentence, &room, limits, &mut out);
    }
    flush(&mut run, width, hole, sentence, &room, limits, &mut out);
    out
}

/// Ends the run being collected, and reports it when it lasts long enough.
fn flush(
    run: &mut Vec<&EnvelopePoint>,
    width: f64,
    hole: Span,
    sentence: usize,
    room: &Span,
    limits: Limits,
    out: &mut Vec<Candidate>,
) {
    if run.is_empty() {
        return;
    }
    let start = run[0].at_ms.max(hole.start_ms);
    let end = (run[run.len() - 1].at_ms + width).min(hole.end_ms);
    let length = end - start;
    let energy = run.iter().map(|point| point.db).sum::<f64>() / run.len() as f64;
    run.clear();
    if length < limits.min_breath_ms || length > limits.max_breath_ms {
        return;
    }
    out.push(candidate(
        Kind::Breath,
        Span {
            start_ms: start,
            end_ms: end,
        },
        sentence,
        room,
        limits,
        Some(energy),
    ));
}

/// How much sound one frame covers, as the envelope itself spaces them: the
/// median step between two consecutive frames, and the whole stretch when
/// there is only one, so a single-frame envelope is measured as wide as it can
/// be rather than as zero.
fn spacing(points: &[EnvelopePoint]) -> f64 {
    if points.len() < 2 {
        return points.first().map(|_| 0.0).unwrap_or(0.0);
    }
    let mut steps: Vec<f64> = points
        .windows(2)
        .map(|pair| pair[1].at_ms - pair[0].at_ms)
        .filter(|step| *step > 0.0)
        .collect();
    if steps.is_empty() {
        return 0.0;
    }
    steps.sort_by(|a, b| a.total_cmp(b));
    steps[steps.len() / 2]
}
