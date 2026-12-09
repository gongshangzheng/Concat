// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The word list: the terms this project spells one way, held against what the
//! transcriber wrote.
//!
//! A character-timed transcript is a machine's reading of a voice, and it is
//! wrong in the same places again and again: a homophone for the word that was
//! meant (`在` for `再`), a name heard as the word it sounds like, an acronym
//! typed in the wrong case. A person fixes those by hand, cue by cue, which is
//! the one part of reviewing a read-aloud that a list of terms can do better -
//! the project knows how it spells its own names, and the transcriber does not.
//!
//! Two halves, and they are separate on purpose.
//!
//! [`suggest`] reads a [`Vocabulary`] and a [`Transcript`] and hands back one
//! [`Suggestion`] for each place the list thinks is wrong: where it is in the
//! transcript, when it was said, what is written there now and what the list
//! would write instead, how sure the list is and why, and which cue says it.
//! **It produces no command, opens no document and writes nothing**: a
//! suggestion is something a person looks at, not an edit that has happened.
//!
//! [`apply`] takes the suggestions a person picked - indices into what
//! [`suggest`] handed back - and turns them into one [`Plan`]: one
//! [`UpdateClip`] per cue whose words change, all of them inside one
//! [`Batch`], which `commands::run` makes as one transaction and
//! [`History`] records as one step. So a proofread is one undo, and what the
//! undo gives back is the subtitles: nothing else in the project was touched to
//! begin with, and the transcript in particular is read and given back byte for
//! byte.
//!
//! [`History`]: concat_doc::History
//!
//! # What a word list is
//!
//! A [`Vocabulary`] is a list of [`Term`]s, each a spelling that goes into the
//! subtitles and the spellings the transcriber writes instead:
//!
//! ```text
//! # One term to a line: the spelling that is right, then an `=` and the
//! # spellings it is heard as, comma by comma. A `#` begins a comment and a
//! # blank line is nothing. `| case` makes the term case-sensitive.
//!
//! 再=在
//! 转场=转厂,转场,
//! 口播剪辑=口拨剪辑,口播剪接
//! AI=ai,Ai | case
//! ```
//!
//! The last two lines are the two shapes worth knowing. A term that is a
//! phrase is matched as a phrase, character for character, and not as its
//! characters apart - a variant of one character inside a longer one is how a
//! list says "this word, not that one". The word before a `|` is the term and
//! the word after it is what the term is matched by: `case` means the case of
//! the letters is part of the word, which is what an acronym written `AI` needs
//! and what no Chinese term needs.
//!
//! Reading a list never panics and never guesses. A line that is not a term is
//! refused with its own number ([`Fail::BadTerm`]), and so is a line that
//! spells a word the list already spells ([`Fail::DuplicateTerm`]): one
//! spelling is one term, since two terms for the same word would each offer to
//! rewrite it and nothing would say which is meant. An empty text is an empty
//! list - a project that has not written one yet - and suggests nothing.
//!
//! # How sure the list is
//!
//! A word list is not an authority, and a suggestion that pretends to be one
//! gets applied to the wrong place. Every [`Suggestion`] therefore carries a
//! `confidence` between zero and one, computed from what the difference between
//! the two spellings *is*:
//!
//! | the difference | confidence | why |
//! |---|---|---|
//! | the same glyphs, wide and narrow | 0.95 | an input method, not a word: nothing about the speech is guessed |
//! | the same letters, another case | 0.90 | a keyboard, not a word |
//! | two characters or more | 0.85 | two syllables in the same place is not a coincidence |
//! | a different number of characters | 0.60 | the replacement moves the cue's own timings, so it is a rewrite and not a correction |
//! | one character | 0.35 | one syllable has a dozen homophones; the list cannot decide `在` from `再` on its own |
//!
//! The order of the rows is the order they are decided in, and the third is the
//! ordinary case: a term of two characters or more that the transcript spells
//! exactly as the list says it is misheard is the reason a word list exists. The
//! last row is the honest one: a single character is a single syllable, and `在`
//! is a perfectly good preposition. Nothing here pretends to know which reading
//! a sentence means - so a one-character hit is offered, marked at 0.35, and
//! left for a person.
//!
//! [`MIN_CONFIDENCE`] is where this crate draws its own line, and
//! [`preselected`] is what a caller uses to tick the boxes: a suggestion is
//! preselected when the list did not mark it ([`Suggestion::conflict`]) and its
//! confidence is at least that. A caller with a different line in mind filters
//! on the number itself; nothing else about a suggestion depends on it.
//!
//! # The conflicts, which are marked and never applied
//!
//! Four things make a suggestion one for a person and not for a batch, and each
//! is written into `conflict` and left unselected by [`preselected`]:
//!
//! 1. **Two suggestions over the same characters.** A rewrite of characters
//!    12 to 13 is not two rewrites of them, and nothing here decides which of
//!    the two the sentence needs.
//! 2. **The same characters matched by two terms.** `在` can be a mis-hearing
//!    of `再` and of `载`, and a list that holds both does not know which.
//! 3. **A replacement that changes the length of a cue whose words are timed.**
//!    A cue's timings are over its characters; a character added or removed
//!    moves every word after it, and the timing the reviewer sees would no
//!    longer line up with the words. That is a cue to re-time, not to patch.
//! 4. **A cue that says the words more than once, or a place no cue says at
//!    all.** A rewrite aimed at the wrong occurrence, or at words no subtitle
//!    shows, is not a rewrite anybody asked for.
//!
//! [`apply`] refuses a marked suggestion by name ([`Fail::Conflicted`]) even
//! when a caller passes its index: the mark is what the batch must not step
//! over.
//!
//! # What `apply` touches, and what it does not
//!
//! One [`UpdateClip`] per cue, with `title` as its only patch field: the words,
//! their timings spread over the same speech (see [`cue`](self)), and the
//! cue's styling runs where the length did not change. Not the cue's start,
//! length or offset, not the media, the clips, the lanes, the linkage, and not
//! another cue's words - those would be a different edit, and this one is the
//! subtitles. The transcript is passed in by reference and read: what
//! [`Suggestion::was`] says the transcript has at [`Suggestion::heard`] is
//! checked against it ([`Fail::Stale`]), and a suggestion made against a
//! transcript that has since moved is refused rather than applied to whatever
//! is there now.
//!
//! # Why no new command
//!
//! [`Batch`](Command::Batch) with [`UpdateClip`](Command::UpdateClip) says
//! everything a proofread is, so nothing was added to the document - and here
//! that matters more than it does for a cut: a proofread is *only* a change to
//! the words, so a command that could also move a cue would be a command that
//! could do something nobody asked for.
//!
//! # A preview, and no more
//!
//! [`suggest`] looks every cue's text up in the transcript once, so a project
//! costs cues × characters per call. That is a preview's cost, run when a
//! person asks for one; nothing here caches, watches or runs on its own.
//!
//! ```
//! use vedit_editorial::vocab::{Vocabulary, suggest};
//! use vedit_speech::{Char, Transcript};
//!
//! let chars = "现在处理画面"
//!     .chars()
//!     .zip(0..)
//!     .map(|(ch, i)| Char {
//!         ch,
//!         start_ms: f64::from(i) * 200.0,
//!         end_ms: f64::from(i + 1) * 200.0,
//!     })
//!     .collect();
//! let transcript = Transcript::from_chars(chars).expect("times in order");
//! let vocabulary = Vocabulary::parse("再=在").expect("one term to a line");
//! // No snapshot: a preview of the words, with no cue to name.
//! let found = suggest(&vocabulary, &transcript, None).expect("nothing to refuse");
//! assert_eq!(found.len(), 1);
//! assert_eq!((found[0].was.as_str(), found[0].now.as_str()), ("在", "再"));
//! assert_eq!(found[0].time, (200.0, 400.0));
//! // One character, so the list is sure of nothing: 0.35, left to a person.
//! assert!(found[0].confidence < vedit_editorial::vocab::MIN_CONFIDENCE);
//! ```

