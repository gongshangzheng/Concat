// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The plan: a selection and a timeline, and the batch that takes it out.
//!
//! One function, [`plan`], and everything it needs is handed in. What comes
//! back is a [`Plan`] - the commands, in the order they must run, and a summary
//! of what they do - and nothing else: the caller applies the batch through the
//! document's own `commands::run`, so a cut is one transaction and one step of
//! undo without this crate ever holding a draft.
//!
//! # The order the commands are in
//!
//! 1. The captions, by hand. A cue the cut runs through keeps what is left of
//!    its characters and has its words timed again; moving or trimming a cue is
//!    what tells the document the cue was placed by hand, so the pass that keeps
//!    heard captions on their clip (see `concat_doc`'s `follow_heard`) leaves it
//!    where this plan put it.
//! 2. The picture and the voice, right to left. A lane closes up by what was
//!    taken from it, so a cut to the right of another would move the ticks the
//!    second one is named in; planning them from the last to the first keeps
//!    every tick in the timeline the snapshot was taken from.
//!
//! Within one span on one lane:
//!
//! - split the clip the span ends in, at its end, so the piece after it can be
//!   kept and the pieces inside it can be named;
//! - remove every piece the span covers whole, closing the lane up behind them;
//! - trim the clip the span begins in back to the span's start, also closing up,
//!   which moves the tail a split just made - a piece whose id this plan cannot
//!   know - into place with everything else after it.
//!
//! The three together take exactly the span's length out of the lane, wherever
//! the span falls in it: inside one clip, across two, or across all of them.

use concat_doc::commands::{ClipMove, Command, Edge, ItemPatch, MIN_LEN};
use concat_doc::model::ItemId;
use concat_doc::time::{TICKS_PER_SECOND, Tick, TickDur, TickLen};
use vedit_speech::Transcript;
use vedit_speech::candidates::Candidate;

use crate::ask::Selection;
use crate::captions;
use crate::snapshot::{Clip, Lane, Role, Snapshot};

/// Everything a cut is planned from.
pub struct Request<'a> {
    /// The timeline as it stands.
    pub snapshot: &'a Snapshot,
    /// The transcript the selection is said in, and the clock the anchor clip
    /// shows.
    pub transcript: &'a Transcript,
    /// What to take out.
    pub selection: &'a Selection,
    /// The candidates [`Selection::Candidates`] counts into; empty otherwise.
    pub candidates: &'a [Candidate],
}

/// One batch, and what it does.
#[derive(Clone, PartialEq, Debug)]
pub struct Plan {
    /// The commands, in the order they must run: the contents of one
    /// [`Command::Batch`].
    pub commands: Vec<Command>,
    /// What they do, for a person and for the API's reply.
    pub summary: Summary,
}

impl Plan {
    /// The whole cut as one command: one transaction, one step of undo.
    pub fn batch(&self) -> Command {
        Command::Batch {
            commands: self.commands.clone(),
        }
    }
}

/// What a plan does, in the terms a person reads it in.
#[derive(Clone, PartialEq, Debug)]
pub struct Summary {
    /// The clip the transcript was made from.
    pub anchor: ItemId,
    /// The cuts, in time order, with the characters each takes out.
    pub cuts: Vec<Cut>,
    /// How much of the timeline they take out: the sum of their lengths.
    pub removed: TickDur,
    /// Where the longest lane ended before the cut.
    pub before: Tick,
    /// Where it ends after it.
    pub after: Tick,
    /// Each lane a cut split, trimmed or closed up.
    pub lanes: Vec<LaneCut>,
    /// Each caption cue the cut changed.
    pub captions: Vec<CaptionChange>,
    /// One line per cut: where, how long, and what was said there.
    pub lines: Vec<String>,
    /// One line per command, in the same order, saying why it is there.
    pub notes: Vec<String>,
}

/// One stretch of the timeline taken out.
#[derive(Clone, PartialEq, Debug)]
pub struct Cut {
    /// Where it starts on the timeline.
    pub start: Tick,
    /// Where it ends.
    pub end: Tick,
    /// The characters it takes out of the transcript.
    pub text: String,
}

impl Cut {
    /// How long it is.
    pub fn len(&self) -> TickLen {
        TickLen::new(self.end.get() - self.start.get()).unwrap_or(TickLen::ONE)
    }

    /// Whether it is no length at all, which no plan makes one of.
    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }
}

