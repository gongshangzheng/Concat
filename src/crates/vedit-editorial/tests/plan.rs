// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! A cut, end to end inside the document: what it takes out, what it leaves
//! behind on every lane, and that one undo gives the whole timeline back.
//!
//! Every test builds a real project - a clip, its detached sound and a caption
//! lane where the test needs one - takes a [`Snapshot`] of it, plans a cut
//! against a transcript whose times the test chose, and applies the plan through
//! `commands::run`, which is how the window and the API apply it too.

use concat_doc::commands::{Applied, CaptionEdit, Command, Cue, MIN_LEN, run};
use concat_doc::model::{
    CaptionLook, Content, Item, ItemId, LaneId, Media, MediaId, MediaKind, Model, SequenceId, Size,
    TimedWord,
};
use concat_doc::{
    Budget, Document, Entry as Step, History, Origin, TICKS_PER_SECOND, Tick, TickLen, TypedId,
};
use vedit_editorial::{Request, Role, Selection, Snapshot};
use vedit_speech::candidates::{Candidate, Kind, Span};

type Hist = History<Model, Command, ()>;

const FPS: f64 = 30.0;

fn secs(s: f64) -> Tick {
    Tick::new((s * TICKS_PER_SECOND as f64).round() as i64)
}

fn len(s: f64) -> TickLen {
    TickLen::new((s * TICKS_PER_SECOND as f64).round() as i64).expect("a length")
}

fn seconds(t: Tick) -> f64 {
    t.get() as f64 / TICKS_PER_SECOND as f64
}

fn ms(s: f64) -> f64 {
    (s * 1000.0).round() / 1000.0
}

/// One frame: the tolerance the brief allows a duration to be out by.
fn frame() -> f64 {
    1.0 / FPS
}

/// Runs a command as one step, and checks that undo gives back the document
/// before it and redo the one after.
fn exec(h: &mut Hist, command: Command) -> Applied {
    let before = h.current().clone();
    let outcome = run(&before, &command, Origin(0)).unwrap_or_else(|e| panic!("refused: {e}"));
    let Some(commit) = outcome.commit else {
        return outcome.applied;
    };
    let after = commit.document().clone();
    h.record(commit, Step::new(vec![command], (), ())).unwrap();
    let undone = h.undo().unwrap();
    assert_eq!(undone.document.items, before.items, "undo gives it back");
    let redone = h.redo().unwrap();
    assert_eq!(redone.document.items, after.items, "redo makes it again");
    outcome.applied
}

fn created<I: TypedId>(applied: &Applied) -> I {
    applied.created.unwrap().typed().unwrap()
}

fn m(h: &Hist) -> &Model {
    h.current().tables()
}

/// A transcript of ten characters, one every 200 ms from the clip's start.
fn transcript() -> vedit_speech::Transcript {
    transcript_from(0.0, "一二三四五六七八九十")
}

/// One transcript character said between two instants, in seconds.
fn said(ch: char, from: f64, to: f64) -> vedit_speech::Char {
    vedit_speech::Char {
        ch,
        start_ms: from * 1000.0,
        end_ms: to * 1000.0,
    }
}

/// A pause the analysis would have found, between two instants in seconds.
fn pause(from: f64, to: f64) -> Candidate {
    Candidate {
        kind: Kind::Pause,
        source: Span {
            start_ms: from * 1000.0,
            end_ms: to * 1000.0,
        },
        suggested: Span {
            start_ms: from * 1000.0,
            end_ms: to * 1000.0,
        },
        sentence: 0,
        energy_db: None,
    }
}

fn transcript_from(first_ms: f64, text: &str) -> vedit_speech::Transcript {
    let chars = text
        .chars()
        .enumerate()
        .map(|(index, ch)| vedit_speech::Char {
            ch,
            start_ms: first_ms + index as f64 * 200.0,
            end_ms: first_ms + (index + 1) as f64 * 200.0,
        })
        .collect();
    vedit_speech::Transcript::from_chars(chars).expect("times in order")
}

/// A project with a clip on its main lane, its sound detached onto a lane of
/// its own, and the linkage off - which a cut requires.
struct Project {
    h: Hist,
    clip: ItemId,
    lane: LaneId,
    sequence: SequenceId,
}

fn project() -> Project {
    project_of(20.0, true)
}

