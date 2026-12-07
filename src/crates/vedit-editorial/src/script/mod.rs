// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The read-through against the recording: what the script says that the voice
//! does not, what the voice says that the script does not, and the halves said
//! twice.
//!
//! A person reads a script aloud and the transcript says what was actually
//! heard. Between them are the four things a reviewer wants named, and they are
//! the four kinds of [`Item`] that are not a plain match:
//!
//! - **漏说** ([`Kind::Missing`]): the script has words the voice does not.
//! - **多说** ([`Kind::Extra`]): the voice has words the script does not - a
//!   slip, a filler, a sentence read off the cuff.
//! - **半句重来** ([`Kind::Restarted`]): half a clause said, abandoned, and
//!   begun again.
//! - **稿中有意重复** ([`Kind::RepeatedInScript`]): the script says the same
//!   words twice on purpose - a parallel clause - and the voice says them twice
//!   too. That is not a slip and not a stutter, and it is never reported as
//!   [`Kind::Extra`]: both copies are matched, and the repetition is said *as
//!   well*, as an annotation over them.
//!
//! # A plan, and only a plan
//!
//! This module produces no [`Command`] and opens no document. [`compare`] takes
//! `&Transcript`, hands back a [`Report`], and writes nothing anywhere: it makes
//! no call on the file system, and every time in the report is one the
//! transcript already had. A caller that serialises the transcript before and
//! after a comparison gets the same bytes, which is what "the original
//! transcript is not rewritten" comes down to.
//!
//! **It does not invent a time.** A finding about the script - a
//! [`Kind::Missing`] word, a repetition the script makes - has no milliseconds of
//! its own, because words nobody said have none, and giving them one would put a
//! cut in the wrong place. What it has instead is its place in the script (a
//! paragraph and a character, [`normal::place`]) and, either side of it, the
//! last and the next stretch that did match: their script spans, their spans of
//! the transcript, and the times those were heard at ([`Anchor`], `near_before`
//! and `near_after`). A reviewer opens the recording there.
//!
//! # How the two are lined up
//!
//! By character, not by word: Chinese has no spaces to split on and this crate
//! does not guess at one. Before anything is aligned both texts go through
//! [`normal`], which drops whitespace and unifies full-width against half-width
//! and does nothing else - no traditional-to-simplified, no homophone, no
//! repaired character, because those are 4.3's word list and a guess made here
//! could not be undone. The text itself is never rewritten: the characters a
//! span counts are the ones that were written, and a finding is quoted back as
//! it was typed.
//!
//! **Punctuation is kept but not aligned.** A span counts every non-space
//! character, so a finding can be quoted word for word; the alignment runs over
//! the characters that carry a sound, because a comma the writer typed is not a
//! comma the voice made. The sample in `experiments/model-ab` shows why: its
//! script reads `口播剪辑。那个，` where its transcript has `口播剪辑那个`, and
//! comparing punctuation would report thirteen differences on a take that was
//! read exactly as written.
//!
//! The alignment itself is the longest common subsequence of the two said
//! character streams, and [`align`] argues the choice. A pair too large to align
//! in one pass is refused by name ([`Fail::TooLongToCompare`]) rather than run.
//!
//! # The judgments, and the numbers behind them
//!
//! [`Limits`] carries the six thresholds. The defaults are these, and each is a
//! statement about speech rather than a magic constant:
//!
//! | field | default | what it decides |
//! |---|---|---|
//! | `merge_gap_chars` | 1 | how far the two may fall out of step and still be the same words read slightly off: one character of the script and one of the transcript left over side by side is a misread and is kept inside the stretch it happened in. Two is a different word said in its place, and the reviewer is entitled to see it - the 4.1 `zh-transcribe` take against a hand-written script shows why: at two, a script's `的三个要点` against the voice's `那个` was absorbed as one misread character, and a real skip and a real addition vanished. A remainder on one side only is never absorbed either - that is a word skipped or a word added, which is the whole point |
//! | `restart_min_chars` | 3 | how long a repeat must be to be a clause begun again rather than a word said twice by accident (`这个这个`) |
//! | `restart_max_gap_ms` | 800 | the silence a person leaves while realising they have lost the thread; the same words after a longer pause are two mentions, not a restart |
//! | `repeat_min_chars` | 3 | the shortest phrase a script repeats on purpose; shorter than this, the prose cannot tell a parallel clause from a doubled character |
//! | `repeat_window_chars` | 40 | how far apart in the script two copies of a phrase may be and still be one deliberate repetition - a clause or two, not a passage later |
//! | `max_cells` | 25,000,000 | the largest alignment table this will build: two thousand characters against two thousand is four million cells and runs in milliseconds, twenty thousand against twenty thousand is four hundred million and is refused |
//!
//! A restart is judged on what the subsequence left over: an unmatched run of
//! the transcript is a restart when its first characters are the same as the
//! first characters of the matched stretch beside it - one attempt is a prefix of
//! the other, since a person who begins again begins at the beginning - with at
//! least `restart_min_chars` of them equal and no more than
//! `restart_max_gap_ms` of silence between them. Whichever stretch the
//! subsequence kept, the earlier attempt is named first, and both are narrowed to
//! the characters that really did repeat. Every attempt is kept; nothing here
//! decides which one a person should keep.
//!
//! A deliberate repetition is judged on the script: a phrase the script says
//! twice, both copies matched to speech, in two places of the reading. Only then
//! is it [`Kind::RepeatedInScript`]. A phrase the script repeats and the voice
//! says once is [`Kind::Missing`] on the copy that was dropped - the useful thing
//! to be told, since a deliberate repetition lost in the reading is a defect of
//! the take and not of the script.
//!
//! ```
//! use vedit_editorial::script::{Kind, Limits, compare};
//! use vedit_speech::{Char, Transcript};
//!
//! let chars = "再看语气"
//!     .chars()
//!     .zip(0..)
//!     .map(|(ch, i)| Char {
//!         ch,
//!         start_ms: f64::from(i) * 200.0,
//!         end_ms: f64::from(i + 1) * 200.0,
//!     })
//!     .collect();
//! let transcript = Transcript::from_chars(chars).expect("four characters");
//! let report = compare("再看语气。", &transcript, Limits::default()).expect("nothing to refuse");
//! assert_eq!(report.items[0].kind, Kind::Matched);
//! assert_eq!(report.items[0].time, Some((0.0, 800.0)));
//! ```
//!
//! [`Command`]: concat_doc::commands::Command

