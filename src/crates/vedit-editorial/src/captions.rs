// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! What is left of a caption cue when a cut runs through it.
//!
//! A cue is a title whose words are timed, and a cut takes characters out of
//! it. Two things have to come out right: the characters that were cut are gone
//! from the cue's text, and the characters that stayed are timed where they are
//! now heard, which is earlier by everything taken out before them. That second
//! half is what keeps a subtitle over the speech it belongs to instead of over
//! the silence the cut closed up.
//!
//! The characters' times are the transcript's, when the cue's words are the
//! transcript's too - which is how a cue placed from what a clip said arrives
//! here - found by matching the cue's text against a run of the transcript's
//! characters and keeping the run that overlaps the cue's own span. A cue typed
//! by hand has no such run, and its characters are spread evenly through the
//! words it does have timed; that is a guess, and the only one this crate makes,
//! which is why it is made only where the measurement is not there.

use concat_doc::model::{TimedWord, Title, word_spans};
use concat_doc::time::{TICKS_PER_SECOND, Tick, TickDur};
use vedit_speech::Transcript;

use crate::snapshot::Clip;

/// One character of a cue, and when it is heard on the timeline.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Said {
    ch: char,
    start: Tick,
    end: Tick,
    /// Where it was in the cue's own text, for the keyword a word carried.
    origin: usize,
}

/// What a cut leaves of a cue.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Left {
    /// The cue's text with the cut characters gone, whitespace tidied.
    pub text: String,
    /// Its words, timed again over what is left.
    pub words: Vec<TimedWord>,
    /// How many characters were taken out of it.
    pub removed: usize,
}

impl Left {
    /// Whether the cue has nothing left to say.
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty()
    }
}

/// What a cut leaves of `cue`, whose timeline is cut at `cuts`.
///
/// `cuts` are timeline ticks, in time order and not touching; `anchor` is where
/// the transcript's clock zero sits on the timeline.
pub(crate) fn left_of(
    cue: &Clip,
    title: &Title,
    transcript: &Transcript,
    anchor: Tick,
    cuts: &[(Tick, Tick)],
) -> Left {
    let said = said(cue, title, transcript, anchor);
    // A character with no time of its own - the punctuation after one - goes
    // when the character it punctuates goes: the instant after the cut's start,
    // up to and including its end. The same rule the summary's own text is read
    // with, so what a cue loses and what the cut says it took agree.
    let removed = |char: &Said| {
        cuts.iter().any(|(lo, hi)| {
            if char.start == char.end {
                *lo < char.start && char.start <= *hi
            } else {
                *lo < char.end && char.start < *hi
            }
        })
    };
    let kept: Vec<Said> = said.iter().copied().filter(|char| !removed(char)).collect();
    let taken = said.len() - kept.len();
    let zero = cue.zero();
    // What was taken out before an instant: the sum of the parts of each cut
    // that lie before it, so an instant inside a cut is measured to the cut's
    // start rather than past its end.
    let before = |t: Tick| -> Tick {
        let total: i64 = cuts
            .iter()
            .map(|(lo, hi)| {
                let end = t.min(*hi);
                (end.get() - lo.get()).max(0)
            })
            .sum();
        Tick::new(total)
    };
    let new_zero = zero - (before(cue.start) - Tick::ZERO);
    let mut chars: Vec<(char, Tick, Tick, usize)> = Vec::with_capacity(kept.len());
    for char in &kept {
        let start = char.start - (before(char.start) - Tick::ZERO);
        let end = char.end - (before(char.end) - Tick::ZERO);
        let end = end.max(start);
        if char.ch.is_whitespace() {
            // A space takes no time: it sits where the character before it
            // ended, and one is enough where several were.
            if chars.is_empty() || chars.last().is_some_and(|(last, ..)| last.is_whitespace()) {
                continue;
            }
            let at = chars.last().map_or(start, |(_, _, end, _)| *end);
            chars.push((char.ch, at, at, char.origin));
            continue;
        }
        chars.push((char.ch, start, end, char.origin));
    }
    while chars.last().is_some_and(|(last, ..)| last.is_whitespace()) {
        chars.pop();
    }
    let text: String = chars.iter().map(|(ch, ..)| *ch).collect();
    let words = timed_words(&text, &chars, title, new_zero);
    Left {
        text,
        words,
        removed: taken,
    }
}

/// The words of `text`, each timed from the first of its characters to the last.
fn timed_words(
    text: &str,
    chars: &[(char, Tick, Tick, usize)],
    title: &Title,
    zero: Tick,
) -> Vec<TimedWord> {
    let mut out = Vec::new();
    for (_word, from, to) in word_spans(text) {
        let inside = &chars[from as usize..(to as usize).min(chars.len())];
        let Some(first) = inside.first() else {
            continue;
        };
        let start = inside
            .iter()
            .map(|(_, start, ..)| *start)
            .min()
            .unwrap_or(first.1);
        let end = inside
            .iter()
            .map(|(_, _, end, _)| *end)
            .max()
            .unwrap_or(start);
        let start = seconds(start - zero);
        let end = seconds(end - zero).max(start);
        // A keyword keeps its word: it is looked for by the first character's
        // place in the text the cue had.
        let keyword = title
            .words
            .iter()
            .find(|word| word.from as usize <= first.3 && first.3 < word.to as usize)
            .is_some_and(|word| word.keyword);
        out.push(TimedWord {
            start,
            end,
            from,
            to,
            keyword,
        });
    }
    out
}

