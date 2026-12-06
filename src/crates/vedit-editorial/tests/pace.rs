// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The pace guard: a clip that does not play at its own speed cannot be cut on.
//!
//! A [`Snapshot`] copies where a clip is, not the pace it plays at, and a cut adds
//! the transcript's milliseconds to the anchor's start - arithmetic that is only
//! right at 1×. A clip at 1.5× would have every cut after the first land on a tick
//! nobody asked for, and the point of these tests is that it says so instead: by
//! name, with the clip and the pace in the message.

use concat_doc::commands::{Applied, Command, run};
use concat_doc::model::{ItemId, Media, MediaId, MediaKind, Model, SequenceId, Size, Speed};
use concat_doc::{Document, Origin, TICKS_PER_SECOND, Tick, TickLen, TypedId};
use vedit_editorial::{Request, Selection, Snapshot};

type Doc = Document<Model>;

fn secs(seconds: f64) -> Tick {
    Tick::new((seconds * TICKS_PER_SECOND as f64).round() as i64)
}

fn len(seconds: f64) -> TickLen {
    TickLen::new((seconds * TICKS_PER_SECOND as f64).round() as i64).expect("a length")
}

/// Applies a command, giving back the document after it and its reply.
fn apply(document: &Doc, command: Command) -> (Doc, Applied) {
    let outcome = run(document, &command, Origin(0)).unwrap_or_else(|e| panic!("{e}"));
    match outcome.commit {
        Some(commit) => (commit.document().clone(), outcome.applied),
        None => (document.clone(), outcome.applied),
    }
}

/// The id the command minted.
fn created<I: TypedId>(applied: &Applied) -> I {
    applied
        .created
        .expect("something was created")
        .typed()
        .expect("the right kind of id")
}

/// A project with one twenty-second clip on its own lane and the linkage off.
fn project() -> (Doc, ItemId, SequenceId) {
    let (mut document, applied) = apply(&Doc::new(), Command::AddTimeline);
    let sequence: SequenceId = created(&applied);
    let (after, applied) = apply(
        &document,
        Command::AddMedia {
            media: Media {
                path: "talk.mp4".into(),
                name: "talk.mp4".into(),
                kind: MediaKind::Video,
                length: Some(len(20.0)),
                size: Size::new(1920, 1080),
                has_sound: false,
                ..Media::default()
            },
        },
    );
    document = after;
    let media: MediaId = created(&applied);
    let (after, applied) = apply(
        &document,
        Command::AddClipAtFirstFree {
            media,
            start: Tick::ZERO,
        },
    );
    document = after;
    let clip: ItemId = created(&applied);
    let (after, _applied) = apply(
        &document,
        Command::SetTimelineLinkage {
            sequence,
            on: false,
        },
    );
    (after, clip, sequence)
}

/// A transcript of ten characters, one every 200 ms from the clip's start.
fn transcript() -> vedit_speech::Transcript {
    let chars = "一二三四五六七八九十"
        .chars()
        .enumerate()
        .map(|(index, ch)| vedit_speech::Char {
            ch,
            start_ms: index as f64 * 200.0,
            end_ms: (index + 1) as f64 * 200.0,
        })
        .collect();
    vedit_speech::Transcript::from_chars(chars).expect("times in order")
}

#[test]
fn a_clip_at_one_and_a_half_times_is_refused_by_name() {
    let (document, clip, sequence) = project();
    let (document, _applied) = apply(
        &document,
        Command::SetClipSpeed {
            item: clip,
            speed: Speed::new(3, 2).expect("1.5"),
            ripple: true,
        },
    );
    let fail = Snapshot::of(document.tables(), sequence, clip, &[]).expect_err("1.5× is refused");
    let said = fail.to_string();
    assert!(
        matches!(fail, vedit_editorial::Fail::NotAPlainPace { .. }),
        "{fail:?}"
    );
    assert!(
        said.contains(&clip.to_string()),
        "the clip it is about: {said}"
    );
    assert!(said.contains("1.5"), "the pace it plays at: {said}");
    assert!(
        said.contains("own pace"),
        "and that a cut needs the clip at its own pace: {said}"
    );
}

#[test]
fn a_clip_at_its_own_speed_is_a_snapshot_and_a_cut() {
    // The pace a fresh import gives: 1×, which is what 4.1's cuts were planned
    // against and what they must keep planning against.
    let (document, clip, sequence) = project();
    let snapshot = Snapshot::of(document.tables(), sequence, clip, &[]).expect("1× is plain");
    let transcript = transcript();
    let selection = Selection::Chars { from: 2, to: 4 };
    let plan = vedit_editorial::plan(&Request {
        snapshot: &snapshot,
        transcript: &transcript,
        selection: &selection,
        candidates: &[],
    })
    .expect("the cut is planned");
    assert_eq!(plan.summary.cuts.len(), 1);
    assert_eq!(plan.summary.cuts[0].start, secs(0.4));
    assert_eq!(plan.summary.cuts[0].end, secs(0.8));
}

#[test]
fn a_clip_at_a_speed_it_cannot_be_cut_at_says_which_speed() {
    let (document, clip, sequence) = project();
    let (document, _applied) = apply(
        &document,
        Command::SetClipSpeed {
            item: clip,
            speed: Speed::new(16, 1).expect("sixteen times"),
            ripple: true,
        },
    );
    let fail = Snapshot::of(document.tables(), sequence, clip, &[]).expect_err("16× is refused");
    let said = fail.to_string();
    assert!(said.contains("16"), "the pace: {said}");
}