/// What a cut did to one lane.
#[derive(Clone, PartialEq, Debug)]
pub struct LaneCut {
    /// The lane.
    pub lane: concat_doc::model::LaneId,
    /// The clips it took out whole.
    pub removed: Vec<ItemId>,
    /// The clip it trimmed back to where a cut begins, if one was in the way.
    pub trimmed: Option<ItemId>,
}

/// What a cut did to one caption cue.
#[derive(Clone, PartialEq, Debug)]
pub struct CaptionChange {
    /// The cue.
    pub item: ItemId,
    /// What it said before, and what it says now; the second is empty when the
    /// cue went.
    pub was: String,
    /// The words it has left.
    pub now: String,
    /// How many characters the cut took out of it.
    pub removed: usize,
    /// Where it starts now, and how long it is.
    pub start: Tick,
    /// How long it is now.
    pub len: TickLen,
    /// Whether it went entirely.
    pub gone: bool,
}

/// Why a cut was not planned. Nothing is made when one of these is returned.
#[derive(Debug, thiserror::Error)]
pub enum Fail {
    /// The anchor clip does not play at its own pace.
    ///
    /// A cut takes the transcript's milliseconds as ticks on the timeline, which
    /// is only true of a clip playing at its own speed: at any other pace the
    /// same millisecond is a different tick, and one that moved under the cut.
    #[error(
        "clip {item} does not play at its own pace: {pace}. A cut takes the transcript's \
         milliseconds as ticks on the timeline, which is only true of a clip playing at 1×. Put \
         the clip back to its own speed (setClipSpeed), or cut a clip that plays at its own pace"
    )]
    NotAPlainPace {
        /// The clip that does not.
        item: ItemId,
        /// How fast it plays.
        pace: Pace,
    },
    /// The two texts a read-through compares are too long to align in one pass.
    #[error(
        "comparing a script of {script} said characters with a transcript of {heard} needs a \
         table of {cells} cells, and this comparison builds at most {max}. Compare the script one \
         take at a time, or raise the limit"
    )]
    TooLongToCompare {
        /// The script's said characters.
        script: usize,
        /// The transcript's.
        heard: usize,
        /// The table it would need.
        cells: usize,
        /// The table the comparison allows.
        max: usize,
    },
    /// The sequence's lanes are linked, and a cut says where each lane goes
    /// itself.
    #[error(
        "timeline {sequence} has its linkage on: a cut moves every lane it names by as much as it \
         takes out of it, and a linked timeline would move the other lanes as well. Turn the \
         linkage off (setTimelineLinkage) before cutting, or the cut and the linkage would each \
         move the same lane"
    )]
    Linked {
        /// The sequence whose linkage is on.
        sequence: concat_doc::model::SequenceId,
    },
    /// The snapshot does not hold the clip the transcript was made from.
    #[error("no clip {item} in the timeline this cut was planned from")]
    NoAnchor {
        /// The clip that is missing.
        item: ItemId,
    },
    /// The snapshot names a timeline the document does not have.
    #[error("no timeline {sequence} in this project")]
    NoSequence {
        /// The sequence that is missing.
        sequence: concat_doc::model::SequenceId,
    },
    /// A range of characters past the end of the transcript, or empty.
    #[error(
        "characters {from} to {to} are not a run of the {chars} in this transcript, counting from \
         zero"
    )]
    CharsOutOfRange {
        /// The first character asked for.
        from: usize,
        /// One past the last.
        to: usize,
        /// How many the transcript has.
        chars: usize,
    },
    /// A candidate index past the end of the list.
    #[error("candidate {index} of the {candidates} offered is not one of them, counting from zero")]
    CandidateOutOfRange {
        /// The index asked for.
        index: usize,
        /// How many were offered.
        candidates: usize,
    },
    /// Nothing would be taken out.
    #[error("there is nothing to delete: {why}")]
    NothingToDelete {
        /// Why nothing would be.
        why: &'static str,
    },
    /// A selection whose times are not numbers.
    #[error("{ms} ms is not a time")]
    NotATime {
        /// The number that is not a time.
        ms: f64,
    },
    /// A lane the cut was told about does not reach across it, so cutting it
    /// would leave a piece of it behind the others.
    #[error(
        "lane {lane} has nothing of its own at {at}: the cut runs across it, and closing it up \
         would move what follows by less than the other lanes. Cut a lane that holds the whole \
         stretch, or leave this one out of the cut"
    )]
    Uncovered {
        /// The lane.
        lane: concat_doc::model::LaneId,
        /// Where its clips stop covering the cut: on the timeline.
        at: Tick,
    },
    /// A cut that would leave a piece shorter than a frame beside it.
    #[error(
        "the cut at {at} on lane {lane} leaves a sixtieth of a second or less between it and the \
         edge of a clip, which is shorter than the piece a split can leave beside a cut. Move the \
         cut, or take the whole clip's worth"
    )]
    NearAClipEdge {
        /// The lane.
        lane: concat_doc::model::LaneId,
        /// Where the cut meets the clip's edge.
        at: Tick,
    },
}