pub mod align;
pub mod normal;

use std::collections::BTreeMap;

use vedit_speech::Transcript;

use self::align::{Run, longest_common, merge_close, runs_of};
use crate::plan::Fail;

pub use self::normal::{Place, chars_of, comparable, place, said};

/// What a stretch of the read-through is.
///
/// The first is the ordinary case: the script said it and the voice said it. The
/// other four are the findings, and every one of them exists because a reviewer
/// has something to decide about it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// 对上了: the script has these words and the voice said them.
    Matched,
    /// 漏说: the script has these words and the voice does not.
    Missing,
    /// 多说: the voice has these words and the script does not - a slip, a
    /// filler, a sentence read off the cuff.
    Extra,
    /// 半句重来: the same half of the script said again, the first attempt
    /// abandoned.
    Restarted,
    /// 稿中有意重复: the script repeats these words on purpose, and the voice
    /// repeated them. Never a slip.
    RepeatedInScript,
}

impl Kind {
    /// The word the report uses for this kind.
    ///
    /// A panel writes these; the crate does not, since it names nothing in
    /// anybody's language.
    pub fn word(self) -> &'static str {
        match self {
            Kind::Matched => "matched",
            Kind::Missing => "missing",
            Kind::Extra => "extra",
            Kind::Restarted => "restarted",
            Kind::RepeatedInScript => "repeated",
        }
    }

    /// Whether it is something for a reviewer to look at, as against a stretch
    /// that was read as written.
    pub fn is_finding(self) -> bool {
        self != Kind::Matched
    }
}

/// The thresholds a comparison is judged by.
///
/// The default is the reading of ordinary read-aloud Mandarin argued for in the
/// module's documentation; a caller that knows its material - a script with many
/// deliberate repetitions, a speaker who reads slowly, a machine with little
/// memory - says so here instead of being served by one set of numbers.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Limits {
    /// How far the two may fall out of step, on both sides at once, and still be
    /// the same words read slightly off.
    pub merge_gap_chars: usize,
    /// The shortest repeat still called a clause begun again, in characters.
    pub restart_min_chars: usize,
    /// The longest silence between two attempts at the same half, in
    /// milliseconds.
    pub restart_max_gap_ms: f64,
    /// The shortest phrase a repeat of which counts as deliberate, in
    /// characters.
    pub repeat_min_chars: usize,
    /// How far apart in the script two copies of a phrase may be and still be one
    /// deliberate repetition, in script characters.
    pub repeat_window_chars: usize,
    /// The largest alignment table this will build, in cells.
    pub max_cells: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            merge_gap_chars: 1,
            restart_min_chars: 3,
            restart_max_gap_ms: 800.0,
            repeat_min_chars: 3,
            repeat_window_chars: 40,
            max_cells: 25_000_000,
        }
    }
}

/// A stretch that did match: what a finding beside it points at.
///
/// A `Missing` word has no time of its own. What it has is this: the stretch
/// before it and the stretch after it, both of which were heard, with the times
/// they were heard at - which is where a person puts the playhead to listen to
/// what went wrong.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Anchor {
    /// The stretch in the script, `[start, end)`, counting its characters with
    /// the whitespace left out.
    pub script: (usize, usize),
    /// The same stretch in [`Transcript::chars`].
    pub heard: (usize, usize),
    /// When it was heard: milliseconds from the start of the clip, from the
    /// first character's start to the last one's end.
    pub time: (f64, f64),
}

/// One stretch of the read-through.
///
/// A span is `[start, end)`, counting characters from zero, and each field says
/// which text it counts: a script span counts the script's characters with the
/// whitespace left out (see [`normal::chars_of`]), a transcript span counts
/// [`Transcript::chars`]. Where nothing is known nothing is said - an `Extra` has
/// no script span because the script does not have it, a `Missing` has no time
/// because it was never said - and that `None` is a refusal, not an omission.
#[derive(Clone, PartialEq, Debug)]
pub struct Item {
    /// What it is.
    pub kind: Kind,
    /// Where it is in the script; `None` for a [`Kind::Extra`].
    pub script: Option<(usize, usize)>,
    /// Where it is in the transcript; `None` for a [`Kind::Missing`].
    pub heard: Option<(usize, usize)>,
    /// When it was heard, in milliseconds from the start of the clip; `None` for
    /// a [`Kind::Missing`], which was never heard.
    pub time: Option<(f64, f64)>,
    /// The last stretch before it that did match, when there is one.
    pub near_before: Option<Anchor>,
    /// The first stretch after it that did match, when there is one.
    pub near_after: Option<Anchor>,
    /// Every place it was heard more than once: for a [`Kind::Restarted`], every
    /// attempt, the one in `heard` last; for a [`Kind::RepeatedInScript`], one
    /// span per copy, the first copy first. Empty for every other kind.
    pub again: Vec<(usize, usize)>,
}

impl Item {
    /// The script it covers, quoted as the script has it.
    ///
    /// `None` for a [`Kind::Extra`], which the script does not have, and for a
    /// span past the end of a script edited since the comparison.
    pub fn script_text(&self, script: &str) -> Option<String> {
        Some(span_text(&chars_of(script), self.script?))
    }