fn project_of(seconds_long: f64, has_sound: bool) -> Project {
    let mut h: Hist = History::new(Document::new(), Budget::default());
    let sequence: SequenceId = created(&exec(&mut h, Command::AddTimeline));
    let media: MediaId = created(&exec(
        &mut h,
        Command::AddMedia {
            media: Media {
                path: "talk.mp4".into(),
                name: "talk.mp4".into(),
                kind: MediaKind::Video,
                length: Some(len(seconds_long)),
                size: Size::new(1920, 1080),
                has_sound,
                ..Media::default()
            },
        },
    ));
    let clip: ItemId = created(&exec(
        &mut h,
        Command::AddClipAtFirstFree {
            media,
            start: Tick::ZERO,
        },
    ));
    let lane = m(&h).items.get(clip).expect("the clip").lane;
    exec(
        &mut h,
        Command::SetTimelineLinkage {
            sequence,
            on: false,
        },
    );
    if has_sound {
        exec(&mut h, Command::DetachAudio { item: clip });
    }
    Project {
        h,
        clip,
        lane,
        sequence,
    }
}

impl Project {
    /// The lane the sound detached from the picture is on.
    fn voice(&self) -> Option<LaneId> {
        let model = m(&self.h);
        model
            .items
            .index()
            .tied_to(self.clip)
            .find_map(|id| model.items.get(id).map(|item| item.lane))
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot::of(m(&self.h), self.sequence, self.clip, &[]).expect("a snapshot")
    }

    /// A caption lane with the cues given, and its id.
    fn captions(&mut self, cues: Vec<(f64, f64, &str)>) -> LaneId {
        let cues = cues
            .into_iter()
            .map(|(start, end, words)| {
                let chars = words.chars().count() as u32;
                Cue {
                    start: secs(start),
                    len: len(end - start),
                    words: words.into(),
                    times: vec![TimedWord {
                        start: 0.0,
                        end: end - start,
                        from: 0,
                        to: chars,
                        keyword: false,
                    }],
                    heard: None,
                }
            })
            .collect();
        created(&exec(
            &mut self.h,
            Command::PlaceCaptions {
                cues,
                look: CaptionLook::default(),
                lane: None,
            },
        ))
    }

    /// Plans a cut and applies it as one step of history, giving back the
    /// timeline before it and the one after.
    fn cut(&mut self, selection: &Selection) -> (Model, Model) {
        let transcript = transcript();
        let (before, after, plan) = self.cut_with(&transcript, selection);
        assert!(!plan.commands.is_empty(), "a cut is some commands");
        (before, after)
    }

    fn cut_with(
        &mut self,
        transcript: &vedit_speech::Transcript,
        selection: &Selection,
    ) -> (Model, Model, vedit_editorial::Plan) {
        let snapshot = self.snapshot();
        let request = Request {
            snapshot: &snapshot,
            transcript,
            selection,
            candidates: &[],
        };
        let plan = vedit_editorial::plan(&request).unwrap_or_else(|e| panic!("planned: {e}"));
        let before = m(&self.h).clone();
        let outcome = run(&self.h.current(), &plan.batch(), Origin(0)).expect("the cut lands");
        let commit = outcome.commit.expect("a cut changes something");
        let after = commit.document().tables().clone();
        self.h
            .record(commit, Step::new(vec![plan.batch()], (), ()))
            .unwrap();
        (before, after, plan)
    }

    /// Plans a cut over the candidates given and applies it: what a pause the
    /// analysis found is cut with. The cuts come from the candidates' own
    /// spans, so they are the timeline's ticks and not the transcript's.
    fn cut_with_candidates(
        &mut self,
        transcript: &vedit_speech::Transcript,
        selection: &Selection,
        candidates: &[Candidate],
    ) -> (Model, Model) {
        let snapshot = self.snapshot();
        let request = Request {
            snapshot: &snapshot,
            transcript,
            selection,
            candidates,
        };
        let plan = vedit_editorial::plan(&request).unwrap_or_else(|e| panic!("planned: {e}"));
        let before = m(&self.h).clone();
        let outcome = run(&self.h.current(), &plan.batch(), Origin(0)).expect("the cut lands");
        let commit = outcome.commit.expect("a cut changes something");
        let after = commit.document().tables().clone();
        self.h
            .record(commit, Step::new(vec![plan.batch()], (), ()))
            .unwrap();
        (before, after)
    }

    fn fail(&self, transcript: &vedit_speech::Transcript, selection: &Selection) -> String {
        let snapshot = self.snapshot();
        let request = Request {
            snapshot: &snapshot,
            transcript,
            selection,
            candidates: &[],
        };
        vedit_editorial::plan(&request)
            .expect_err("planned anyway")
            .to_string()
    }
}

// ----- what a cut does ---------------------------------------------------