mod cue;
mod place;

use std::collections::BTreeMap;

use concat_doc::commands::{Command, ItemPatch};
use concat_doc::model::ItemId;
use concat_doc::time::{Tick, TickDur};
use vedit_speech::Transcript;

use crate::plan::{CaptionChange, Plan, Summary};
use crate::script::normal::comparable;
use crate::snapshot::{Clip, Snapshot};

/// One term of the list: how this project spells a word, and what the
/// transcriber writes instead.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Term {
    /// The spelling that goes into the subtitles.
    pub correct: String,
    /// The spellings the list treats as the same word, heard wrongly. One at
    /// least, none of them the correct spelling itself.
    pub variants: Vec<String>,
    /// Whether the case of the letters is part of the word - which is what an
    /// acronym written `AI` needs and what no Chinese term needs.
    pub case_sensitive: bool,
}

/// A project's word list, the same for every cue of the timeline.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Vocabulary {
    /// The terms, in the order the text read them: a [`Suggestion::term`] is
    /// an index into this.
    pub terms: Vec<Term>,
}

impl Vocabulary {
    /// A list from terms already in hand, checked the way the text is.
    ///
    /// `at` in a refusal counts the terms from one, the way a line of the text
    /// is counted.
    pub fn new(terms: Vec<Term>) -> Result<Self, Fail> {
        let mut correct: BTreeMap<&str, usize> = BTreeMap::new();
        for (index, term) in terms.iter().enumerate() {
            let at = index + 1;
            if let Err(why) = check(term) {
                return Err(Fail::BadTerm { at, why });
            }
            if let Some(first) = correct.insert(term.correct.as_str(), at) {
                return Err(Fail::DuplicateTerm {
                    at,
                    first,
                    correct: term.correct.clone(),
                });
            }
        }
        Ok(Self { terms })
    }