    /// The words it covers, quoted as the transcript has them.
    ///
    /// `None` for a [`Kind::Missing`], which the transcript does not have.
    pub fn heard_text(&self, transcript: &Transcript) -> Option<String> {
        let chars: Vec<char> = transcript.chars.iter().map(|at| at.ch).collect();
        Some(span_text(&chars, self.heard?))
    }

    /// Whether the item is one for a reviewer, as against a stretch read as
    /// written.
    pub fn is_finding(&self) -> bool {
        self.kind.is_finding()
    }
}

/// What the read-through found, and what it says about it.
#[derive(Clone, PartialEq, Debug)]
pub struct Report {
    /// Every stretch, in the order of the reading: the script and the transcript
    /// walked together from the top.
    pub items: Vec<Item>,
    /// The same, in a person's terms.
    pub summary: Summary,
}

impl Report {
    /// The items of one kind, in reading order.
    pub fn of_kind(&self, kind: Kind) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(move |item| item.kind == kind)
    }

    /// The stretches a reviewer has something to decide about, in reading order.
    pub fn findings(&self) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(|item| item.is_finding())
    }

    /// Where the character at `at` of the script sits in `script`, for a line a
    /// person reads.
    pub fn place(&self, script: &str, at: usize) -> Option<Place> {
        place(script, at)
    }
}

/// What a comparison found, in the terms a person reads it in.
///
/// Shaped like [`Summary`](crate::Summary) next door: the counts a program reads
/// first, then one line per finding in reading order, then one line per note
/// about the comparison itself.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Summary {
    /// How many stretches were read as written.
    pub matched: usize,
    /// How many characters those stretches cover in the script.
    pub matched_chars: usize,
    /// How many stretches the voice skipped.
    pub missing: usize,
    /// How many stretches were said without the script.
    pub extra: usize,
    /// How many attempts at a half were a second go at it.
    pub restarted: usize,
    /// How many phrases the script repeats on purpose.
    pub repeated: usize,
    /// One line per finding, in reading order.
    pub lines: Vec<String>,
    /// One line per note about the comparison: what was compared, what was not,
    /// and the thresholds it was judged by.
    pub notes: Vec<String>,
}

/// Compares the script a person read from against what was heard.
///
/// `script` is the read-through copy as plain text, one paragraph or many;
/// `transcript` is what [`Transcript`] holds, borrowed, and it is only read. The
/// report borrows nothing from either and writes nothing anywhere, so the
/// transcript a caller serialises afterwards is byte for byte the one it passed
/// in.
///
/// A pair too large to align in one pass is [`Fail::TooLongToCompare`]; nothing
/// else is refused. An empty script reports everything heard as
/// [`Kind::Extra`], an empty transcript reports the whole script as
/// [`Kind::Missing`] with nothing either side of it, and a script and a
/// transcript with nothing in common report one `Missing` and one `Extra` - all
/// three are answers, not failures.
///
/// ```
/// # use vedit_editorial::script::{Limits, compare};
/// # use vedit_speech::{Char, Transcript};
/// # let chars: Vec<Char> = "大家好".chars().zip(0..).map(|(ch, i)| Char {
/// #     ch, start_ms: i as f64 * 200.0, end_ms: (i + 1) as f64 * 200.0,
/// # }).collect();
/// # let transcript = Transcript::from_chars(chars).unwrap();
/// let report = compare("大家好，呃。", &transcript, Limits::default()).expect("small enough");
/// // 呃 was in the script and not in the voice.
/// let missing: Vec<&str> = report.findings().map(|item| item.kind.word()).collect();
/// assert_eq!(missing, ["missing"]);
/// assert_eq!(report.items[1].time, None, "nothing was said there");
/// assert!(report.items[1].near_before.is_some());
/// ```
pub fn compare(script: &str, transcript: &Transcript, limits: Limits) -> Result<Report, Fail> {
    let texts = Texts::of(script, transcript);
    let pairs = longest_common(&texts.ours, &texts.theirs, limits.max_cells).map_err(|cells| {
        Fail::TooLongToCompare {
            script: texts.ours.len(),
            heard: texts.theirs.len(),
            cells,
            max: limits.max_cells,
        }
    })?;
    let mut heard_at: Vec<Option<usize>> = vec![None; texts.ours.len()];
    for (ours, theirs) in &pairs {
        heard_at[*ours] = Some(*theirs);
    }
    let runs = merge_close(runs_of(&pairs), limits.merge_gap_chars);
    let repeated = texts.repeated(&heard_at, limits);

    let mut items: Vec<Item> = Vec::new();
    let mut heard_from = 0;
    for (index, run) in runs.iter().enumerate() {
        let previous = index.checked_sub(1).map(|before| runs[before]);
        // The script before this stretch: what the voice skipped on the way
        // here, with the stretches either side of it to be found by.
        let script_from = previous.map_or(0, |before| before.ours.1);
        if script_from < run.ours.0 {
            items.push(texts.missing((script_from, run.ours.0), previous, Some(*run)));
        }
        // The transcript before this stretch: what was said without the script.
        if heard_from < run.heard.0 {
            items.extend(texts.extra((heard_from, run.heard.0), previous, Some(*run), limits));
        }
        // A deliberate repetition is said as well as the stretch it is in: the
        // words were meant to be said twice, and they were.
        for at in run.ours.0..run.ours.1 {
            if let Some(item) = repeated.get(&at) {
                items.push(item.clone());
            }
        }
        items.push(texts.matched(*run));
        heard_from = run.heard.1;
    }
    // What is left after the last stretch.
    let script_from = runs.last().map_or(0, |run| run.ours.1);
    if script_from < texts.ours.len() {
        items.push(texts.missing((script_from, texts.ours.len()), runs.last().copied(), None));
    }
    if heard_from < texts.theirs.len() {
        items.extend(texts.extra(
            (heard_from, texts.theirs.len()),
            runs.last().copied(),
            None,
            limits,
        ));
    }

    let summary = texts.summary(&items, limits);
    Ok(Report { items, summary })
}