#[test]
fn a_cut_takes_its_length_out_of_the_picture_and_closes_the_lane_up() {
    let mut p = project();
    let (_before, after) = p.cut(&Selection::Chars { from: 2, to: 4 });
    assert_eq!(
        pieces_at(&after, p.lane),
        [(0.0, 0.4), (0.4, 19.6)],
        "one clip became two, and the second starts where the first ends"
    );
}

#[test]
fn the_voice_lane_is_cut_at_the_same_ticks_as_the_picture() {
    let mut p = project();
    let voice = p.voice().expect("the sound was detached");
    let (_before, after) = p.cut(&Selection::Chars { from: 2, to: 4 });
    assert_eq!(
        pieces_at(&after, p.lane),
        pieces_at(&after, voice),
        "the picture and the voice stay on the same frames"
    );
}

#[test]
fn one_character_is_taken_out_of_the_picture_the_voice_and_the_caption_and_undone_in_one_step() {
    // The smallest cut there is, on every lane at once: one character, its own
    // 200 ms, gone from the picture, from the detached sound and from the cue
    // that said it.
    let mut p = project();
    let voice = p.voice().expect("the sound was detached");
    let lane = p.captions(vec![(0.0, 1.0, "一二三四")]);
    let transcript = transcript();
    let before = m(&p.h).clone();
    let (_, after, plan) = p.cut_with(&transcript, &Selection::Chars { from: 2, to: 3 });

    // The 200 ms the third character was said for, out of every lane.
    assert_eq!(plan.summary.removed.display_seconds(), 0.2);
    assert_eq!(plan.summary.cuts.len(), 1);
    assert_eq!(plan.summary.cuts[0].text, "三");
    for picture_or_voice in [p.lane, voice] {
        assert_eq!(
            pieces_at(&after, picture_or_voice),
            [(0.0, 0.4), (0.4, 19.8)],
            "lane {picture_or_voice}"
        );
        let lost = total_len(&before, picture_or_voice) - total_len(&after, picture_or_voice);
        assert!(
            (lost - 0.2).abs() < frame(),
            "lane {picture_or_voice} lost {lost}"
        );
    }
    // The cue said it too, and is the shorter for it, with its words re-timed.
    let cues = captions_at(&after, lane);
    assert_eq!(cues.len(), 1, "{cues:?}");
    assert_eq!(cues[0].2, "一二四");
    assert_eq!((cues[0].0, cues[0].1), (0.0, 0.8));

    // And one undo gives every character, every piece and every cue back.
    assert_ne!(after.items, before.items);
    let back = p.h.undo().expect("one undo").document;
    assert_eq!(back.items, before.items, "the items are the ones before");
    assert_eq!(
        captions_at(&h_model_after(&p.h), lane)
            .iter()
            .map(|cue| cue.2.clone())
            .collect::<Vec<_>>(),
        ["一二三四"]
    );
    assert_eq!(pieces_at(&h_model_after(&p.h), p.lane), [(0.0, 20.0)]);
}

#[test]
fn an_anchor_the_snapshot_does_not_hold_is_refused_by_name() {
    // The clip the transcript was made from has to be in the snapshot: without
    // it there is no clock to put the times on, and guessing one would cut the
    // wrong frames.
    let p = project();
    let mut snapshot = p.snapshot();
    let missing: ItemId = "c999".parse().expect("an id");
    snapshot.anchor = missing;
    let transcript = transcript();
    let selection = Selection::Chars { from: 0, to: 1 };
    let fail = vedit_editorial::plan(&Request {
        snapshot: &snapshot,
        transcript: &transcript,
        selection: &selection,
        candidates: &[],
    })
    .expect_err("the anchor is not in the snapshot");
    assert!(
        matches!(fail, vedit_editorial::Fail::NoAnchor { item } if item == missing),
        "{fail:?}"
    );
    assert!(fail.to_string().contains("c999"), "{fail}");
}

