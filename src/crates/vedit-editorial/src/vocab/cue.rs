// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Rewriting a cue's words, and timing them again over the same speech.
//!
//! A word list changes characters, not the voice: the syllables the cue sits
//! over are the ones that were said, so a corrected subtitle has to keep every
//! word it had where it had it, and only the words whose characters changed
//! move - and they move inside the time the wrong word was heard for.
//!
//! # How the times are kept
//!
//! The cue's own [`TimedWord`]s are spread over the characters they cover
//! (evenly, which is what a word is: its characters are said in equal parts).
//! A replacement takes the interval its characters had and divides it among the
//! characters that replace them, so
//!
//! - a substitution of the same length - `在` for `再`, the case the word list
//!   exists for - keeps every character exactly where it was, and the words
//!   after it do not move at all;
//! - a replacement that adds or removes a character stretches or squeezes the
//!   interval of the characters it replaced, and nothing outside it moves.
//!
//! A cue whose words were never timed - a title typed in, a caption from a
//! script - is left with no timings at all: inventing them here would be a
//! guess, and the document already knows what to do with a title whose words
//! are not timed.
//!
//! # The runs
//!
//! A title's [`runs`](concat_doc::model::Title::runs) style character ranges.
//! A replacement that changes the number of characters moves every range after
//! it, and this module does not try to work out which run a new character
//! belongs to: the runs are cleared, which is what the cut does when its own
//! retiming changes a cue's length. A replacement of the same length leaves
//! them where they are.

use concat_doc::model::{TimedWord, Title, word_spans};

/// What a rewrite made of a cue.
pub(crate) struct Rewritten {
    /// The title with its new words, timed over the same speech.
    pub title: Title,
    /// How many of the cue's characters the replacements covered.
    pub replaced: usize,
}

/// `title` with each `(from, to, now)` replaced, its words timed again.
///
/// The edits count the cue's characters from zero, whitespace included, and do
/// not overlap; the caller has checked both, because a rewrite that quietly
/// dropped one of two overlapping edits would be a rewrite nobody asked for.
pub(crate) fn rewrite(title: &Title, edits: &[(usize, usize, String)]) -> Rewritten {
    let old: Vec<char> = title.content.chars().collect();
    let slots = slots_of(title, old.len());
    let mut characters: Vec<(char, f64, f64, usize)> = old
        .iter()
        .enumerate()
        .map(|(at, ch)| (*ch, slots[at].0, slots[at].1, at))
        .collect();
    let mut ordered: Vec<(usize, usize, String)> = edits.to_vec();
    // From the last edit to the first, so an edit before this one still names
    // the characters it was given.
    ordered.sort_by_key(|edit| std::cmp::Reverse(edit.0));
    let mut replaced = 0;
    for (from, to, now) in ordered {
        let (start, end) = (slots[from].0, slots[to - 1].1);
        let made: Vec<char> = now.chars().collect();
        let parts = made.len().max(1) as f64;
        let width = (end - start).max(0.0);
        let into: Vec<(char, f64, f64, usize)> = made
            .iter()
            .enumerate()
            .map(|(index, ch)| {
                let at = index as f64;
                (
                    *ch,
                    start + width * at / parts,
                    start + width * (at + 1.0) / parts,
                    from,
                )
            })
            .collect();
        replaced += to - from;
        characters.splice(from..to, into);
    }
    let text: String = characters.iter().map(|(ch, ..)| *ch).collect();
    let words = if title.words.is_empty() {
        Vec::new()
    } else {
        words_of(&text, &characters, title)
    };
    let mut title = title.clone();
    if text.chars().count() != old.len() {
        title.runs.clear();
    }
    title.content = text;
    title.words = words;
    Rewritten { title, replaced }
}

/// When each of the cue's characters is said, spread evenly through the word
/// that covers it.
///
/// A character no word covers - the punctuation of a cue whose words are timed
/// around it - sits where the character before it ended, the same rule the cut
/// retimes a cue's punctuation by.
fn slots_of(title: &Title, count: usize) -> Vec<(f64, f64)> {
    let mut slots = vec![(0.0, 0.0); count];
    let mut timed = vec![false; count];
    for word in &title.words {
        let from = word.from as usize;
        let to = (word.to as usize).min(count);
        if from >= to || from >= count {
            continue;
        }
        let width = (word.end - word.start).max(0.0);
        let parts = (to - from) as f64;
        for at in 0..(to - from) {
            let index = at as f64;
            slots[from + at] = (
                word.start + width * index / parts,
                word.start + width * (index + 1.0) / parts,
            );
            timed[from + at] = true;
        }
    }
    let mut previous = 0.0;
    for (slot, known) in slots.iter_mut().zip(&timed) {
        if *known {
            previous = slot.1;
        } else {
            *slot = (previous, previous);
        }
    }
    slots
}

/// The words of `text`, each timed from the first of its characters to the
/// last.
fn words_of(text: &str, characters: &[(char, f64, f64, usize)], title: &Title) -> Vec<TimedWord> {
    let mut words = Vec::new();
    for (_word, from, to) in word_spans(text) {
        let from = from as usize;
        let to = (to as usize).min(characters.len());
        let Some(inside) = characters.get(from..to).filter(|inside| !inside.is_empty()) else {
            continue;
        };
        let start = inside
            .iter()
            .map(|(_, at, ..)| *at)
            .fold(f64::MAX, f64::min);
        let end = inside
            .iter()
            .map(|(_, _, at, _)| *at)
            .fold(f64::MIN, f64::max);
        // A keyword keeps the word it was on: it is looked for by the place of
        // the first character's original in the text the cue had.
        let origin = inside[0].3;
        let keyword = title
            .words
            .iter()
            .any(|word| word.from as usize <= origin && origin < word.to as usize && word.keyword);
        words.push(TimedWord {
            start: if start.is_finite() { start } else { 0.0 },
            end: if end.is_finite() {
                end.max(start)
            } else {
                start
            },
            from: from as u32,
            to: to as u32,
            keyword,
        });
    }
    words
}