/// The two texts as the comparison reads them, and the spans and times it reads
/// out of each.
struct Texts<'a> {
    /// The script as it was typed, for its paragraph breaks.
    script: &'a str,
    /// The script's characters, whitespace left out.
    written: Vec<char>,
    /// Where each said character of the script sits in `written`.
    in_script: Vec<usize>,
    /// The script's said characters, as they are compared.
    ours: Vec<char>,
    /// The transcript's characters, in order.
    heard: Vec<char>,
    /// Where each said character of the transcript sits in `heard`.
    in_transcript: Vec<usize>,
    /// The transcript's said characters, as they are compared.
    theirs: Vec<char>,
    /// The transcript itself, for its own times and its sentences.
    transcript: &'a Transcript,
    /// The sentence each character of the transcript was said in.
    sentences: Vec<Option<usize>>,
}

impl<'a> Texts<'a> {
    fn of(script: &'a str, transcript: &'a Transcript) -> Self {
        let written = chars_of(script);
        let heard: Vec<char> = transcript.chars.iter().map(|at| at.ch).collect();
        let in_script: Vec<usize> = (0..written.len()).filter(|at| said(written[*at])).collect();
        let in_transcript: Vec<usize> = (0..heard.len()).filter(|at| said(heard[*at])).collect();
        let ours = in_script
            .iter()
            .map(|at| comparable(written[*at]))
            .collect();
        let theirs = in_transcript
            .iter()
            .map(|at| comparable(heard[*at]))
            .collect();
        Self {
            script,
            written,
            in_script,
            ours,
            heard,
            in_transcript,
            theirs,
            sentences: sentences_of(transcript),
            transcript,
        }
    }

    /// Where a run of the script's said characters sits in the script.
    fn script_span(&self, run: (usize, usize)) -> (usize, usize) {
        (self.in_script[run.0], self.in_script[run.1 - 1] + 1)
    }

    /// Where a run of the transcript's said characters sits in the transcript.
    fn heard_span(&self, run: (usize, usize)) -> (usize, usize) {
        (self.in_transcript[run.0], self.in_transcript[run.1 - 1] + 1)
    }

    /// When a run of the transcript's said characters was heard.
    fn time(&self, run: (usize, usize)) -> (f64, f64) {
        (
            self.transcript.chars[self.in_transcript[run.0]].start_ms,
            self.transcript.chars[self.in_transcript[run.1 - 1]].end_ms,
        )
    }

    /// The silence between two of the transcript's said characters, in
    /// milliseconds.
    fn silence(&self, earlier: usize, later: usize) -> f64 {
        self.transcript.chars[self.in_transcript[later]].start_ms
            - self.transcript.chars[self.in_transcript[earlier]].end_ms
    }

    /// The sentence the transcript's said character `at` was said in.
    fn sentence(&self, at: usize) -> Option<usize> {
        let index = *self.in_transcript.get(at)?;
        self.sentences.get(index).copied().flatten()
    }

    /// The stretch a run of matched characters is.
    fn matched(&self, run: Run) -> Item {
        Item {
            kind: Kind::Matched,
            script: Some(self.script_span(run.ours)),
            heard: Some(self.heard_span(run.heard)),
            time: Some(self.time(run.heard)),
            near_before: None,
            near_after: None,
            again: Vec::new(),
        }
    }

    /// A stretch of the script the voice did not say.
    fn missing(&self, run: (usize, usize), previous: Option<Run>, next: Option<Run>) -> Item {
        Item {
            kind: Kind::Missing,
            script: Some(self.script_span(run)),
            heard: None,
            // Words nobody said have no time, and this is where the crate
            // refuses to give them one.
            time: None,
            near_before: previous.map(|before| self.anchor(before)),
            near_after: next.map(|after| self.anchor(after)),
            again: Vec::new(),
        }
    }

    /// A stretch the voice said that the script does not have, or a half said
    /// twice, reported once per sentence so that each item names the whole of its
    /// own.
    fn extra(
        &self,
        run: (usize, usize),
        previous: Option<Run>,
        next: Option<Run>,
        limits: Limits,
    ) -> Vec<Item> {
        let mut items = Vec::new();
        let mut from = run.0;
        if let Some(restart) = self.restart(run, previous, next, limits) {
            items.push(Item {
                kind: Kind::Restarted,
                script: Some(self.script_span(restart.script)),
                heard: Some(self.heard_span(restart.second)),
                time: Some(self.time(restart.second)),
                near_before: previous.map(|before| self.anchor(before)),
                near_after: next.map(|after| self.anchor(after)),
                again: vec![
                    self.heard_span(restart.first),
                    self.heard_span(restart.second),
                ],
            });
            from = run.0 + restart.shared;
        }
        while from < run.1 {
            let here = self.sentence(from);
            let mut end = from + 1;
            while end < run.1 && self.sentence(end) == here {
                end += 1;
            }
            items.push(Item {
                kind: Kind::Extra,
                script: None,
                heard: Some(self.heard_span((from, end))),
                time: Some(self.time((from, end))),
                near_before: previous.map(|before| self.anchor(before)),
                near_after: next.map(|after| self.anchor(after)),
                again: Vec::new(),
            });
            from = end;
        }
        items
    }