#[test]
fn a_cut_that_runs_out_of_one_sentence_and_into_the_next_is_one_span() {
    // Two sentences with a hole between them, and a selection that starts in the
    // first and ends in the second: one cut, one ripple, and the cues on either
    // side of it keep what is theirs.
    let mut p = project();
    let lane = p.captions(vec![(0.0, 0.6, "一二三。"), (0.8, 1.4, "四五六。")]);
    let rows = [
        ('一', 0.0, 200.0),
        ('二', 200.0, 400.0),
        ('三', 400.0, 600.0),
        ('。', 600.0, 600.0),
        ('四', 800.0, 1000.0),
        ('五', 1000.0, 1200.0),
        ('六', 1200.0, 1400.0),
        ('。', 1400.0, 1400.0),
    ];
    let chars: Vec<vedit_speech::Char> = rows
        .iter()
        .map(|(ch, start, end)| vedit_speech::Char {
            ch: *ch,
            start_ms: *start,
            end_ms: *end,
        })
        .collect();
    let transcript = vedit_speech::Transcript::from_chars(chars).expect("times in order");
    let before = m(&p.h).clone();
    let (_, after, plan) = p.cut_with(&transcript, &Selection::Chars { from: 1, to: 6 });

    // One cut, across the sentence boundary, taking the punctuation with it.
    assert_eq!(plan.summary.cuts.len(), 1);
    assert_eq!(plan.summary.cuts[0].text, "二三。四五");
    assert_eq!(plan.summary.removed.display_seconds(), 1.0);
    assert_eq!(plan.summary.cuts[0].start, secs(0.2));
    assert_eq!(plan.summary.cuts[0].end, secs(1.2));

    // The picture closes up by exactly the span, once.
    let pieces = pieces_at(&after, p.lane);
    assert_eq!(pieces, [(0.0, 0.2), (0.2, 19.0)], "{pieces:?}");
    let lost = total_len(&before, p.lane) - total_len(&after, p.lane);
    assert!((lost - 1.0).abs() < frame(), "{lost}");

    // And the two cues lost what was cut, not the sentence they were in.
    assert_eq!(
        captions_at(&after, lane)
            .iter()
            .map(|cue| (cue.0, cue.1, cue.2.as_str()))
            .collect::<Vec<_>>(),
        [(0.0, 0.2, "一"), (0.2, 0.4, "六。")]
    );

    // One undo puts the two sentences back as they were.
    let back = p.h.undo().expect("one undo").document;
    assert_eq!(back.items, before.items);
    assert_eq!(pieces_at(&h_model_after(&p.h), p.lane), [(0.0, 20.0)]);
    assert_eq!(captions_at(&h_model_after(&p.h), lane).len(), 2);
}

#[test]
fn a_cut_across_two_pieces_takes_the_whole_stretch_out() {
    let mut p = project();
    // A clip already cut in two before the cut is planned across the join.
    exec(
        &mut p.h,
        Command::SplitClips {
            items: vec![p.clip],
            at: secs(1.0),
        },
    );
    let (before, after) = p.cut(&Selection::Chars { from: 2, to: 6 });
    let pieces = pieces_at(&after, p.lane);
    assert_eq!(pieces[0], (0.0, 0.4));
    assert_eq!(
        pieces.last().copied(),
        Some((0.4, 19.2)),
        "the pieces on either side of the cut leave one timeline: {pieces:?}"
    );
    let lost = total_len(&before, p.lane) - total_len(&after, p.lane);
    assert!((lost - 0.8).abs() < frame(), "{lost}");
}

#[test]
fn a_cut_at_the_very_head_of_the_clip_takes_the_front_off_it() {
    let mut p = project();
    let (before, after) = p.cut(&Selection::Chars { from: 0, to: 2 });
    assert_eq!(pieces_at(&after, p.lane), [(0.0, 19.6)]);
    let lost = total_len(&before, p.lane) - total_len(&after, p.lane);
    assert!((lost - 0.4).abs() < frame(), "{lost}");
}

#[test]
fn a_selection_past_the_end_of_the_clip_is_clipped_to_it() {
    // A clip of a second and a half, and a transcript that runs past it.
    let mut p = project_of(1.5, true);
    let (before, after) = p.cut(&Selection::Chars { from: 6, to: 10 });
    assert_eq!(pieces_at(&after, p.lane), [(0.0, 1.2)]);
    let lost = total_len(&before, p.lane) - total_len(&after, p.lane);
    assert!(
        (lost - 0.3).abs() < frame(),
        "1.2 s to 1.5 s was all there was: {lost}"
    );
}

#[test]
fn a_cut_with_no_caption_lane_is_a_cut_of_the_picture_alone() {
    let mut p = project();
    assert_eq!(p.snapshot().caption_lanes().count(), 0);
    let (_before, after) = p.cut(&Selection::Chars { from: 0, to: 2 });
    assert_eq!(pieces_at(&after, p.lane), [(0.0, 19.6)]);
}

#[test]
fn a_cut_with_no_voice_lane_leaves_that_lane_out_without_complaining() {
    let mut p = project_of(20.0, false);
    assert!(p.voice().is_none(), "nothing was detached");
    assert_eq!(p.snapshot().ripple_lanes().count(), 1);
    let (_before, after) = p.cut(&Selection::Chars { from: 2, to: 4 });
    assert_eq!(pieces_at(&after, p.lane), [(0.0, 0.4), (0.4, 19.6)]);
}

