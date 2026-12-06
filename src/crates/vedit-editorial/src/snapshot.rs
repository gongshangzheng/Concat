// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The timeline a cut is planned against, as it stands.
//!
//! A plan cannot read the document - it is a pure function of what it is
//! handed - so the caller copies what a cut needs to know out of the model and
//! into a [`Snapshot`]: the sequence, whether its lanes are linked, the clip the
//! transcript was made from, and every lane a cut could touch, with the clips
//! on it and where they are. Nothing here is a second copy of the document: it
//! is the same ticks and the same ids, and the commands a plan makes name those
//! ids.

use concat_doc::model::{ItemId, LaneId, LinkKind, Model, SequenceId, Title};
use concat_doc::time::{Tick, TickLen};

use crate::plan::Fail;

/// What a lane is to a cut.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Role {
    /// The lane the transcript's sound plays on, or the picture beside it: cut
    /// by splitting, removing and closing up, exactly as the words were said.
    Picture,
    /// A voice track - detached sound, a second microphone, a read-aloud laid
    /// under the picture: cut at the same ticks, so it stays on the frames it
    /// was placed against.
    Voice,
    /// A caption lane: the words inside the cut come out of the cue, and what is
    /// left of the cue is timed again over what is left of the speech.
    Caption,
    /// Not part of the cut. A plan never names it.
    Other,
}

impl Role {
    /// Whether a cut splits and closes this lane up.
    pub fn cut_by_ripple(self) -> bool {
        matches!(self, Role::Picture | Role::Voice)
    }
}

/// One clip, as the cut needs it.
#[derive(Clone, PartialEq, Debug)]
pub struct Clip {
    /// The clip: what a command names.
    pub item: ItemId,
    /// Where it starts on the timeline.
    pub start: Tick,
    /// How long it is on the timeline.
    pub len: TickLen,
    /// The content tick its window begins at. A caption's words are timed from
    /// `start - offset`.
    pub offset: Tick,
    /// A caption cue's words and look, when it is one; `None` for everything
    /// else, a cue with no title (a shape laid on a caption lane) included.
    pub title: Option<Title>,
}

impl Clip {
    /// Where it ends on the timeline.
    pub fn end(&self) -> Tick {
        self.start + self.len
    }

    /// Whether it shows any of the timeline in `[from, to)`.
    pub fn overlaps(&self, from: Tick, to: Tick) -> bool {
        self.start < to && from < self.end()
    }

    /// The tick its content zero sits at: the instant its words are timed from.
    pub fn zero(&self) -> Tick {
        self.start - (self.offset - Tick::ZERO)
    }
}

/// A lane of the sequence, and the clips on it.
///
/// The clips are kept in time order and never overlap, which the document
/// guarantees and [`Snapshot::lanes`]' callers are expected to have copied
/// faithfully.
#[derive(Clone, PartialEq, Debug)]
pub struct Lane {
    /// The lane.
    pub lane: LaneId,
    /// What it is to a cut.
    pub role: Role,
    /// Its clips, earliest first.
    pub clips: Vec<Clip>,
}

impl Lane {
    /// The span the clip plays over, as the transcript's clock counts through
    /// it: its own, and every piece after it that plays on where the one before
    /// ended - the same lane, the content carrying on - which is what a split
    /// leaves behind.
    ///
    /// A cut is clipped to this, not to the one piece the anchor names, because
    /// a transcript made before a split still covers what all the pieces of the
    /// clip play.
    pub fn reach_of(&self, clip: &Clip) -> (Tick, Tick) {
        let mut end = clip.end();
        let mut content_end = clip.offset.get() + clip.len.get();
        let after: Vec<&Clip> = self
            .clips
            .iter()
            .filter(|piece| piece.item != clip.item && piece.start >= clip.end())
            .collect();
        for piece in after {
            if piece.start != end || piece.offset.get() != content_end {
                break;
            }
            end = piece.end();
            content_end = piece.offset.get() + piece.len.get();
        }
        (clip.start, end)
    }

    /// The clips on it that show any of `[from, to)`, earliest first.
    pub fn between(&self, from: Tick, to: Tick) -> Vec<&Clip> {
        self.clips
            .iter()
            .filter(|clip| clip.overlaps(from, to))
            .collect()
    }
}