/// How fast a clip plays, as a cut sees it.
///
/// The one pace a cut can plan on is the clip's own: what a transcript says was
/// said at 900 ms is at tick 900 only if the clip plays its source one tick per
/// tick of the timeline.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Pace {
    /// One speed throughout, in source ticks per content tick.
    Constant(f64),
    /// A speed curve: the pace changes over the clip, so no one number is it.
    Curve,
    /// A map this build cannot read, so its pace is not known either.
    Unreadable,
}

impl Pace {
    /// Whether a clip playing at it is playing at its own pace, which is the only
    /// pace a cut can plan on.
    pub fn is_own(&self) -> bool {
        matches!(self, Pace::Constant(speed) if *speed == 1.0)
    }
}

impl std::fmt::Display for Pace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Rounded to the thousandth, so a pace that came from a measured
            // duration reads as the number a person knows it by rather than as a
            // fraction's decimal expansion.
            Pace::Constant(speed) => {
                let rounded = (*speed * 1000.0).round() / 1000.0;
                write!(f, "{rounded}×")
            }
            Pace::Curve => write!(f, "a speed curve, not one speed"),
            Pace::Unreadable => write!(f, "a speed map this build cannot read"),
        }
    }
}

/// Plans the cut: the batch that makes it, and the summary that says what it
/// did.
pub fn plan(request: &Request<'_>) -> Result<Plan, Fail> {
    let snapshot = request.snapshot;
    if snapshot.linkage {
        return Err(Fail::Linked {
            sequence: snapshot.sequence,
        });
    }
    let (anchor_lane, anchor) = snapshot.anchor_clip().ok_or(Fail::NoAnchor {
        item: snapshot.anchor,
    })?;
    let (anchor, reach) = (anchor.clone(), anchor_lane.reach_of(anchor));
    let cuts = cuts(request, &anchor, reach.1)?;
    let mut commands: Vec<Command> = Vec::new();
    let mut notes: Vec<String> = Vec::new();

    // The captions first: a cue moved or trimmed while its clip stayed where it
    // was is a cue placed by hand, which is what a cut makes of one.
    let mut caption_changes = Vec::new();
    for lane in snapshot.caption_lanes() {
        for clip in &lane.clips {
            let Some(change) = cut_caption(
                lane,
                clip,
                request.transcript,
                anchor.start,
                &cuts,
                &mut commands,
                &mut notes,
            ) else {
                continue;
            };
            caption_changes.push(change);
        }
    }

    // Then the picture and the voice, from the last cut to the first.
    let mut lane_cuts = Vec::new();
    for lane in snapshot.ripple_lanes() {
        let mut removed = Vec::new();
        let mut trimmed = None;
        for (lo, hi) in cuts.iter().rev() {
            cut_lane(
                lane,
                *lo,
                *hi,
                &mut commands,
                &mut notes,
                &mut removed,
                &mut trimmed,
            )?;
        }
        if !removed.is_empty() || trimmed.is_some() {
            lane_cuts.push(LaneCut {
                lane: lane.lane,
                removed,
                trimmed,
            });
        }
    }

    let removed: i64 = cuts.iter().map(|(lo, hi)| hi.get() - lo.get()).sum();
    let before = snapshot
        .lanes
        .iter()
        .filter_map(|lane| lane.clips.iter().map(Clip::end).max())
        .max()
        .unwrap_or(Tick::ZERO);
    let after = snapshot
        .lanes
        .iter()
        .filter_map(|lane| {
            // A lane the cut does not name stays where it is, and so does its
            // end; one that is cut ends where the cuts before it leave it.
            let moved = lane.role != Role::Other;
            lane.clips
                .iter()
                .map(|clip| {
                    if moved {
                        trimmed_to(clip.end(), &cuts)
                    } else {
                        clip.end()
                    }
                })
                .max()
        })
        .max()
        .unwrap_or(Tick::ZERO);
    let cuts: Vec<Cut> = cuts
        .iter()
        .map(|(lo, hi)| Cut {
            start: *lo,
            end: *hi,
            text: said_between(request.transcript, anchor.start, *lo, *hi),
        })
        .collect();
    let lines = cuts
        .iter()
        .map(|cut| {
            format!(
                "{:.3}s to {:.3}s, {:.0} ms: {}",
                cut.start.display_seconds(),
                cut.end.display_seconds(),
                (cut.end.get() - cut.start.get()) as f64 * 1000.0 / TICKS_PER_SECOND as f64,
                cut.text
            )
        })
        .collect();
    Ok(Plan {
        commands,
        summary: Summary {
            anchor: anchor.item,
            cuts,
            removed: TickDur::new(removed),
            before,
            after,
            lanes: lane_cuts,
            captions: caption_changes,
            lines,
            notes,
        },
    })
}