#[test]
fn a_linked_timeline_is_refused_and_says_how_to_unlink_it() {
    let mut p = project();
    exec(
        &mut p.h,
        Command::SetTimelineLinkage {
            sequence: p.sequence,
            on: true,
        },
    );
    let message = p.fail(&transcript(), &Selection::Chars { from: 0, to: 1 });
    assert!(message.contains("linkage"), "{message}");
    assert!(message.contains("setTimelineLinkage"), "{message}");
}

#[test]
fn a_lane_that_does_not_cover_the_cut_is_refused_by_name() {
    let mut p = project();
    let voice = p.voice().expect("the sound was detached");
    let sound = m(&p.h)
        .items
        .index()
        .on_lane(voice)
        .map(|(id, _, _)| id)
        .next()
        .expect("the detached sound");
    // The voice is cut short at 0.6 s: the cut runs past where it now ends.
    exec(
        &mut p.h,
        Command::SplitClips {
            items: vec![sound],
            at: secs(0.6),
        },
    );
    let tail = m(&p.h)
        .items
        .index()
        .on_lane(voice)
        .filter(|(_, start, _)| *start == secs(0.6))
        .map(|(id, _, _)| id)
        .next()
        .expect("the piece after the split");
    exec(
        &mut p.h,
        Command::RemoveClips {
            items: vec![tail],
            ripple: false,
        },
    );
    let message = p.fail(&transcript(), &Selection::Chars { from: 2, to: 4 });
    assert!(message.contains(&format!("lane {voice}")), "{message}");
}

#[test]
fn a_cut_that_would_leave_less_than_a_frame_beside_it_is_refused_by_name() {
    let p = project();
    // The speech begins 10 ms into the clip: the first frame cannot be cut on.
    let transcript = transcript_from(10.0, "一二三");
    let message = p.fail(&transcript, &Selection::Chars { from: 0, to: 2 });
    assert!(message.contains("sixtieth"), "{message}");
    assert!(message.contains("lane"), "{message}");
}

#[test]
fn a_cut_that_leaves_exactly_a_frame_of_the_next_piece_is_refused_and_not_planned() {
    // `SplitClips` refuses to leave a piece of exactly one frame, so a cut that
    // starts on a piece's edge and ends one frame into it cannot be made by
    // splitting there. The plan has to refuse the same tick: a split that
    // quietly did nothing left the piece whole, and the trim that followed it -
    // which was planned for a split - took the rest of the clip off instead of
    // the one frame.
    let mut p = project_of(10.0, false);
    let tail: ItemId = created(&exec(
        &mut p.h,
        Command::SplitClips {
            items: vec![p.clip],
            at: secs(5.0),
        },
    ));
    assert_ne!(tail, p.clip, "the cut has two pieces to begin with");
    let frame = MIN_LEN.get() as f64 / TICKS_PER_SECOND as f64;
    let transcript = vedit_speech::Transcript::from_chars(vec![said('一', 5.0, 5.0 + frame)])
        .expect("times in order");
    let message = p.fail(&transcript, &Selection::Chars { from: 0, to: 1 });
    assert!(message.contains("sixtieth"), "{message}");
}

#[test]
fn a_selection_that_keeps_everything_says_there_is_nothing_to_delete() {
    let p = project();
    let message = p.fail(
        &transcript(),
        &Selection::Keep {
            ranges: vec![(0, 10)],
        },
    );
    assert!(message.contains("nothing to delete"), "{message}");
}

#[test]
fn a_selection_of_no_characters_says_which_run_it_asked_for() {
    let p = project();
    let message = p.fail(&transcript(), &Selection::Chars { from: 2, to: 2 });
    assert!(message.contains("2 to 2"), "{message}");
}

#[test]
fn a_selection_past_the_transcript_says_which_characters() {
    let p = project();
    let message = p.fail(&transcript(), &Selection::Chars { from: 0, to: 99 });
    assert!(message.contains("to 99"), "{message}");
}

// ----- the captions ------------------------------------------------------