    /// The list a text holds: one term to a line, `#` for a comment, a blank
    /// line for nothing, and `correct=variant,variant` between them.
    ///
    /// A term written `… | case` is matched with the case of its letters, so
    /// `*AI=ai` is what keeps `ai` from being read as `AI` everywhere the
    /// letters happen to be lower case. Any other word after the `|` is
    /// [`Fail::BadTerm`], because a flag this build does not read is a term
    /// whose meaning a person thinks they have said and has not.
    pub fn parse(text: &str) -> Result<Self, Fail> {
        let mut terms: Vec<Term> = Vec::new();
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for (line, text) in text.lines().enumerate() {
            let at = line + 1;
            let text = text.trim();
            if text.is_empty() || text.starts_with('#') {
                continue;
            }
            let (head, flags) = match text.rsplit_once('|') {
                Some((head, flags)) => (head.trim(), Some(flags.trim())),
                None => (text, None),
            };
            let mut case_sensitive = false;
            for flag in flags.unwrap_or("").split(',').map(str::trim) {
                match flag {
                    "" => {}
                    "case" => case_sensitive = true,
                    _ => {
                        return Err(Fail::BadTerm {
                            at,
                            why: "the only flag a term takes is `case`, after a `|`",
                        });
                    }
                }
            }
            let Some((correct, variants)) = head.split_once('=') else {
                return Err(Fail::BadTerm {
                    at,
                    why: "a term is written `correct=variant,variant`, and this line has no `=`",
                });
            };
            if variants.trim().is_empty() {
                return Err(Fail::BadTerm {
                    at,
                    why: "a term has at least one variant after the `=`, and this line has none",
                });
            }
            let variants: Vec<String> = variants
                .split(',')
                .map(str::trim)
                .map(String::from)
                .collect();
            let term = Term {
                correct: correct.trim().to_string(),
                variants,
                case_sensitive,
            };
            if let Err(why) = check(&term) {
                return Err(Fail::BadTerm { at, why });
            }
            if let Some(first) = seen.insert(term.correct.clone(), at) {
                return Err(Fail::DuplicateTerm {
                    at,
                    first,
                    correct: term.correct,
                });
            }
            terms.push(term);
        }
        Ok(Self { terms })
    }

    /// How many terms it holds.
    pub fn len(&self) -> usize {
        self.terms.len()
    }

    /// Whether it holds none, which suggests nothing.
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }
}

/// The one check a term has to pass, whether it came from a line or from a
/// caller's own list.
fn check(term: &Term) -> Result<(), &'static str> {
    if term.correct.trim().is_empty() {
        return Err("the correct spelling is empty");
    }
    if term.correct.contains(',') {
        return Err(
            "the correct spelling holds a comma, which this format uses to separate variants",
        );
    }
    if term.variants.is_empty() {
        return Err("a term has at least one variant: there is nothing it would be read as");
    }
    for variant in &term.variants {
        if variant.trim().is_empty() {
            return Err("a variant is empty, which is what a stray comma leaves");
        }
        if variant == &term.correct {
            return Err(
                "a variant is the correct spelling itself, which would ask to rewrite the word to itself",
            );
        }
    }
    let mut seen: Vec<&String> = term.variants.iter().collect();
    seen.sort();
    let before = seen.len();
    seen.dedup();
    if seen.len() != before {
        return Err("the same variant is listed twice");
    }
    Ok(())
}