/// The cuts, in ticks, in time order, clipped to what the clip the transcript
/// came from plays.
fn cuts(request: &Request<'_>, anchor: &Clip, reach_end: Tick) -> Result<Vec<(Tick, Tick)>, Fail> {
    let spans = request
        .selection
        .resolve(request.transcript, request.candidates)?;
    let mut cuts: Vec<(Tick, Tick)> = Vec::new();
    for span in spans {
        let (Some(from), Some(to)) = (ticks_at(span.start_ms), ticks_at(span.end_ms)) else {
            return Err(Fail::NotATime { ms: span.start_ms });
        };
        // The transcript's clock is the anchor clip's: the tick a time is said
        // at is the clip's start plus how far into it the time is.
        let lo = Tick::new(anchor.start.get() + from.get()).max(anchor.start);
        let hi = Tick::new(anchor.start.get() + to.get()).min(reach_end);
        if hi > lo {
            cuts.push((lo, hi));
        }
    }
    cuts.sort();
    let mut merged: Vec<(Tick, Tick)> = Vec::with_capacity(cuts.len());
    for (lo, hi) in cuts {
        match merged.last_mut() {
            Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
            _ => merged.push((lo, hi)),
        }
    }
    if merged.is_empty() {
        return Err(Fail::NothingToDelete {
            why: "everything selected is past the ends of the clip the transcript came from",
        });
    }
    Ok(merged)
}

/// One cut on one lane: split at its end, remove what it covers whole, and trim
/// back to its start, both of them closing the lane up.
fn cut_lane(
    lane: &Lane,
    lo: Tick,
    hi: Tick,
    commands: &mut Vec<Command>,
    notes: &mut Vec<String>,
    removed: &mut Vec<ItemId>,
    trimmed: &mut Option<ItemId>,
) -> Result<(), Fail> {
    let pieces = lane.between(lo, hi);
    if pieces.is_empty() {
        // Nothing of this lane is here: it is not part of the cut, which is what
        // a lane with no voice track on it is.
        return Ok(());
    }
    let mut at = lo;
    for piece in &pieces {
        if piece.start > at {
            return Err(Fail::Uncovered {
                lane: lane.lane,
                at,
            });
        }
        at = at.max(piece.end());
    }
    if at < hi {
        return Err(Fail::Uncovered {
            lane: lane.lane,
            at,
        });
    }
    let last = *pieces.last().expect("the lane holds a piece here");
    // The piece the cut ends in, split at its end: what is after the cut keeps
    // its id from the split, and what is inside is the head, which keeps the
    // clip's own.
    let split = last.start < hi && hi < last.end() && {
        if cannot_split(hi.get() - last.start.get()) || cannot_split(last.end().get() - hi.get()) {
            return Err(Fail::NearAClipEdge {
                lane: lane.lane,
                at: hi,
            });
        }
        true
    };
    if split {
        commands.push(Command::SplitClips {
            items: vec![last.item],
            at: hi,
        });
        notes.push(format!(
            "split {} at {:.3}s, where the cut ends, so what follows it stays and what is inside \
             it can be named",
            last.item,
            hi.display_seconds()
        ));
    }
    let inside: Vec<ItemId> = pieces
        .iter()
        .filter(|piece| piece.start >= lo)
        .map(|piece| piece.item)
        .collect();
    let head = pieces
        .iter()
        .find(|piece| piece.start < lo && lo < piece.end())
        .copied();
    if let Some(head) = head {
        if too_short(lo.get() - head.start.get()) {
            return Err(Fail::NearAClipEdge {
                lane: lane.lane,
                at: lo,
            });
        }
    }
    if !inside.is_empty() {
        commands.push(Command::RemoveClips {
            items: inside.clone(),
            ripple: true,
        });
        notes.push(format!(
            "take {:.3}s to {:.3}s off lane {}: {} piece(s) the cut covers whole, closing the lane \
             up behind them",
            lo.display_seconds(),
            hi.display_seconds(),
            lane.lane,
            inside.len()
        ));
        removed.extend(inside);
    }
    if let Some(head) = head {
        // The clip kept its id through the split, so where its window now ends
        // is where the cut ends.
        let ends = if split && head.item == last.item {
            hi
        } else {
            head.end()
        };
        commands.push(Command::TrimClip {
            item: head.item,
            edge: Edge::Tail,
            delta: TickDur::new(lo.get() - ends.get()),
            ripple: true,
        });
        notes.push(format!(
            "trim {} back to {:.3}s: {:.3}s comes off it, and the lane closes up by as much, which \
             is what moves the piece after it - and nothing of the lane is left behind",
            head.item,
            lo.display_seconds(),
            (ends.get() - lo.get()) as f64 / TICKS_PER_SECOND as f64
        ));
        *trimmed = Some(head.item);
    }
    Ok(())
}