#[test]
fn a_caption_across_the_cut_loses_its_characters_and_is_timed_again() {
    let mut p = project();
    let lane = p.captions(vec![(0.0, 1.0, "一二三四")]);
    assert_eq!(
        captions_at(m(&p.h), lane),
        [(0.0, 1.0, "一二三四".to_string())]
    );
    let (_before, after) = p.cut(&Selection::Chars { from: 2, to: 4 });
    let cues = captions_at(&after, lane);
    assert_eq!(cues.len(), 1, "one cue, not two: {cues:?}");
    assert_eq!(cues[0].2, "一二", "三四 were cut");
    assert_eq!(
        (cues[0].0, cues[0].1),
        (0.0, 0.6),
        "and the cue is the shorter for it"
    );
}

#[test]
fn the_words_a_caption_keeps_are_timed_over_what_is_left_of_the_speech() {
    let mut p = project();
    let lane = p.captions(vec![(0.0, 1.0, "一二 三四")]);
    let (_before, after) = p.cut(&Selection::Chars { from: 2, to: 4 });
    let cue = only_caption(&after, lane);
    let Content::Title(title) = &cue.content else {
        panic!("a caption is a title")
    };
    assert_eq!(title.content, "一二");
    assert_eq!(title.words.len(), 1);
    let word = title.words[0];
    assert_eq!((word.from, word.to), (0, 2), "over the two characters");
    assert!(
        (word.start - 0.0).abs() < 1e-6 && (word.end - 0.4).abs() < 1e-6,
        "the word runs over the speech that is left, not over the silence: {word:?}"
    );
    assert!(
        cue.len.get() as f64 / TICKS_PER_SECOND as f64 > word.end,
        "and the cue is still up while the word is said"
    );
}

#[test]
fn a_caption_the_cut_leaves_nothing_of_goes() {
    let mut p = project();
    let lane = p.captions(vec![(0.4, 0.8, "三四")]);
    let (_before, after) = p.cut(&Selection::Chars { from: 2, to: 4 });
    assert!(
        captions_at(&after, lane).is_empty(),
        "the cue said only what was cut"
    );
}

#[test]
fn a_caption_after_the_cut_moves_up_by_what_was_taken() {
    let mut p = project();
    let lane = p.captions(vec![(1.0, 1.4, "五六")]);
    let (_before, after) = p.cut(&Selection::Chars { from: 2, to: 4 });
    let cues = captions_at(&after, lane);
    assert_eq!(cues.len(), 1);
    assert_eq!(
        (cues[0].0, cues[0].1),
        (0.6, 1.0),
        "0.4 s earlier, as much as was cut"
    );
    assert_eq!(cues[0].2, "五六", "and it says what it said");
}

#[test]
fn the_captions_after_a_cut_keep_their_order_and_stay_apart() {
    let mut p = project();
    let lane = p.captions(vec![
        (0.0, 0.4, "一二"),
        (0.4, 0.8, "三四"),
        (1.0, 1.4, "五六"),
        (1.4, 1.8, "七八"),
    ]);
    let (_before, after) = p.cut(&Selection::Chars { from: 2, to: 4 });
    let cues = captions_at(&after, lane);
    assert_eq!(
        cues.iter().map(|cue| cue.2.as_str()).collect::<Vec<_>>(),
        ["一二", "五六", "七八"],
        "{cues:?}"
    );
    for pair in cues.windows(2) {
        assert!(pair[0].1 <= pair[1].0, "they do not overlap: {cues:?}");
    }
}

#[test]
fn a_cue_a_pause_was_cut_out_of_keeps_its_words_inside_what_is_left_of_it() {
    // The cue holds a pause: it says 一二, then nothing for 1.2 s, then 三四. The
    // cut takes the pause and no character with it, so the cue's text is what it
    // was and only the cue got shorter - and its words have to move up with it,
    // or the ones said after the pause are timed past its new end.
    let mut p = project_of(20.0, false);
    let cue = Cue {
        start: secs(0.0),
        len: len(2.0),
        words: "一二 三四".into(),
        times: vec![
            TimedWord {
                start: 0.0,
                end: 0.4,
                from: 0,
                to: 2,
                keyword: false,
            },
            TimedWord {
                start: 1.6,
                end: 2.0,
                from: 3,
                to: 5,
                keyword: false,
            },
        ],
        heard: None,
    };
    let lane: LaneId = created(&exec(
        &mut p.h,
        Command::PlaceCaptions {
            cues: vec![cue],
            look: CaptionLook::default(),
            lane: None,
        },
    ));
    let transcript = vedit_speech::Transcript::from_chars(vec![
        said('一', 0.0, 0.2),
        said('二', 0.2, 0.4),
        said('三', 1.6, 1.8),
        said('四', 1.8, 2.0),
    ])
    .expect("times in order");
    let (_before, after) = p.cut_with_candidates(
        &transcript,
        &Selection::Candidates { indices: vec![0] },
        &[pause(0.4, 1.6)],
    );
    let cue = only_caption(&after, lane);
    let Content::Title(title) = &cue.content else {
        panic!("a caption is a title")
    };
    assert_eq!(title.content, "一二 三四", "the pause holds no character");
    let left = cue.len.get() as f64 / TICKS_PER_SECOND as f64;
    assert!(
        (left - 0.8).abs() < 1e-6,
        "the cue is 1.2 s shorter, not longer: {left}"
    );
    assert!(
        title.words.iter().all(|word| word.end <= left + 1e-6),
        "every word is said before the cue ends at {left}s: {:?}",
        title.words
    );
}