/// Where a suggestion's words are in a cue.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct At {
    /// The cue.
    pub item: ItemId,
    /// Which of its characters, counting from zero, whitespace included.
    pub from: usize,
    /// One past the last of them.
    pub to: usize,
}

/// One place the list thinks the transcript is wrong.
///
/// Everything a person needs in order to decide, and nothing that has happened:
/// no command was made, and nothing in the document has changed.
#[derive(Clone, PartialEq, Debug)]
pub struct Suggestion {
    /// Which term of the list this is, counting from zero.
    pub term: usize,
    /// The characters of [`Transcript::chars`] that were heard wrongly.
    pub heard: (usize, usize),
    /// When they were said, in milliseconds from the start of the clip.
    pub time: (f64, f64),
    /// What the transcript says there now.
    pub was: String,
    /// What the list would write instead.
    pub now: String,
    /// The cue that says them, and which of its characters, when the
    /// suggestion was made against a snapshot and a cue says them.
    pub cue: Option<At>,
    /// How sure the list is, from zero to one: see the module's table.
    pub confidence: f64,
    /// Why this one is for a person and not for a batch; `None` is the
    /// ordinary case.
    pub conflict: Option<String>,
    /// One line, for a person: what is wrong and why the list thinks so.
    pub why: String,
}

impl Suggestion {
    /// Whether the list marked this one as needing a person.
    pub fn is_conflicted(&self) -> bool {
        self.conflict.is_some()
    }

    /// Whether this crate would tick its box: unmarked, and sure enough.
    pub fn is_preselected(&self) -> bool {
        self.conflict.is_none() && self.confidence >= MIN_CONFIDENCE
    }
}

/// The confidence below which this crate does not tick a suggestion's box.
///
/// Not a threshold anything about a suggestion depends on: a caller with a
/// different one filters on [`Suggestion::confidence`] itself.
pub const MIN_CONFIDENCE: f64 = 0.6;

/// The suggestions this crate would tick, by index, which is what a caller
/// that wants the ordinary case passes to [`apply`] as `selected`.
pub fn preselected(suggestions: &[Suggestion]) -> Vec<usize> {
    suggestions
        .iter()
        .enumerate()
        .filter(|(_, suggestion)| suggestion.is_preselected())
        .map(|(index, _)| index)
        .collect()
}

