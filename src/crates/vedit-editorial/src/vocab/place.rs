// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Where a cue's words sit in the transcript.
//!
//! A suggestion is found in the transcript - characters 12 to 13 of what was
//! heard - and what a person applies is a cue: "the subtitle at 4.2 s, its
//! characters 7 and 8". The two are not the same place, and the bridge between
//! them is the cue's own text. A cue placed from what was heard says the
//! transcript's words, so its characters are found in the transcript by
//! matching them, and the run that holds the suggestion is where the
//! suggestion sits in the cue.
//!
//! Nothing is assumed. A cue whose words are not in the transcript at all - one
//! typed by hand, one made from a script - has no place for a suggestion, and
//! one whose words are in the transcript more than once is reported as
//! ambiguous rather than given the first: a rewrite aimed at the wrong
//! occurrence is exactly the kind of silent change this crate exists not to
//! make.

use concat_doc::model::ItemId;
use vedit_speech::Transcript;

use crate::snapshot::Clip;

/// A suggestion's place in a cue.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Placed {
    /// The cue.
    pub item: ItemId,
    /// Which of its characters, counting from zero, whitespace included - the
    /// cue's text as it is written, which is what a command replaces.
    pub from: usize,
    /// One past the last of them.
    pub to: usize,
    /// The cue says these words more than once in the transcript.
    pub ambiguous: bool,
    /// The cue's words are timed, so its text and its timings belong together.
    pub timed: bool,
}

/// Where `span` of the transcript is in `cue`'s text, when the cue says it.
///
/// The cue's characters without their whitespace are looked for as a run of
/// the transcript's; the runs that hold `span` whole are the places the cue
/// could be showing, and the span is mapped into the first of them. More than
/// one is [`Placed::ambiguous`].
pub(crate) fn place(cue: &Clip, transcript: &Transcript, span: (usize, usize)) -> Option<Placed> {
    let title = cue.title.as_ref()?;
    let said: Vec<char> = title
        .content
        .chars()
        .enumerate()
        .filter(|(_, ch)| !ch.is_whitespace())
        .map(|(_, ch)| ch)
        .collect();
    if said.is_empty() || said.len() > transcript.chars.len() {
        return None;
    }
    // Where each character of the cue's said text sits in the cue's own text:
    // the offsets a command is given count the spaces too.
    let origins: Vec<usize> = title
        .content
        .chars()
        .enumerate()
        .filter(|(_, ch)| !ch.is_whitespace())
        .map(|(at, _)| at)
        .collect();
    let heard: Vec<char> = transcript.chars.iter().map(|at| at.ch).collect();
    let holding: Vec<usize> = (0..=heard.len() - said.len())
        .filter(|start| heard[*start..start + said.len()] == said[..])
        .filter(|start| *start <= span.0 && span.1 <= start + said.len())
        .collect();
    let start = *holding.first()?;
    Some(Placed {
        item: cue.item,
        from: origins[span.0 - start],
        to: origins[span.1 - 1 - start] + 1,
        ambiguous: holding.len() > 1,
        timed: !title.words.is_empty(),
    })
}