/// One caption cue: its characters, what is left of them, and the three commands
/// that say so.
fn cut_caption(
    lane: &Lane,
    clip: &Clip,
    transcript: &Transcript,
    anchor: Tick,
    cuts: &[(Tick, Tick)],
    commands: &mut Vec<Command>,
    notes: &mut Vec<String>,
) -> Option<CaptionChange> {
    let start = trimmed_to(clip.start, cuts);
    let end = trimmed_to(clip.end(), cuts);
    let span = end.get() - start.get();
    let was = clip
        .title
        .as_ref()
        .map(|title| title.content.clone())
        .unwrap_or_default();
    let left = clip
        .title
        .as_ref()
        .map(|title| captions::left_of(clip, title, transcript, anchor, cuts));
    // A cue with nothing left to show goes, and so does one shorter than a frame:
    // it could not be trimmed to what is left of it, and half a cue over a frame
    // of silence is worse than none.
    let too_short_now = match &left {
        Some(left) => left.is_empty() || span < MIN_LEN.get(),
        None => span < MIN_LEN.get(),
    };
    let cannot_trim = span < clip.len.get() && clip.len.get() <= MIN_LEN.get();
    if too_short_now || cannot_trim || span <= 0 {
        commands.push(Command::RemoveClips {
            items: vec![clip.item],
            ripple: false,
        });
        notes.push(format!(
            "take cue {} away: the cut leaves nothing of it",
            clip.item
        ));
        return Some(CaptionChange {
            item: clip.item,
            was,
            now: String::new(),
            removed: left.as_ref().map_or(0, |left| left.removed),
            start,
            len: TickLen::ONE,
            gone: true,
        });
    }
    let Some(len) = TickLen::new(span) else {
        return None;
    };
    let mut changed = false;
    if start != clip.start {
        commands.push(Command::MoveClips {
            moves: vec![ClipMove {
                item: clip.item,
                start,
                lane: Some(lane.lane),
            }],
        });
        notes.push(format!(
            "move cue {} to {:.3}s: {:.3}s was taken out before it",
            clip.item,
            start.display_seconds(),
            (clip.start.get() - start.get()) as f64 / TICKS_PER_SECOND as f64
        ));
        changed = true;
    }
    if len != clip.len {
        commands.push(Command::TrimClip {
            item: clip.item,
            edge: Edge::Tail,
            delta: TickDur::new(len.get() - clip.len.get()),
            ripple: false,
        });
        notes.push(format!(
            "shorten cue {} to {:.3}s: the voice under it now ends there",
            clip.item,
            (start + len).display_seconds()
        ));
        changed = true;
    }
    let mut now = was.clone();
    if let Some(left) = &left {
        // What was cut out of the cue can be silence, and then its characters
        // are the ones they were and only the cue got shorter - but the words
        // said after the silence are timed where the cue used to be, so they
        // are timed again even though the text is unchanged.
        let timed_again = clip
            .title
            .as_ref()
            .is_some_and(|title| title.words != left.words);
        if left.text != was || timed_again {
            let mut title = clip.title.clone().expect("a cue with a title");
            if left.text.chars().count() != was.chars().count() {
                // The runs are character ranges, and the characters have moved.
                title.runs.clear();
            }
            title.content = left.text.clone();
            title.words = left.words.clone();
            commands.push(Command::UpdateClip {
                item: clip.item,
                patch: ItemPatch {
                    title: Some(title),
                    ..ItemPatch::default()
                },
            });
            if left.text == was {
                notes.push(format!(
                    "cue {} is timed again over what is left of it: what was cut out of it was \
                     silence, and its words still ended where it used to",
                    clip.item
                ));
            } else {
                notes.push(format!(
                    "cue {} now says {:?}: {} of its characters were cut, and the ones left are \
                     timed again over what is left of the speech",
                    clip.item, left.text, left.removed
                ));
            }
            now = left.text.clone();
            changed = true;
        }
    }
    if !changed {
        return None;
    }
    Some(CaptionChange {
        item: clip.item,
        was,
        now,
        removed: left.as_ref().map_or(0, |left| left.removed),
        start,
        len,
        gone: false,
    })
}