/// Why a word list was not accepted, or a suggestion was not applied. Nothing
/// is made when one of these is returned.
#[derive(Debug, thiserror::Error)]
pub enum Fail {
    /// A line of the text, or a term of a list, that is not a term.
    #[error("term {at} of the word list is not one: {why}")]
    BadTerm {
        /// Which term, counting from one: the line of the text.
        at: usize,
        /// What is wrong with it.
        why: &'static str,
    },
    /// The same spelling, twice.
    #[error(
        "term {at} spells `{correct}` again, and term {first} already spells it: one spelling is \
         one term, since two of them would each offer to rewrite the same word"
    )]
    DuplicateTerm {
        /// Which term repeated it, counting from one.
        at: usize,
        /// Which term had it first.
        first: usize,
        /// The spelling they share.
        correct: String,
    },
    /// Nothing to apply.
    #[error("nothing was selected: applying no suggestion asks for no change")]
    NothingSelected,
    /// An index past the end of the suggestions handed in.
    #[error(
        "suggestion {index} of the {suggestions} offered is not one of them, counting from zero"
    )]
    NoSuchSuggestion {
        /// The index asked for.
        index: usize,
        /// How many there were.
        suggestions: usize,
    },
    /// The same suggestion, twice.
    #[error(
        "suggestion {index} is selected twice, and rewriting the same characters twice is not one \
         edit"
    )]
    SelectedTwice {
        /// The index that repeats.
        index: usize,
    },
    /// A suggestion the list itself marked.
    #[error(
        "suggestion {index} is marked - {why} - and a marked one is never applied by machine: \
         settle the conflict, or edit the cue by hand"
    )]
    Conflicted {
        /// The index asked for.
        index: usize,
        /// What the list said about it.
        why: String,
    },
    /// A suggestion naming a term the list does not have.
    #[error("suggestion {index} names term {term}, and this word list holds {terms}")]
    NoSuchTerm {
        /// The index of the suggestion.
        index: usize,
        /// The term it named.
        term: usize,
        /// How many terms the list has.
        terms: usize,
    },
    /// A suggestion whose replacement is not what its term spells.
    #[error(
        "suggestion {index} would write `{now}`, and term {term} of this word list spells \
         `{correct}`: the suggestion was made against another list"
    )]
    NotThisTerm {
        /// The index of the suggestion.
        index: usize,
        /// The term it names.
        term: usize,
        /// What it would write.
        now: String,
        /// What the term spells.
        correct: String,
    },
    /// Words no cue says.
    #[error(
        "suggestion {index} is at characters {from} to {to} of the transcript, and no caption cue \
         says those words: make the suggestion against the snapshot to have its cue named, or \
         pick a place the subtitles cover"
    )]
    NoCue {
        /// The index of the suggestion.
        index: usize,
        /// Where it is in the transcript.
        from: usize,
        /// One past the last of them.
        to: usize,
    },
    /// A cue that is not a cue of the subtitles any more.
    #[error(
        "cue {item} is not a cue of the subtitles in this snapshot: was it deleted, or moved off \
         the caption lane, since the suggestion was made?"
    )]
    CueGone {
        /// The cue.
        item: ItemId,
    },
    /// A timeline with no subtitles at all.
    #[error(
        "timeline {sequence} has no caption lane: there are no subtitles to rewrite. Place the \
         captions first (placeCaptions), or pick a sequence that has them"
    )]
    NoCaptionLane {
        /// The sequence.
        sequence: concat_doc::model::SequenceId,
    },
    /// A transcript that no longer says what the suggestion was made for.
    #[error(
        "the transcript says `{heard}` at characters {from} to {to}, and suggestion {index} was \
         made for `{was}`: make the suggestions again against the transcript as it stands"
    )]
    Stale {
        /// The index of the suggestion.
        index: usize,
        /// Where it is in the transcript.
        from: usize,
        /// One past the last of them.
        to: usize,
        /// What the suggestion was made for.
        was: String,
        /// What is there now.
        heard: String,
    },
    /// A cue that no longer says what the suggestion was made for.
    #[error(
        "cue {item} says `{says}` where suggestion {index} was made for `{was}`: the cue has been \
         edited since, so make the suggestions again"
    )]
    StaleCue {
        /// The index of the suggestion.
        index: usize,
        /// The cue.
        item: ItemId,
        /// What the suggestion was made for.
        was: String,
        /// What the cue says there now.
        says: String,
    },
    /// Two selected suggestions over the same characters of one cue.
    #[error(
        "two selected suggestions cover the same characters of cue {item}: they would each \
         rewrite what the other left, so select one of them"
    )]
    Overlapping {
        /// The cue.
        item: ItemId,
    },
}