#[test]
fn a_cue_whose_words_are_also_said_a_minute_away_is_timed_over_its_own_words() {
    // 一二三四 is said at 0 s and again at 60 s, and a cue typed by hand at 30 s
    // says it between the two. Matching the cue's characters to the transcript
    // by "whichever run is nearest" takes one of the two - both are half a
    // minute from the cue, and the later one is nearer - and then the cut that
    // runs through the cue finds none of its characters in the cut at all.
    let mut p = project_of(70.0, false);
    let lane = p.captions(vec![(30.0, 31.0, "一二三四")]);
    let transcript = vedit_speech::Transcript::from_chars(vec![
        said('一', 0.0, 0.2),
        said('二', 0.2, 0.4),
        said('三', 0.4, 0.6),
        said('四', 0.6, 0.8),
        said('一', 60.0, 60.2),
        said('二', 60.2, 60.4),
        said('三', 60.4, 60.6),
        said('四', 60.6, 60.8),
    ])
    .expect("times in order");
    let (_before, after) = p.cut_with_candidates(
        &transcript,
        &Selection::Candidates { indices: vec![0] },
        &[pause(30.0, 30.4)],
    );
    let cues = captions_at(&after, lane);
    assert_eq!(cues.len(), 1, "one cue, not two: {cues:?}");
    assert_eq!(
        cues[0].2, "三四",
        "the cue says them at 30 s, so the two the cut ran over are gone: {cues:?}"
    );
}

#[test]
fn a_caption_heard_in_the_clip_is_placed_by_hand_by_the_cut_and_keeps_its_words() {
    // A cue placed from what the clip said is heard in it, and the pass that
    // keeps heard captions on their clip would put it back where the clip says
    // if the cut did not place it by hand first.
    let mut p = project();
    let cue = Cue {
        start: secs(0.0),
        len: len(1.0),
        words: "一二三四".into(),
        times: vec![TimedWord {
            start: 0.0,
            end: 0.8,
            from: 0,
            to: 4,
            keyword: false,
        }],
        heard: Some(p.clip),
    };
    let lane: LaneId = created(&exec(
        &mut p.h,
        Command::PlaceCaptions {
            cues: vec![cue],
            look: CaptionLook::default(),
            lane: None,
        },
    ));
    let (_before, after) = p.cut(&Selection::Chars { from: 2, to: 4 });
    let cues = captions_at(&after, lane);
    assert_eq!(cues.len(), 1, "{cues:?}");
    assert_eq!(
        cues[0].2, "一二",
        "the cue kept its place and lost the words"
    );
    assert_eq!((cues[0].0, cues[0].1), (0.0, 0.6));
}

// ----- one step, and the whole project back ------------------------------

#[test]
fn one_undo_gives_the_whole_project_back() {
    let mut p = project();
    let lane = p.captions(vec![(0.0, 1.0, "一二三四"), (1.0, 1.4, "五六")]);
    let transcript = transcript();
    let before = m(&p.h).clone();
    let (_, after, plan) = p.cut_with(&transcript, &Selection::Chars { from: 2, to: 4 });
    assert!(
        plan.commands.len() > 3,
        "a cut is several commands in one batch: {:?}",
        plan.commands
    );
    assert_ne!(after.items, before.items, "the cut changed the timeline");
    let back = p.h.undo().expect("one undo").document;
    assert_eq!(
        back.items, before.items,
        "one undo, and the items are the ones before"
    );
    assert_eq!(back.tables().items, before.items);
    assert_eq!(
        captions_at(m(&p.h), lane)
            .iter()
            .map(|cue| cue.2.clone())
            .collect::<Vec<_>>(),
        ["一二三四", "五六"],
        "the caption lane came back with it"
    );
}