    /// The two attempts at the same half, if this run of the transcript is one.
    ///
    /// The subsequence keeps one attempt and leaves the other; which one it keeps
    /// depends on where the two copies sit relative to the characters around
    /// them, so both sides are looked at: an attempt begun again repeats the end
    /// of what came before it (the person went back and started over) or the
    /// beginning of what follows (the subsequence kept the complete attempt).
    /// What makes it a restart rather than two mentions of the same words is the
    /// silence between them: a person who has lost the thread leaves a breath,
    /// not an act.
    fn restart(
        &self,
        run: (usize, usize),
        previous: Option<Run>,
        next: Option<Run>,
        limits: Limits,
    ) -> Option<Restart> {
        if limits.restart_min_chars == 0 {
            return None;
        }
        if let Some(previous) = previous {
            let shared = (run.1 - run.0).min(previous.len());
            let tail = (previous.heard.1 - shared, previous.heard.1);
            if shared >= limits.restart_min_chars
                && self.theirs[tail.0..tail.1] == self.theirs[run.0..run.0 + shared]
                && self.silence(previous.heard.1 - 1, run.0) <= limits.restart_max_gap_ms
            {
                return Some(Restart {
                    first: tail,
                    second: (run.0, run.0 + shared),
                    script: (previous.ours.1 - shared, previous.ours.1),
                    shared,
                });
            }
        }
        if let Some(next) = next {
            let shared = (run.1 - run.0).min(next.len());
            if shared >= limits.restart_min_chars
                && self.theirs[run.0..run.0 + shared]
                    == self.theirs[next.heard.0..next.heard.0 + shared]
                && self.silence(run.1 - 1, next.heard.0) <= limits.restart_max_gap_ms
            {
                return Some(Restart {
                    first: (run.0, run.0 + shared),
                    second: (next.heard.0, next.heard.0 + shared),
                    script: (next.ours.0, next.ours.0 + shared),
                    shared,
                });
            }
        }
        None
    }

    /// The deliberate repetitions of the script, keyed by the said position of the
    /// first copy, for the readings that found every copy again.
    fn repeated(&self, heard_at: &[Option<usize>], limits: Limits) -> BTreeMap<usize, Item> {
        let mut found = BTreeMap::new();
        let shortest = limits.repeat_min_chars;
        if shortest == 0 || self.ours.len() < shortest * 2 {
            return found;
        }
        // Copies of a phrase share their first `shortest` characters, so that is
        // the bucket to look in: no pair of positions outside one needs trying.
        let mut buckets: BTreeMap<Vec<char>, Vec<usize>> = BTreeMap::new();
        for at in 0..=self.ours.len() - shortest {
            buckets
                .entry(self.ours[at..at + shortest].to_vec())
                .or_default()
                .push(at);
        }
        let mut phrases: BTreeMap<Vec<char>, Vec<(usize, usize)>> = BTreeMap::new();
        for starts in buckets.values() {
            for (index, first) in starts.iter().enumerate() {
                for second in &starts[index + 1..] {
                    let shared = shared_prefix(&self.ours, *first, *second);
                    // Two copies that overlap are one phrase's own echo -
                    // `哈哈哈` read as one laugh - and not a repetition.
                    if shared < shortest || second < &(first + shared) {
                        continue;
                    }
                    phrases
                        .entry(self.ours[*first..*first + shared].to_vec())
                        .or_default()
                        .extend([(*first, shared), (*second, shared)]);
                }
            }
        }
        let mut places: Vec<Repeat> = Vec::new();
        for (phrase, copies) in phrases {
            let mut copies = copies;
            copies.sort_unstable();
            copies.dedup();
            for group in windowed(&copies, limits.repeat_window_chars) {
                // A copy the voice did not say makes this a skip rather than a
                // repetition, and the script's own side reports it as one. A copy
                // counts as said from its first character matched to its last.
                let mut heard = true;
                let mut copies_heard = Vec::with_capacity(group.len());
                for (at, len) in &group {
                    match (heard_at[*at], heard_at[*at + len - 1]) {
                        (Some(first), Some(last)) => copies_heard.push((first, last + 1)),
                        _ => {
                            heard = false;
                            break;
                        }
                    }
                }
                if !heard {
                    continue;
                }
                let said = (group[0].0, group[group.len() - 1].0 + phrase.len());
                places.push(Repeat {
                    first: said.0,
                    said,
                    script: self.script_span(said),
                    heard: copies_heard,
                });
            }
        }
        // A clause repeated whole is also every phrase inside it repeated, and
        // reporting all of them would bury the one the reviewer wants: the longest
        // phrase wins its place, and anything whose first copy falls inside a
        // place already taken is that same repetition seen smaller.
        places.sort_by(|a, b| a.first.cmp(&b.first).then(b.said.1.cmp(&a.said.1)));
        let mut taken: Vec<(usize, usize)> = Vec::new();
        for place in places {
            if taken
                .iter()
                .any(|(start, end)| place.first >= *start && place.first < *end)
            {
                continue;
            }
            taken.push(place.said);
            let (first, last) = (place.heard.first().copied(), place.heard.last().copied());
            found.insert(
                place.first,
                Item {
                    kind: Kind::RepeatedInScript,
                    script: Some(place.script),
                    heard: first
                        .zip(last)
                        .map(|(first, last)| self.heard_span((first.0, last.1))),
                    time: first.zip(last).map(|(first, last)| {
                        (
                            self.transcript.chars[self.in_transcript[first.0]].start_ms,
                            self.transcript.chars[self.in_transcript[last.1 - 1]].end_ms,
                        )
                    }),
                    near_before: None,
                    near_after: None,
                    again: place
                        .heard
                        .iter()
                        .map(|span| self.heard_span(*span))
                        .collect(),
                },
            );
        }
        found
    }

    /// The anchor a finding beside a matched run points at.
    fn anchor(&self, run: Run) -> Anchor {
        Anchor {
            script: self.script_span(run.ours),
            heard: self.heard_span(run.heard),
            time: self.time(run.heard),
        }
    }