/// Where `t` ends up once the cuts before it are closed up.
fn trimmed_to(t: Tick, cuts: &[(Tick, Tick)]) -> Tick {
    let mut at = t;
    for (lo, hi) in cuts {
        if *hi <= t {
            at = at - (*hi - *lo);
        } else if *lo < t {
            at = at - (t - *lo);
        }
    }
    at
}

/// What was said in `[lo, hi)` of the timeline, as the transcript has it.
fn said_between(transcript: &Transcript, anchor: Tick, lo: Tick, hi: Tick) -> String {
    let mut text = String::new();
    for char in &transcript.chars {
        let (Some(from), Some(to)) = (ticks_at(char.start_ms), ticks_at(char.end_ms)) else {
            continue;
        };
        let (from, to) = (
            Tick::new(anchor.get() + from.get()),
            Tick::new(anchor.get() + to.get()),
        );
        // A character with no time of its own - punctuation - belongs to the
        // one before it: it goes when that one goes, which is the instant after
        // the cut's start up to and including its end.
        let inside = if from == to {
            lo < from && from <= hi
        } else {
            lo < to && from < hi
        };
        if inside {
            text.push(char.ch);
        }
    }
    text
}

/// The tick nearest to a number of milliseconds, counted from the anchor clip's
/// start.
fn ticks_at(ms: f64) -> Option<Tick> {
    Tick::from_display_seconds(ms / 1000.0)
}

/// Whether a piece of a clip is shorter than a split or a trim may leave.
fn too_short(ticks: i64) -> bool {
    ticks < MIN_LEN.get()
}

/// Whether a piece of a clip is too short for a split to leave it.
///
/// One tick stricter than [`too_short`], because that is the tick the document
/// itself refuses: `SplitClips` leaves a piece only if it is *longer* than
/// [`MIN_LEN`]. A plan that asked for a split the command then quietly did not
/// make would go on to trim a clip it believed was already cut in two, and take
/// the rest of it off.
fn cannot_split(ticks: i64) -> bool {
    ticks <= MIN_LEN.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cuts(pairs: &[(f64, f64)]) -> Vec<(Tick, Tick)> {
        pairs
            .iter()
            .map(|(lo, hi)| {
                (
                    Tick::new((lo * TICKS_PER_SECOND as f64) as i64),
                    Tick::new((hi * TICKS_PER_SECOND as f64) as i64),
                )
            })
            .collect()
    }

    #[test]
    fn what_is_before_a_cut_stays_where_it_was() {
        let at = Tick::new((TICKS_PER_SECOND / 2) as i64);
        assert_eq!(trimmed_to(at, &cuts(&[(1.0, 2.0)])), at);
    }

    #[test]
    fn what_is_after_a_cut_moves_by_its_length() {
        let at = Tick::new((5 * TICKS_PER_SECOND) as i64);
        let moved = trimmed_to(at, &cuts(&[(1.0, 2.0), (3.0, 3.5)]));
        assert_eq!(moved.display_seconds(), 3.5);
    }

    #[test]
    fn what_a_cut_ends_on_stops_where_the_cut_began() {
        let at = Tick::new((2 * TICKS_PER_SECOND) as i64);
        assert_eq!(trimmed_to(at, &cuts(&[(1.0, 2.0)])).display_seconds(), 1.0);
    }

    #[test]
    fn an_instant_inside_a_cut_moves_to_its_start() {
        let at = Tick::new((1.5 * TICKS_PER_SECOND as f64) as i64);
        let moved = trimmed_to(at, &cuts(&[(1.0, 2.0)]));
        assert_eq!(moved.display_seconds(), 1.0);
    }
}