/// The suggestions a word list makes against a transcript.
///
/// `snapshot` is the timeline the transcript's cues are on, or `None` for a
/// preview of the words alone: with one, every suggestion that a cue says is
/// given that cue and the characters of it ([`Suggestion::cue`]), and the ones
/// no cue says are marked as such; without one, `cue` is `None` and nothing is
/// refused - which is what a caller that has not opened a document yet wants.
///
/// Only a hit the list would change something of is a suggestion: a variant
/// that folds to its term's own spelling - `AI=ai` heard as `AI`, for a term
/// that does not ask for its case - matches the characters that already say what
/// the list would write, and asking to write them again is nothing to do.
///
/// Nothing is refused today: a word list is checked once, in
/// [`Vocabulary::parse`], and a transcript is a transcript. The answer is a
/// `Result` because every other plan in this crate is one and the caller
/// writes `?` either way, and because a preview that could not be made would
/// have to say so rather than hand back an empty list.
pub fn suggest(
    vocabulary: &Vocabulary,
    transcript: &Transcript,
    snapshot: Option<&Snapshot>,
) -> Result<Vec<Suggestion>, Fail> {
    let heard: Vec<char> = transcript.chars.iter().map(|at| at.ch).collect();
    let mut hits: Vec<Hit> = Vec::new();
    for (term, entry) in vocabulary.terms.iter().enumerate() {
        for variant in &entry.variants {
            let needle: Vec<char> = variant
                .chars()
                .map(|ch| fold(ch, entry.case_sensitive))
                .collect();
            if needle.is_empty() || needle.len() > heard.len() {
                continue;
            }
            for start in 0..=heard.len() - needle.len() {
                let holds = (0..needle.len())
                    .all(|at| fold(heard[start + at], entry.case_sensitive) == needle[at]);
                if holds {
                    hits.push(Hit {
                        term,
                        from: start,
                        to: start + needle.len(),
                    });
                }
            }
        }
    }
    // A term whose two variants both match the same characters is one
    // suggestion, not two.
    hits.sort_by_key(|hit| (hit.from, hit.to, hit.term));
    hits.dedup_by_key(|hit| (hit.from, hit.to, hit.term));
    // A hit that is already what the list would write is no suggestion: a
    // variant that folds to its term's own spelling matches the spelling itself
    // wherever the case is not part of the word, and there is nothing there to
    // rewrite. Taken out before the conflicts are read, since a rewrite nobody
    // would make cannot be one a person has to choose between.
    hits.retain(|hit| {
        let was: String = heard[hit.from..hit.to].iter().collect();
        was != vocabulary.terms[hit.term].correct
    });
    let mut conflicts: Vec<Option<String>> = vec![None; hits.len()];
    for early in 0..hits.len() {
        for late in (early + 1)..hits.len() {
            if hits[late].from >= hits[early].to {
                break;
            }
            let (ours, theirs) = (hits[early], hits[late]);
            let why = if ours.from == theirs.from && ours.to == theirs.to {
                format!(
                    "the same characters are matched by term {} (`{}`) as well, and nothing here \
                     decides which of the two is meant",
                    theirs.term + 1,
                    vocabulary.terms[theirs.term].correct
                )
            } else {
                format!(
                    "its characters overlap the term {} hit over characters {} to {}, and a \
                     stretch of the transcript is rewritten once or not at all",
                    theirs.term + 1,
                    theirs.from,
                    theirs.to
                )
            };
            for at in [early, late] {
                conflicts[at].get_or_insert_with(|| why.clone());
            }
        }
    }

    let mut suggestions: Vec<Suggestion> = Vec::with_capacity(hits.len());
    for (index, hit) in hits.iter().enumerate() {
        let term = &vocabulary.terms[hit.term];
        let was: String = heard[hit.from..hit.to].iter().collect();
        let now = term.correct.clone();
        let (confidence, reason) = judge(&was, &now);
        let mut cue = None;
        let mut conflict = conflicts[index].clone();
        if let Some(snapshot) = snapshot {
            let found = cues_saying(snapshot, transcript, (hit.from, hit.to));
            match found.as_slice() {
                [] => {
                    conflict.get_or_insert_with(|| {
                        "no caption cue says these words, so there is no subtitle to rewrite here"
                            .to_string()
                    });
                }
                [first, rest @ ..] => {
                    cue = Some(first.at);
                    if first.ambiguous {
                        conflict.get_or_insert_with(|| {
                            "the cue says these words more than once, so which occurrence it shows \
                             is not decided here"
                                .to_string()
                        });
                    }
                    if !rest.is_empty() {
                        conflict.get_or_insert_with(|| {
                            format!(
                                "cues {} and {} both say these words, and nothing here says which \
                                 of them the words belong to",
                                first.at.item, rest[0].at.item
                            )
                        });
                    }
                    if first.timed && now.chars().count() != was.chars().count() {
                        conflict.get_or_insert_with(|| {
                            format!(
                                "{} characters for {} in a cue whose words are timed: every word \
                                 after the replacement would move, so the cue has to be re-timed \
                                 rather than patched",
                                was.chars().count(),
                                now.chars().count()
                            )
                        });
                    }
                }
            }
        }
        let why = format!(
            "`{was}` should be `{now}`: {reason}{}",
            match &conflict {
                Some(why) => format!(" - marked, {why}"),
                None => String::new(),
            }
        );
        suggestions.push(Suggestion {
            term: hit.term,
            heard: (hit.from, hit.to),
            time: (
                transcript.chars[hit.from].start_ms,
                transcript.chars[hit.to - 1].end_ms,
            ),
            was,
            now,
            cue,
            confidence,
            conflict,
            why,
        });
    }
    Ok(suggestions)
}