    /// The counts and the reading of what was found.
    fn summary(&self, items: &[Item], limits: Limits) -> Summary {
        let mut summary = Summary::default();
        for item in items {
            match item.kind {
                Kind::Matched => {
                    summary.matched += 1;
                    summary.matched_chars += item.script.map_or(0, |span| {
                        self.written[span.0..span.1]
                            .iter()
                            .filter(|ch| said(**ch))
                            .count()
                    });
                }
                Kind::Missing => summary.missing += 1,
                Kind::Extra => summary.extra += 1,
                Kind::Restarted => summary.restarted += 1,
                Kind::RepeatedInScript => summary.repeated += 1,
            }
            if let Some(line) = self.line(item) {
                summary.lines.push(line);
            }
        }
        summary.notes.push(format!(
            "{} of the script's {} said characters matched, in {} stretches",
            summary.matched_chars,
            self.ours.len(),
            summary.matched
        ));
        summary.notes.push(
            "compared by character after whitespace and width normalisation; punctuation is \
             counted in the spans and not aligned, because a comma the writer typed is not a \
             comma the voice made"
                .to_string(),
        );
        summary.notes.push(format!(
            "limits: a repeat is a restart from {} characters within {:.0} ms, a phrase is \
             repeated on purpose from {} characters within {}, and up to {} characters out of \
             step on both sides is a word read slightly off",
            limits.restart_min_chars,
            limits.restart_max_gap_ms,
            limits.repeat_min_chars,
            limits.repeat_window_chars,
            limits.merge_gap_chars
        ));
        summary
    }

    /// One line a person reads, for an item that is a finding.
    fn line(&self, item: &Item) -> Option<String> {
        if !item.is_finding() {
            return None;
        }
        let words = |span: (usize, usize), heard: bool| {
            if heard {
                span_text(&self.heard, span)
            } else {
                span_text(&self.written, span)
            }
        };
        let seconds = |time: (f64, f64)| format!("{:.2}-{:.2} s", time.0 / 1000.0, time.1 / 1000.0);
        let beside = |anchor: &Option<Anchor>| match anchor {
            None => "nothing".to_string(),
            Some(anchor) => format!(
                "«{}» at {}",
                span_text(&self.written, anchor.script),
                seconds(anchor.time)
            ),
        };
        Some(match item.kind {
            Kind::Matched => return None,
            Kind::Missing => {
                let span = item.script?;
                format!(
                    "missing   {} «{}» - not heard; matched before {}, after {}",
                    self.at(span.0),
                    words(span, false),
                    beside(&item.near_before),
                    beside(&item.near_after)
                )
            }
            Kind::Extra => {
                let span = item.heard?;
                format!(
                    "extra     «{}» at {} - not in the script; matched before {}, after {}",
                    words(span, true),
                    seconds(item.time?),
                    beside(&item.near_before),
                    beside(&item.near_after)
                )
            }
            Kind::Restarted => {
                let span = item.heard?;
                let earlier = item.again.first().copied()?;
                format!(
                    "restarted «{}» at {} - the same words again as «{}» at {}, and nothing here \
                     decides between them",
                    words(span, true),
                    seconds(item.time?),
                    words(earlier, true),
                    seconds((
                        self.transcript.chars[earlier.0].start_ms,
                        self.transcript.chars[earlier.1 - 1].end_ms
                    ))
                )
            }
            Kind::RepeatedInScript => {
                let span = item.script?;
                format!(
                    "repeated  {} «{}» - the script says it again on purpose, and so does the \
                     voice, {} times",
                    self.at(span.0),
                    words(span, false),
                    item.again.len()
                )
            }
        })
    }

    /// `paragraph 1 character 12`, for a line a person reads.
    fn at(&self, at: usize) -> String {
        match place(self.script, at) {
            Some(place) => format!("¶{} char {}", place.paragraph + 1, place.column + 1),
            None => format!("char {}", at + 1),
        }
    }
}

/// The two attempts at the same half, all in the transcript's said positions.
#[derive(Clone, Copy, Debug)]
struct Restart {
    /// The earlier attempt.
    first: (usize, usize),
    /// The later one.
    second: (usize, usize),
    /// The script the half is, in its said positions.
    script: (usize, usize),
    /// How many of the run's own characters the repeat covers.
    shared: usize,
}

/// One deliberate repetition, before the places that share it are thinned out.
struct Repeat {
    /// Its first copy, in the script's said positions.
    first: usize,
    /// The whole parallel construction, in the script's said positions.
    said: (usize, usize),
    /// The same in the script's characters.
    script: (usize, usize),
    /// Each copy heard, in the transcript's said positions.
    heard: Vec<(usize, usize)>,
}

/// The copies of one phrase near enough to each other to be one deliberate
/// repetition, each copy with its own length.
fn windowed(copies: &[(usize, usize)], window: usize) -> Vec<Vec<(usize, usize)>> {
    let mut groups: Vec<Vec<(usize, usize)>> = Vec::new();
    for copy in copies {
        match groups.last_mut() {
            Some(group) if copy.0 <= group[group.len() - 1].0 + window => group.push(*copy),
            _ => groups.push(vec![*copy]),
        }
    }
    groups.retain(|group| group.len() > 1);
    groups
}

/// How many characters `ours` has in common from `first` and from `second` on.
fn shared_prefix(ours: &[char], first: usize, second: usize) -> usize {
    ours[first..]
        .iter()
        .zip(&ours[second..])
        .take_while(|(ours, theirs)| ours == theirs)
        .count()
}

/// The characters a span covers, as a string; as much of it as there is, for a
/// span past the end of `chars`.
fn span_text(chars: &[char], span: (usize, usize)) -> String {
    chars
        .get(span.0..span.1)
        .unwrap_or_default()
        .iter()
        .collect()
}