#[test]
fn a_batch_that_fails_halfway_leaves_the_document_as_it_was() {
    // The batch's own promise, which a cut relies on: one command refused in the
    // middle makes none of them, so a cut is never half made.
    let p = project();
    let before = m(&p.h).clone();
    let batch = Command::Batch {
        commands: vec![
            Command::SplitClips {
                items: vec![p.clip],
                at: secs(5.0),
            },
            Command::EditCaptions {
                edits: vec![CaptionEdit::Delete {
                    items: vec!["c999".parse().expect("an id")],
                }],
            },
        ],
    };
    let fail = match run(&p.h.current(), &batch, Origin(0)) {
        Ok(_) => panic!("the batch was made although its second command names nothing"),
        Err(fail) => fail.to_string(),
    };
    assert!(fail.contains("c999"), "{fail}");
    assert_eq!(m(&p.h).items, before.items, "nothing was made");
}

#[test]
fn a_transcript_time_is_a_character_edge_and_never_a_point_inside_one() {
    let p = project();
    let snapshot = p.snapshot();
    let transcript = transcript();
    let request = Request {
        snapshot: &snapshot,
        transcript: &transcript,
        selection: &Selection::Chars { from: 1, to: 3 },
        candidates: &[],
    };
    let plan = vedit_editorial::plan(&request).expect("planned");
    let cut = &plan.summary.cuts[0];
    assert_eq!(seconds(cut.start), 0.2, "the second character's start");
    assert_eq!(seconds(cut.end), 0.6, "the third one's end");
    assert_eq!(cut.text, "二三");
    assert_eq!(plan.summary.before.display_seconds(), 20.0);
    assert!(
        (plan.summary.after.display_seconds() - 19.6).abs() < frame(),
        "{}",
        plan.summary.after.display_seconds()
    );
    assert_eq!(plan.summary.removed.display_seconds(), 0.4);
}

#[test]
fn the_summary_says_why_every_command_is_there() {
    let p = project();
    let snapshot = p.snapshot();
    let transcript = transcript();
    let request = Request {
        snapshot: &snapshot,
        transcript: &transcript,
        selection: &Selection::Chars { from: 2, to: 4 },
        candidates: &[],
    };
    let plan = vedit_editorial::plan(&request).expect("planned");
    assert_eq!(
        plan.summary.notes.len(),
        plan.commands.len(),
        "one note per command"
    );
    assert_eq!(plan.summary.lines.len(), 1);
    assert!(
        plan.summary.lines[0].contains("三四"),
        "{:?}",
        plan.summary.lines
    );
    assert!(!plan.summary.lanes.is_empty(), "the lanes it cut");
    assert_eq!(plan.summary.lanes.len(), 2, "the picture and the voice");
}

#[test]
fn the_snapshot_gives_the_lanes_the_roles_a_cut_reads_them_as() {
    let mut p = project();
    let captions = p.captions(vec![(0.0, 1.0, "一二三四")]);
    let voice = p.voice().expect("the sound was detached");
    let snapshot = p.snapshot();
    let role = |lane: LaneId| {
        snapshot
            .lanes
            .iter()
            .find(|entry| entry.lane == lane)
            .map(|entry| entry.role)
            .expect("the lane is in the snapshot")
    };
    assert_eq!(role(p.lane), Role::Picture);
    assert_eq!(role(voice), Role::Voice);
    assert_eq!(role(captions), Role::Caption);
    assert!(
        snapshot.lanes.iter().any(|entry| entry.role == Role::Other),
        "the empty lanes are nothing to a cut"
    );
}

// ----- reading a document the tests made ---------------------------------

fn h_model_after(h: &Hist) -> Model {
    h.current().tables().clone()
}

fn pieces_at(model: &Model, lane: LaneId) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = model
        .items
        .index()
        .on_lane(lane)
        .map(|(_, start, end)| (ms(seconds(start)), ms(seconds(end))))
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

fn captions_at(model: &Model, lane: LaneId) -> Vec<(f64, f64, String)> {
    let mut out: Vec<(f64, f64, String)> = model
        .items
        .index()
        .on_lane(lane)
        .filter_map(|(id, start, end)| {
            let item = model.items.get(id)?;
            let Content::Title(title) = &item.content else {
                return None;
            };
            Some((ms(seconds(start)), ms(seconds(end)), title.content.clone()))
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

fn only_caption(model: &Model, lane: LaneId) -> Item {
    let id = model
        .items
        .index()
        .on_lane(lane)
        .map(|(id, _, _)| id)
        .next()
        .expect("a caption");
    (**model.items.get(id).expect("the caption")).clone()
}

fn total_len(model: &Model, lane: LaneId) -> f64 {
    pieces_at(model, lane).iter().map(|(a, b)| b - a).sum()
}