/// A sequence as it stands, and the lanes a cut may name.
#[derive(Clone, PartialEq, Debug)]
pub struct Snapshot {
    /// The sequence.
    pub sequence: SequenceId,
    /// Whether the sequence's linkage is on. A cut requires it off: see the
    /// crate's documentation, and [`Fail::Linked`](crate::Fail::Linked).
    pub linkage: bool,
    /// The clip the transcript was made from: the only place the transcript's
    /// millisecond clock and the timeline's ticks meet.
    pub anchor: ItemId,
    /// Every lane a cut could touch, the lowest on the sequence first, as
    /// `sequence.lanes` orders them.
    pub lanes: Vec<Lane>,
}

impl Snapshot {
    /// The snapshot of an open document, for a cut anchored on one of its clips.
    ///
    /// Every lane of the sequence is copied, lowest first, and each is given the
    /// role a cut reads it as:
    ///
    /// - a caption lane, when the lane holds a caption look, because that is
    ///   what `placeCaptions` makes of a lane and nothing else does;
    /// - the picture, on the lane the anchor clip is on;
    /// - the voice, on a lane the caller named in `linked`, and on a lane holding
    ///   a sound detached from the anchor (see `detachAudio`) - the sound that
    ///   was cut from the picture and is still on the same frames;
    /// - and nothing to a cut, on every other lane.
    ///
    /// The linkage is read from the sequence rather than guessed, because a cut
    /// refuses a linked timeline: see [`Fail::Linked`](crate::Fail::Linked).
    pub fn of(
        model: &Model,
        sequence: SequenceId,
        anchor: ItemId,
        linked: &[LaneId],
    ) -> Result<Snapshot, Fail> {
        if !model.items.contains(anchor) {
            return Err(Fail::NoAnchor { item: anchor });
        }
        let Some(sequence_row) = model.sequences.get(sequence) else {
            return Err(Fail::NoSequence { sequence });
        };
        let linkage = sequence_row.linkage;
        let order: Vec<LaneId> = model
            .lanes
            .index()
            .of(sequence)
            .map(|(lane, _)| lane)
            .collect();
        let mut lanes = Vec::with_capacity(order.len());
        for lane_id in order {
            let Some(lane) = model.lanes.get(lane_id) else {
                continue;
            };
            let mut clips = Vec::new();
            let mut holds_anchor = false;
            let mut sounds_anchor = false;
            for (item_id, _, _) in model.items.index().on_lane(lane_id) {
                let Some(item) = model.items.get(item_id) else {
                    continue;
                };
                holds_anchor |= item_id == anchor;
                sounds_anchor |= item
                    .link
                    .as_ref()
                    .is_some_and(|link| link.kind == LinkKind::SoundOf && link.to == anchor);
                clips.push(Clip {
                    item: item_id,
                    start: item.start,
                    len: item.len,
                    offset: item.offset,
                    title: match &item.content {
                        concat_doc::model::Content::Title(title) => Some(title.clone()),
                        _ => None,
                    },
                });
            }
            clips.sort_by_key(|clip| clip.start);
            let role = if lane.captions.is_some() {
                Role::Caption
            } else if holds_anchor {
                Role::Picture
            } else if sounds_anchor || linked.contains(&lane_id) {
                Role::Voice
            } else {
                Role::Other
            };
            lanes.push(Lane {
                lane: lane_id,
                role,
                clips,
            });
        }
        Ok(Snapshot {
            sequence,
            linkage,
            anchor,
            lanes,
        })
    }

    /// The lane the anchor clip is on, and the clip itself.
    pub fn anchor_clip(&self) -> Option<(&Lane, &Clip)> {
        self.lanes.iter().find_map(|lane| {
            lane.clips
                .iter()
                .find(|clip| clip.item == self.anchor)
                .map(|clip| (lane, clip))
        })
    }

    /// The lanes a cut splits and closes up: every one it was told about,
    /// whether or not the cut reaches it.
    pub fn ripple_lanes(&self) -> impl Iterator<Item = &Lane> {
        self.lanes.iter().filter(|lane| lane.role.cut_by_ripple())
    }

    /// The lanes a cut takes words out of.
    pub fn caption_lanes(&self) -> impl Iterator<Item = &Lane> {
        self.lanes.iter().filter(|lane| lane.role == Role::Caption)
    }
}
