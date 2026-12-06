// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The editorial cut: "delete these characters" said once, and heard on the
//! picture, the voice track and the subtitles together, as one step of undo.
//!
//! The review tools work on the character-timed [`Transcript`] 3.4 delivers
//! and on the silence, pause and breath candidates 3.5 derives from it. This
//! crate is the next thing along that line: it takes a *selection* - a range of
//! characters, a handful of candidates, or the characters to keep - and turns
//! it into one **batch of document commands** that takes the selected speech
//! out of the timeline, plus a summary a person can read back.
//!
//! Nothing here touches a file, a model or the network. A [`Snapshot`] of the
//! timeline is handed in, a [`Plan`] is handed back, and the only effect the
//! plan has is the [`Command`]s in it: [`Plan::batch`] is one
//! [`Command::Batch`], which `commands::run` makes as one transaction and
//! [`History`] records as one step, so a cut is undone by one undo - the
//! document goes back to the snapshot it was planned from, byte for byte.
//!
//! [`History`]: concat_doc::History
//!
//! # What a cut is
//!
//! A selection resolves to a list of spans on the transcript's own clock, and
//! every span is moved to the timeline through the anchor clip - the clip the
//! transcript was made from - because that is the only place the two clocks
//! meet. A span is turned into ticks once, and every command after that names
//! ticks, so nothing rounds twice.
//!
//! - A cut begins on a character's `start_ms` and ends on a character's
//!   `end_ms`: never inside a character, because a character cut in half is a
//!   syllable cut in half.
//! - A cut asked for by candidate uses the candidate's `suggested` span, which
//!   3.5 already put inside the candidate, inside its sentence, rounded to the
//!   millisecond. A breath therefore gives up the hole it sits in, not the
//!   words on either side of it.
//! - A span that reaches past the ends of the anchor clip is clipped to them
//!   and reported as clipped, rather than being refused: a person who selects
//!   the first sentence of a clip and the silence before it means the silence
//!   there is.
//!
//! # The lanes it moves together
//!
//! Every lane named in the snapshot is cut at the same ticks, in this order
//! within one span:
//!
//! - the caption lane first, by hand: a cue that the cut runs through keeps its
//!   remaining characters and its remaining words are timed again, so what is
//!   left of it still sits over the speech that is left of it;
//! - then the picture and the voice lane, in the shape the commands make
//!   possible: the clip the cut ends in is split there, the pieces wholly
//!   inside the cut are removed with a ripple, and the clip the cut begins in
//!   is trimmed back to where the cut begins, also with a ripple.
//!
//! That last trim is what carries the whole lane into place. A ripple closes up
//! by what was taken, so the pieces a split left - whose ids a plan cannot know,
//! since they are minted when the batch runs - are moved by the same ripple that
//! trims the clip before them, and the arithmetic comes out at the length that
//! was cut: what was taken from the middle of one clip, what was taken from the
//! pieces inside the cut, and the trim that closes the gap all add up to the
//! span, on every lane. Nothing is left half cut: a lane that does not cover the
//! span is refused by name before any command is made ([`Fail::Uncovered`]).
//!
//! # Why no new command
//!
//! [`Batch`](Command::Batch) with [`SplitClips`](Command::SplitClips),
//! [`RemoveClips`](Command::RemoveClips), [`TrimClip`](Command::TrimClip),
//! [`MoveClips`](Command::MoveClips) and [`UpdateClip`](Command::UpdateClip)
//! says everything a cut is, so nothing was added to the document: a cut is the
//! edit those commands already mean, said in one step. The one thing this crate
//! has to be careful about is that a command cannot name an id a split has not
//! minted yet, and the order above - split, remove, then a trim whose ripple
//! carries the tail - is exactly that care taken.
//!
//! # The read-through
//!
//! Beside the cut sits the other half of reviewing a read-aloud: the script the
//! person read from, held against what the transcript says was heard.
//! [`script::compare`] names what the voice skipped ([`Kind::Missing`]), what it
//! said that the script did not ([`Kind::Extra`]), the halves said twice
//! ([`Kind::Restarted`]), and the phrases the script repeats on purpose
//! ([`Kind::RepeatedInScript`]) - a parallel clause and not a stutter, so it is
//! reported as exactly that and never as something the voice added.
//!
//! It moves nothing and writes nothing. A finding is a place in the script (or in
//! the transcript, for what was said), an optional time, and the matched stretches
//! either side of it ([`Anchor`]); where the finding is about words nobody said,
//! `time` is `None` and the crate refuses to invent one, because a cut built on it
//! would land in the wrong place. The item's counts and its one-line-each reading
//! are in [`script::Summary`], which is not re-exported here: this crate's
//! [`Summary`] is the cut's.
//!
//! # The pace a snapshot refuses
//!
//! A cut turns the transcript's milliseconds into timeline ticks by adding them to
//! the anchor clip's start, which is only right while the anchor plays its source
//! at its own speed. [`Snapshot::of`] therefore reads the anchor's time map and
//! refuses anything that is not a plain 1× ([`Fail::NotAPlainPace`]) instead of
//! planning a cut on ticks that moved under it.
//!
//! # The linkage
//!
//! A sequence with its linkage on moves every other lane when the main lane is
//! closed up, and this crate's whole point is to say which lane moves where, by
//! how much, itself. The two cannot both be true, so a linked snapshot is
//! refused ([`Fail::Linked`]) with the one command that turns it off. A cut is
//! then a ripple on each lane it names, and the lanes it does not name stay
//! where they are - which is what the person is asking for.
//!
//! ```
//! use concat_doc::commands::Command;
//! use vedit_editorial::{Role, Selection, Snapshot};
//! # use concat_doc::model::Title;
//! # use vedit_speech::Transcript;
//! # fn example(snapshot: &Snapshot, transcript: &Transcript) {
//! let request = vedit_editorial::Request {
//!     snapshot,
//!     transcript,
//!     selection: &Selection::Chars { from: 0, to: 2 },
//!     candidates: &[],
//! };
//! // A plan is one batch, and a batch is one step of undo.
//! let plan = vedit_editorial::plan(&request).expect("the lanes cover the cut");
//! assert!(matches!(plan.batch(), Command::Batch { .. }));
//! # let _ = (Role::Picture, Title::default());
//! # let _ = (Role::Picture, Title::default());
//! # }
//! ```
//!
//! # The review notes
//!
//! The other half of reviewing a read-aloud is what a person says about the
//! picture, and it is not an edit: [`review`] is the notes written down in a
//! file of their own in the project's folder - a sidecar, beside the document
//! and never in it - the ids they are known by, and the judgement of which of
//! them point at material that is not there any more. It produces no command
//! either: a note is something somebody wrote, not something that happened to
//! the timeline.

#![forbid(unsafe_code)]

mod ask;
mod captions;
mod plan;
mod snapshot;

pub use ask::Selection;
pub use plan::{CaptionChange, Cut, Fail, LaneCut, Pace, Plan, Request, Summary, plan};
pub use script::{Anchor, Item, Kind, Limits, Report, compare};
pub use snapshot::{Clip, Lane, Role, Snapshot};
pub use vedit_speech::candidates::Span;

// Public rather than re-exported at the root: this module's `Summary` shares a
// name with the cut's, and `vedit_speech::Span` already has the root's.
pub mod script;
// Public and not re-exported: `suggest` and `apply` are the word list's own
// words, and `Fail` here would collide with the cut's at the root.
pub mod vocab;
// Public and not re-exported, for the same reason: this is the sidecar's own
// vocabulary - its file name, its format, its `Fail` - and the API is its only
// caller.
pub mod review;