/// The suggestions a person picked, as one batch of caption updates.
///
/// `selected` counts the suggestions from zero, in whatever order the caller
/// has them; every index is checked by name and nothing is applied that the
/// list marked ([`Fail::Conflicted`]). The cues are updated in the order the
/// snapshot holds them, one [`UpdateClip`] each, and several suggestions on one
/// cue are one command and not two: a cue is one object, and two patches to it
/// are two undos where a person made one change.
///
/// The transcript is read, never written: what the suggestions say is there is
/// checked against it, so a transcript that has moved under them is
/// [`Fail::Stale`] and not a rewrite of whatever is there now.
pub fn apply(
    snapshot: &Snapshot,
    transcript: &Transcript,
    vocabulary: &Vocabulary,
    suggestions: &[Suggestion],
    selected: &[usize],
) -> Result<Plan, Fail> {
    if selected.is_empty() {
        return Err(Fail::NothingSelected);
    }
    let mut picked = selected.to_vec();
    picked.sort_unstable();
    for pair in picked.windows(2) {
        if pair[0] == pair[1] {
            return Err(Fail::SelectedTwice { index: pair[0] });
        }
    }
    let mut by_cue: BTreeMap<ItemId, Vec<usize>> = BTreeMap::new();
    for &index in &picked {
        let suggestion = suggestions.get(index).ok_or(Fail::NoSuchSuggestion {
            index,
            suggestions: suggestions.len(),
        })?;
        if let Some(why) = &suggestion.conflict {
            return Err(Fail::Conflicted {
                index,
                why: why.clone(),
            });
        }
        let Some(term) = vocabulary.terms.get(suggestion.term) else {
            return Err(Fail::NoSuchTerm {
                index,
                term: suggestion.term,
                terms: vocabulary.terms.len(),
            });
        };
        if suggestion.now != term.correct {
            return Err(Fail::NotThisTerm {
                index,
                term: suggestion.term,
                now: suggestion.now.clone(),
                correct: term.correct.clone(),
            });
        }
        let Some(at) = suggestion.cue else {
            return Err(Fail::NoCue {
                index,
                from: suggestion.heard.0,
                to: suggestion.heard.1,
            });
        };
        let said: String = transcript
            .chars
            .get(suggestion.heard.0..suggestion.heard.1)
            .map(|chars| chars.iter().map(|at| at.ch).collect())
            .unwrap_or_default();
        if said != suggestion.was {
            return Err(Fail::Stale {
                index,
                from: suggestion.heard.0,
                to: suggestion.heard.1,
                was: suggestion.was.clone(),
                heard: said,
            });
        }
        by_cue.entry(at.item).or_default().push(index);
    }
    if snapshot.caption_lanes().next().is_none() {
        return Err(Fail::NoCaptionLane {
            sequence: snapshot.sequence,
        });
    }
    // A cue the snapshot does not hold is refused before anything is made,
    // naming the one that went.
    let cues: Vec<&Clip> = snapshot
        .caption_lanes()
        .flat_map(|lane| lane.clips.iter())
        .collect();
    for &index in &picked {
        let at = suggestions[index].cue.expect("checked above");
        if !cues.iter().any(|clip| clip.item == at.item) {
            return Err(Fail::CueGone { item: at.item });
        }
    }
    let mut commands: Vec<Command> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut lines: Vec<String> = Vec::new();
    let mut captions: Vec<CaptionChange> = Vec::new();
    for clip in cues {
        let Some(indices) = by_cue.get(&clip.item) else {
            continue;
        };
        let changed = rewrite_cue(clip, indices, suggestions)?;
        lines.push(format!(
            "cue {} at {:.3}s now says `{}` where it said `{}`: {} of its characters rewritten",
            clip.item,
            clip.start.display_seconds(),
            changed.now,
            changed.was,
            changed.replaced
        ));
        notes.push(format!(
            "cue {} says `{}` where it said `{}`: {} suggestion(s) of the word list rewrote {} \
             of its characters, and its words are timed again over the same speech",
            clip.item,
            changed.now,
            changed.was,
            indices.len(),
            changed.replaced
        ));
        captions.push(CaptionChange {
            item: clip.item,
            was: changed.was,
            now: changed.now,
            removed: changed.replaced,
            start: clip.start,
            len: clip.len,
            gone: false,
        });
        commands.push(Command::UpdateClip {
            item: clip.item,
            patch: ItemPatch {
                title: Some(changed.title),
                ..ItemPatch::default()
            },
        });
    }
    let before = snapshot
        .lanes
        .iter()
        .filter_map(|lane| lane.clips.iter().map(Clip::end).max())
        .max()
        .unwrap_or(Tick::ZERO);
    Ok(Plan {
        commands,
        summary: Summary {
            anchor: snapshot.anchor,
            cuts: Vec::new(),
            removed: TickDur::new(0),
            before,
            after: before,
            lanes: Vec::new(),
            captions,
            lines,
            notes,
        },
    })
}