/// A tick distance as the seconds a `TimedWord` is timed in; not below zero.
fn seconds(ticks: TickDur) -> f64 {
    (ticks.get() as f64 / TICKS_PER_SECOND as f64).max(0.0)
}

/// Every character of `title.content` with the tick it is heard at.
fn said(cue: &Clip, title: &Title, transcript: &Transcript, anchor: Tick) -> Vec<Said> {
    match matched(cue, title, transcript, anchor) {
        Some(said) => said,
        None => spread(cue, title),
    }
}

/// The cue's characters with the transcript's own times, when their words are
/// the transcript's words.
///
/// The cue's characters without the spaces are looked for as a run of the
/// transcript's, and only a run that overlaps the cue's own span on the timeline
/// is taken: a cue placed from what a clip said finds itself exactly, and a run
/// that does not touch the cue is another place that happens to say the same
/// words - sixty seconds away, say - which is not where this cue's characters
/// are heard. A cue whose text appears nowhere over itself is one typed by hand
/// (`None`), and its characters are spread over its own words instead. Of the
/// runs that do overlap it, the one it shares the most of itself with is the one
/// it was made from, and of two that share as much - a cue over a phrase said
/// twice in it - the nearer by their middles.
fn matched(cue: &Clip, title: &Title, transcript: &Transcript, anchor: Tick) -> Option<Vec<Said>> {
    let needle: Vec<char> = title
        .content
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    if needle.is_empty() || needle.len() > transcript.chars.len() {
        return None;
    }
    let hay: Vec<char> = transcript.chars.iter().map(|char| char.ch).collect();
    let mine = (cue.start.get(), cue.end().get());
    let mut best: Option<(i64, f64, usize)> = None;
    for start in 0..=hay.len() - needle.len() {
        if hay[start..start + needle.len()] != needle[..] {
            continue;
        }
        let first = &transcript.chars[start];
        let last = &transcript.chars[start + needle.len() - 1];
        let (Some(from), Some(to)) = (
            Tick::from_display_seconds(first.start_ms / 1000.0),
            Tick::from_display_seconds(last.end_ms / 1000.0),
        ) else {
            continue;
        };
        let theirs = (from.get() + anchor.get(), to.get() + anchor.get());
        // How much of the cue this run covers: nothing at all is another place.
        let overlap = mine.1.min(theirs.1) - mine.0.max(theirs.0);
        if overlap <= 0 {
            continue;
        }
        // How far the run is from the cue's own span, as the distance between
        // their middles: of two runs that cover as much of the cue as each
        // other, the nearer is the one the cue was made from.
        let off = (((mine.0 + mine.1) - (theirs.0 + theirs.1)) as f64 / 2.0).abs();
        let better = match best {
            None => true,
            Some((reach, before, _)) => overlap > reach || (overlap == reach && off < before),
        };
        if better {
            best = Some((overlap, off, start));
        }
    }
    let (_, _, start) = best?;
    let mut said = Vec::with_capacity(title.content.chars().count());
    let mut next = start;
    let mut last_end = anchor;
    for (origin, ch) in title.content.chars().enumerate() {
        if ch.is_whitespace() {
            said.push(Said {
                ch,
                start: last_end,
                end: last_end,
                origin,
            });
            continue;
        }
        let char = &transcript.chars[next];
        next += 1;
        let (Some(from), Some(to)) = (
            Tick::from_display_seconds(char.start_ms / 1000.0),
            Tick::from_display_seconds(char.end_ms / 1000.0),
        ) else {
            return None;
        };
        let (from, to) = (
            Tick::new(anchor.get() + from.get()),
            Tick::new(anchor.get() + to.get()),
        );
        last_end = to;
        said.push(Said {
            ch,
            start: from,
            end: to.max(from),
            origin,
        });
    }
    Some(said)
}

/// The cue's characters spread evenly through the words it has timed, for a cue
/// that was not placed from a transcript.
fn spread(cue: &Clip, title: &Title) -> Vec<Said> {
    let zero = cue.zero();
    let spans = word_spans(&title.content);
    let count = title.content.chars().count();
    let mut said = vec![
        Said {
            ch: ' ',
            start: zero,
            end: zero,
            origin: 0,
        };
        count
    ];
    for (origin, ch) in title.content.chars().enumerate() {
        said[origin] = Said {
            ch,
            start: zero,
            end: zero,
            origin,
        };
    }
    for (_word, from, to) in &spans {
        let timed = title.words.iter().find(|word| word.from == *from);
        let Some(timed) = timed else {
            continue;
        };
        let (Some(start), Some(end)) = (
            Tick::from_display_seconds(timed.start),
            Tick::from_display_seconds(timed.end),
        ) else {
            continue;
        };
        let start_at = Tick::new(zero.get() + start.get());
        let end_at = Tick::new(zero.get() + end.get()).max(start_at);
        let width = (end_at.get() - start_at.get()) as f64;
        let chars = (*to - *from).max(1) as f64;
        for index in *from..*to {
            let at = start_at.get() + (width * f64::from(index - *from) / chars) as i64;
            let next = start_at.get() + (width * f64::from(index - *from + 1) / chars) as i64;
            if let Some(slot) = said.get_mut(index as usize) {
                slot.start = Tick::new(at);
                slot.end = Tick::new(next.max(at));
            }
        }
    }
    // Characters no word covers are said at no time of their own: they sit
    // where the character before them ended.
    let mut previous = zero;
    for slot in &mut said {
        if slot.ch.is_whitespace() || (slot.start == zero && slot.end == zero) {
            slot.start = previous;
            slot.end = previous;
        }
        if slot.end > previous {
            previous = slot.end;
        }
    }
    said
}