/// The sentence each character of `transcript` was said in, if there are
/// sentences to speak of.
fn sentences_of(transcript: &Transcript) -> Vec<Option<usize>> {
    let mut out = vec![None; transcript.chars.len()];
    let mut at = 0;
    for (index, sentence) in transcript.sentences.iter().enumerate() {
        if at >= out.len() {
            break;
        }
        let end = (at + sentence.text.chars().count()).min(out.len());
        for character in &mut out[at..end] {
            *character = Some(index);
        }
        at = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use vedit_speech::Char;

    /// A transcript of `text` at 200 ms a character, punctuation taking none.
    fn transcript(text: &str) -> Transcript {
        let mut at = 0.0;
        let chars = text
            .chars()
            .map(|ch| {
                let start = at;
                if said(ch) {
                    at += 200.0;
                }
                Char {
                    ch,
                    start_ms: start,
                    end_ms: at,
                }
            })
            .collect();
        Transcript::from_chars(chars).expect("times in order")
    }

    fn report(script: &str, heard: &str) -> Report {
        compare(script, &transcript(heard), Limits::default()).expect("small enough to align")
    }

    fn findings(report: &Report) -> Vec<&'static str> {
        report.findings().map(|item| item.kind.word()).collect()
    }

    #[test]
    fn a_word_the_voice_skipped_is_missing_with_the_stretches_either_side_of_it() {
        // 漏说: the script has 呃, the read does not.
        let script = "大家好，呃，今天聊剪辑。";
        let report = report(script, "大家好，今天聊剪辑。");
        assert_eq!(findings(&report), ["missing"], "{:?}", report.items);
        let missing = &report.findings().next().expect("one finding");
        assert_eq!(missing.script_text(script).as_deref(), Some("呃"));
        // Words nobody said have no time, and nothing invents one.
        assert_eq!(missing.time, None);
        assert_eq!(missing.heard, None);
        // What it has instead: the stretch before it and the one after, both
        // heard, both timed.
        let before = missing.near_before.expect("something matched before it");
        let after = missing.near_after.expect("and after it");
        assert_eq!(before.time, (0.0, 600.0));
        assert_eq!(after.time, (600.0, 1600.0));
        assert_eq!(missing.again, Vec::new());
    }

    #[test]
    fn a_filler_the_script_does_not_have_is_extra_in_the_sentence_it_was_said_in() {
        // 多说: 那个 was said and not written.
        let report = report("大家好，今天聊剪辑。", "大家好，那个，今天聊剪辑。");
        assert_eq!(findings(&report), ["extra"], "{:?}", report.items);
        let extra = report.findings().next().expect("one finding");
        assert_eq!(extra.script, None, "the script does not have it");
        assert_eq!(
            extra
                .heard_text(&transcript("大家好，那个，今天聊剪辑。"))
                .as_deref(),
            Some("那个")
        );
        assert!(extra.time.is_some(), "it was heard, so it has a time");
        assert!(extra.near_before.is_some() && extra.near_after.is_some());
    }

    #[test]
    fn half_a_clause_said_twice_is_restarted_and_every_attempt_is_kept() {
        // 半句重来: 我先把停顿 read, abandoned, and read again from its beginning.
        let heard = "我先把停顿我先把停顿找出来，再看语气。";
        let report = report("我先把停顿找出来，再看语气。", heard);
        assert_eq!(findings(&report), ["restarted"], "{:?}", report.items);
        let restarted = report.findings().next().expect("one finding");
        let words = transcript(heard);
        let quoted: Vec<String> = restarted
            .again
            .iter()
            .map(|span| {
                span_text(
                    &words.chars.iter().map(|at| at.ch).collect::<Vec<_>>(),
                    *span,
                )
            })
            .collect();
        assert_eq!(quoted, ["我先把停顿", "我先把停顿"]);
        assert!(restarted.again[0].1 <= restarted.again[1].0, "in order");
        // The words came from the script, and it says which.
        assert_eq!(
            restarted
                .script_text("我先把停顿找出来，再看语气。")
                .as_deref(),
            Some("我先把停顿")
        );
    }

    #[test]
    fn a_phrase_the_script_repeats_on_purpose_is_repeated_and_never_extra() {
        // 稿中有意重复: a parallel clause, said twice because it is written
        // twice. The point of the test is what is *not* here: no Extra, and no
        // Restarted either.
        let script = "别着急，慢慢来，慢慢来，效果反而更好。";
        let report = report(script, script);
        assert_eq!(findings(&report), ["repeated"], "{:?}", report.items);
        assert!(
            report.of_kind(Kind::Extra).next().is_none(),
            "a deliberate repetition is never a slip: {:?}",
            report.items
        );
        assert!(report.of_kind(Kind::Restarted).next().is_none());
        let repeated = report.findings().next().expect("one finding");
        assert_eq!(
            repeated.script_text(script).as_deref(),
            Some("慢慢来，慢慢来")
        );
        assert_eq!(repeated.again.len(), 2, "both copies are in the report");
        assert!(repeated.time.is_some());
    }

    #[test]
    fn a_repetition_the_reading_dropped_is_missing_and_not_a_repetition() {
        // The same script read once: the second copy was skipped, which is what
        // the reviewer has to be told.
        let report = report("别着急，慢慢来，慢慢来。", "别着急，慢慢来。");
        assert_eq!(findings(&report), ["missing"], "{:?}", report.items);
        assert!(report.of_kind(Kind::RepeatedInScript).next().is_none());
    }

    #[test]
    fn a_deliberate_repetition_does_not_hide_the_other_kinds() {
        // The spec's scenario, one finding of each other kind as well.
        let script = "大家好，慢慢来，慢慢来。今天我们先把停顿找出来。";
        let heard = "大家好，呃，慢慢来，慢慢来。今天我们先把停顿今天我们先把停顿找出来。";
        let report = report(script, heard);
        let mut found = findings(&report);
        found.sort_unstable();
        assert_eq!(
            found,
            ["extra", "repeated", "restarted"],
            "{:?}",
            report.items
        );
    }

    #[test]
    fn a_character_read_wrongly_is_not_a_skip_and_an_addition() {
        // 顿 said as 慢: one character out on each side, which is a word read
        // slightly off and not two findings.
        let report = report("我们先把停顿找出来。", "我们先把停慢找出来。");
        assert!(report.findings().next().is_none(), "{:?}", report.items);
        assert_eq!(report.items.len(), 1);
    }

    #[test]
    fn a_full_width_figure_or_letter_is_the_half_width_one() {
        let report = report("第１段讲剪辑。", "第1段讲剪辑。");
        assert!(report.findings().next().is_none(), "{:?}", report.items);
    }

    #[test]
    fn the_punctuation_the_writer_typed_is_not_a_difference() {
        // The sample's own difference: the writer's commas against the
        // transcriber's, which no voice made.
        let report = report("口播剪辑。那个，我们", "口播剪辑那个我们");
        assert!(report.findings().next().is_none(), "{:?}", report.items);
        assert_eq!(report.items.len(), 1);
    }

    #[test]
    fn the_transcript_is_read_and_given_back_as_the_same_bytes() {
        let transcript = transcript("大家好，呃，今天聊剪辑。");
        let before = vedit_speech::sha256::hex(
            serde_json::to_string(&transcript)
                .expect("a transcript serialises")
                .as_bytes(),
        );
        let _ = compare(
            "大家好，今天聊剪辑。那，我们",
            &transcript,
            Limits::default(),
        )
        .expect("small enough");
        let after = vedit_speech::sha256::hex(
            serde_json::to_string(&transcript)
                .expect("still serialises")
                .as_bytes(),
        );
        assert_eq!(before, after, "the transcript was not touched");
    }

    #[test]
    fn an_empty_script_reports_everything_heard_as_extra() {
        let report = report("", "大家好。");
        assert_eq!(findings(&report), ["extra"], "{:?}", report.items);
        assert_eq!(report.findings().next().expect("one").near_before, None);
    }

    #[test]
    fn an_empty_transcript_reports_the_whole_script_as_missing() {
        let report = report("大家好。", "");
        assert_eq!(findings(&report), ["missing"], "{:?}", report.items);
        let missing = report.findings().next().expect("one");
        assert_eq!(missing.time, None);
        assert!(
            missing.near_before.is_none(),
            "there is nothing to point at"
        );
        assert!(missing.near_after.is_none());
    }

    #[test]
    fn nothing_at_all_is_nothing_to_report() {
        let report = report("", "");
        assert!(report.items.is_empty(), "{:?}", report.items);
        assert_eq!(report.summary.matched, 0);
        assert!(report.summary.lines.is_empty());
    }

    #[test]
    fn nothing_in_common_leaves_a_missing_and_an_extra() {
        let report = report("甲乙丙丁。", "戊己庚辛。");
        assert_eq!(
            findings(&report),
            ["missing", "extra"],
            "{:?}",
            report.items
        );
        assert_eq!(report.summary.matched, 0);
    }

    #[test]
    fn a_script_ten_times_longer_than_the_transcript_is_answered() {
        // Not a failure: the script is missing from the reading, and it says so.
        let script: String = "一二三四五六七八九十".repeat(20);
        let report = report(&script, "一二三四五六七八九十".repeat(2).as_str());
        assert_eq!(
            report.summary.missing,
            1,
            "{:?}",
            report.findings().collect::<Vec<_>>()
        );
        assert!(report.summary.matched >= 1);
    }

    #[test]
    fn a_pair_too_long_to_compare_is_refused_by_name_and_not_panicked() {
        // The boundary the documentation states, at a size the test can hold in
        // its head: ten characters against twelve with nothing in common is
        // eleven rows by thirteen columns, and this comparison builds sixteen
        // cells at most. It refuses by name, with both lengths in the message -
        // it does not panic, and it does not quietly compare part of them.
        let script = "甲".repeat(10);
        let heard = transcript(&"乙".repeat(12));
        let refused = compare(
            &script,
            &heard,
            Limits {
                max_cells: 16,
                ..Limits::default()
            },
        )
        .expect_err("too big for sixteen cells");
        let said = refused.to_string();
        let Fail::TooLongToCompare {
            script: ours,
            heard: theirs,
            cells,
            max,
        } = refused
        else {
            panic!("not the refusal it should be: {said}");
        };
        assert_eq!((ours, theirs), (10, 12), "the two lengths it measured");
        assert_eq!((cells, max), (11 * 13, 16), "the table, and the ceiling");
        assert!(said.contains("a script of 10 said characters"), "{said}");
        assert!(said.contains("a transcript of 12"), "{said}");
        assert!(said.contains("143 cells"), "{said}");
        assert!(said.contains("at most 16"), "{said}");
    }

    #[test]
    fn three_hundred_characters_each_are_refused_rather_than_run() {
        // The same refusal at the size that would have cost a hundred
        // megabytes: answered at once, with the table it would have needed.
        let limits = Limits {
            max_cells: 1_000,
            ..Limits::default()
        };
        let refused = compare(&"甲".repeat(300), &transcript(&"乙".repeat(300)), limits)
            .expect_err("too big");
        let said = refused.to_string();
        assert!(said.contains("90601"), "the size it would need: {said}");
        assert!(said.contains("1000"), "the size it allows: {said}");
    }

    #[test]
    fn the_summary_reads_one_line_a_finding_and_says_what_was_compared() {
        let report = report("大家好，呃，今天聊剪辑。", "大家好，今天聊剪辑。");
        assert_eq!(report.summary.lines.len(), 1, "{:?}", report.summary.lines);
        assert!(
            report.summary.lines[0].starts_with("missing"),
            "{:?}",
            report.summary.lines[0]
        );
        assert!(report.summary.lines[0].contains("呃"));
        assert!(!report.summary.notes.is_empty());
    }
}