/// What one cue's command changes it to.
struct Rewrite {
    /// Its words after the rewrite.
    title: concat_doc::model::Title,
    /// What it said before.
    was: String,
    /// What it says now.
    now: String,
    /// How many of its characters the list rewrote.
    replaced: usize,
}

/// One cue's command, from the suggestions that fall inside it.
fn rewrite_cue(
    clip: &Clip,
    indices: &[usize],
    suggestions: &[Suggestion],
) -> Result<Rewrite, Fail> {
    let Some(title) = clip.title.clone() else {
        return Err(Fail::CueGone { item: clip.item });
    };
    let text: Vec<char> = title.content.chars().collect();
    let mut edits: Vec<(usize, usize, String)> = Vec::new();
    for &index in indices {
        let suggestion = &suggestions[index];
        let at = suggestion.cue.expect("checked before a cue is rewritten");
        let says: String = text
            .get(at.from..at.to)
            .map(|chars| chars.iter().collect())
            .unwrap_or_default();
        if says != suggestion.was {
            return Err(Fail::StaleCue {
                index,
                item: clip.item,
                was: suggestion.was.clone(),
                says,
            });
        }
        edits.push((at.from, at.to, suggestion.now.clone()));
    }
    edits.sort_by_key(|(from, ..)| *from);
    for pair in edits.windows(2) {
        if pair[1].0 < pair[0].1 {
            return Err(Fail::Overlapping { item: clip.item });
        }
    }
    let rewritten = cue::rewrite(&title, &edits);
    Ok(Rewrite {
        now: rewritten.title.content.clone(),
        title: rewritten.title,
        was: title.content,
        replaced: rewritten.replaced,
    })
}

/// How a cue that says `span` of the transcript was found, and the ones that
/// say it too.
struct Saying {
    at: At,
    ambiguous: bool,
    timed: bool,
}

/// Every cue that says the words at `span`, in the order the snapshot holds
/// them.
fn cues_saying(snapshot: &Snapshot, transcript: &Transcript, span: (usize, usize)) -> Vec<Saying> {
    let mut found = Vec::new();
    for lane in snapshot.caption_lanes() {
        for clip in &lane.clips {
            if let Some(placed) = place::place(clip, transcript, span) {
                found.push(Saying {
                    at: At {
                        item: placed.item,
                        from: placed.from,
                        to: placed.to,
                    },
                    ambiguous: placed.ambiguous,
                    timed: placed.timed,
                });
            }
        }
    }
    found
}

/// One place a variant of the list was found in the transcript.
#[derive(Clone, Copy)]
struct Hit {
    /// The term whose variant it is.
    term: usize,
    /// The characters of the transcript.
    from: usize,
    to: usize,
}

/// The character `ch` is matched as: the width it is written in is not part of
/// the word, and neither is the case of a term that does not ask for it.
fn fold(ch: char, case_sensitive: bool) -> char {
    let ch = comparable(ch);
    if case_sensitive {
        ch
    } else {
        ch.to_ascii_lowercase()
    }
}

/// How sure the list is, and why, by what the difference between the two
/// spellings is: see the module's table.
///
/// Nothing here reads a term's `case` flag. The flag says what counts as the same
/// word when the transcript is searched, and by the time a hit is judged it has
/// already been found: the same letters in another case are a keyboard either
/// way, and judging them by the flag made the 0.90 answer unreachable for the
/// terms that ask for their case.
fn judge(was: &str, now: &str) -> (f64, &'static str) {
    if was.chars().map(comparable).eq(now.chars().map(comparable)) {
        return (
            0.95,
            "the same glyphs written narrow and wide, which is an input method and not a word",
        );
    }
    if was
        .chars()
        .map(|ch| fold(ch, false))
        .eq(now.chars().map(|ch| fold(ch, false)))
    {
        return (
            0.90,
            "the same letters in another case, which is a keyboard and not a word",
        );
    }
    if was.chars().count() != now.chars().count() {
        return (
            0.60,
            "a different number of characters, so the replacement moves the cue's own timings",
        );
    }
    if was.chars().count() == 1 {
        return (
            0.35,
            "one syllable, and every syllable has many homophones, so the list cannot decide this \
             on its own",
        );
    }
    (
        0.85,
        "two characters or more in the same place, which is not a coincidence",
    )
}
