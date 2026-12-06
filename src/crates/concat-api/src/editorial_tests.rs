// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! `editorial.cut` through the API: the cut as one batch of commands, the
//! summary that says what each of them does, and the identity that says which
//! timeline it was planned on.
//!
//! The proof this file is for is that the reply is *machine-usable*: the batch
//! the plan hands back is serialised, read back as the wire's own command, and
//! applied through `edit.apply`. If that works, a caller never assembles a cut
//! itself - it asks, then it applies what it was given - and the cut is one
//! transaction and one undo because a batch is.

use super::*;
use crate::message::{
    EditorialLane, EditorialPlan, EditorialSelect, EnvelopePoint, LimitsChange, Reply, Request,
    Response, TranscriptChar, TranscriptInput,
};

/// An API with its own scratch config and data folders, and a sink that drops
/// events.
fn scratch_api() -> (Api, tempfile::TempDir) {
    let scratch = tempfile::tempdir().expect("scratch");
    let dirs = AppDirs {
        config: scratch.path().join("config"),
        data: scratch.path().join("data"),
    };
    let api = Api::with_dirs(dirs, Arc::new(|_event: Event| {}));
    (api, scratch)
}

fn answered(response: Response) -> Reply {
    match response {
        Response::Result(reply) => reply,
        Response::Error(error) => panic!("refused: {error:?}"),
    }
}

fn error_of(response: Response) -> ApiError {
    match response {
        Response::Result(reply) => panic!(
            "answered: {}",
            serde_json::to_string(&reply).unwrap_or_else(|_| "(unprintable)".to_owned())
        ),
        Response::Error(error) => error,
    }
}

fn plan_of(reply: Reply) -> EditorialPlan {
    match reply {
        Reply::Editorial(plan) => *plan,
        other => panic!(
            "not a plan: {}",
            serde_json::to_string(&other).unwrap_or_else(|_| "(unprintable)".to_owned())
        ),
    }
}

fn secs(s: f64) -> concat_doc::Tick {
    concat_doc::Tick::from_display_seconds(s).expect("a place")
}

fn length(s: f64) -> concat_doc::TickLen {
    concat_doc::TickLen::try_from(secs(s).get()).expect("a length")
}

/// Every clip on a lane, as (start, end) in seconds, earliest first.
fn pieces(session: &concat_host::Session, lane: dm::LaneId) -> Vec<(f64, f64)> {
    let document = session.document();
    let mut out: Vec<(f64, f64)> = document
        .items
        .index()
        .on_lane(lane)
        .map(|(_, start, end)| (start.display_seconds(), end.display_seconds()))
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// A project with twenty seconds of video on its main lane, its sound detached
/// onto a lane of its own, and - when `captions` is set - a caption lane with
/// one cue over `captions`.
fn project(
    api: &mut Api,
    scratch: &tempfile::TempDir,
    captions: bool,
) -> (String, String, dm::LaneId, dm::LaneId) {
    answered(api.dispatch(Request::ProjectCreate {
        location: scratch.path().to_string_lossy().into_owned(),
        name: "cut".to_owned(),
        video: None,
    }));
    let path = scratch.path().join("cut").to_string_lossy().into_owned();
    // A file that is there: `speech.candidates` reads its size, and the two
    // methods are meant to be used one after the other.
    let source = scratch.path().join("talk.mp4");
    std::fs::write(&source, b"....ftypisom....").expect("a source file");
    let session = api.sessions.get_mut(&key_of(&path)).expect("the project");
    let sequence = session.document().view.showing.expect("a timeline");
    let media: dm::MediaId = session
        .apply(&DocCommand::AddMedia {
            media: dm::Media {
                path: source.to_string_lossy().into_owned(),
                name: "talk.mp4".to_owned(),
                kind: dm::MediaKind::Video,
                length: Some(length(20.0)),
                has_sound: true,
                ..dm::Media::default()
            },
        })
        .expect("a file in the bin")
        .applied
        .created
        .expect("a file")
        .typed()
        .expect("a file's id");
    let clip: dm::ItemId = session
        .apply(&DocCommand::AddClipAtFirstFree {
            media,
            start: secs(0.0),
        })
        .expect("a clip")
        .applied
        .created
        .expect("a clip")
        .typed()
        .expect("a clip's id");
    // A cut says where each lane moves itself, so the sequence's own linkage
    // has to be off: a linked one would move the other lanes as well.
    session
        .apply(&DocCommand::SetTimelineLinkage {
            sequence,
            on: false,
        })
        .expect("linkage off");
    session
        .apply(&DocCommand::DetachAudio { item: clip })
        .expect("the sound detached");
    let voice = {
        let document = session.document();
        let sound = document.items.index().tied_to(clip).next();
        sound.and_then(|sound| document.items.get(sound).map(|item| item.lane))
    }
    .expect("the sound is on a lane of its own");
    let caption_lane = if captions {
        session
            .apply(&DocCommand::PlaceCaptions {
                cues: vec![concat_doc::commands::Cue {
                    start: secs(0.0),
                    len: length(1.0),
                    words: "一二三四".to_owned(),
                    times: vec![dm::TimedWord {
                        start: 0.0,
                        end: 0.8,
                        from: 0,
                        to: 4,
                        keyword: false,
                    }],
                    heard: Some(clip),
                }],
                look: dm::CaptionLook::default(),
                lane: None,
            })
            .expect("a caption lane")
            .applied
            .created
            .expect("a lane")
            .typed()
            .expect("a lane's id")
    } else {
        voice
    };
    (path, clip.to_string(), voice, caption_lane)
}

fn lane_of(session: &concat_host::Session, clip: dm::ItemId) -> dm::LaneId {
    session.document().items.get(clip).expect("the clip").lane
}

/// Ten characters, one every 200 ms from the clip's start.
fn transcript() -> TranscriptInput {
    let rows: Vec<(char, f64, f64)> = "一二三四五六七八九十"
        .chars()
        .enumerate()
        .map(|(index, ch)| (ch, index as f64 * 200.0, (index + 1) as f64 * 200.0))
        .collect();
    TranscriptInput {
        timing: "fuse".to_owned(),
        source: "zh-transcribe --json".to_owned(),
        chars: rows
            .iter()
            .map(|(ch, start_ms, end_ms)| TranscriptChar {
                ch: ch.to_string(),
                start_ms: *start_ms,
                end_ms: *end_ms,
            })
            .collect(),
    }
}

/// One sentence with a 500 ms hole in it - a comma's gap - which is both a
/// silence and, under the breath band, a breath.
fn one_hole() -> TranscriptInput {
    let rows = [
        ('你', 0.0, 200.0),
        ('好', 200.0, 400.0),
        ('，', 400.0, 400.0),
        ('再', 900.0, 1100.0),
        ('见', 1100.0, 1300.0),
        ('。', 1300.0, 1300.0),
    ];
    TranscriptInput {
        timing: "fuse".to_owned(),
        source: "zh-transcribe --json".to_owned(),
        chars: rows
            .iter()
            .map(|(ch, start_ms, end_ms)| TranscriptChar {
                ch: ch.to_string(),
                start_ms: *start_ms,
                end_ms: *end_ms,
            })
            .collect(),
    }
}

/// Two sentences with 500 ms between them, which is one silence: characters
/// 0-1 are one sentence and 4-5 the next.
fn two_sentences() -> TranscriptInput {
    let rows = [
        ('你', 0.0, 200.0),
        ('好', 200.0, 400.0),
        ('。', 400.0, 400.0),
        ('再', 900.0, 1100.0),
        ('见', 1100.0, 1300.0),
        ('。', 1300.0, 1300.0),
    ];
    TranscriptInput {
        timing: "fuse".to_owned(),
        source: "zh-transcribe --json".to_owned(),
        chars: rows
            .iter()
            .map(|(ch, start_ms, end_ms)| TranscriptChar {
                ch: ch.to_string(),
                start_ms: *start_ms,
                end_ms: *end_ms,
            })
            .collect(),
    }
}

fn request(path: &str, clip_id: &str, select: EditorialSelect) -> Request {
    Request::EditorialCut {
        path: path.to_owned(),
        clip_id: clip_id.to_owned(),
        transcript: transcript(),
        select,
        lanes: None,
        limits: None,
        envelope: None,
    }
}

#[test]
fn the_reply_is_the_cut_as_one_batch_and_the_summary_that_says_what_it_does() {
    let (mut api, scratch) = scratch_api();
    let (path, clip, voice, _) = project(&mut api, &scratch, true);
    let plan = plan_of(answered(api.dispatch(request(
        &path,
        &clip,
        EditorialSelect::Chars { from: 2, to: 4 },
    ))));

    // One batch, and the batch's commands are the plan's.
    let crate::wire::Command::Batch { commands } = &plan.batch else {
        panic!("a plan is one batch: {:?}", plan.batch);
    };
    assert!(!commands.is_empty());
    assert_eq!(plan.notes.len(), commands.len(), "one note per command");

    // What it takes out.
    assert_eq!(plan.cuts.len(), 1);
    assert_eq!((plan.cuts[0].start, plan.cuts[0].end), (0.4, 0.8));
    assert_eq!(plan.cuts[0].text, "三四");
    assert_eq!(plan.duration.before, 20.0);
    assert!(
        (plan.duration.after - 19.6).abs() < 1e-9,
        "{:?}",
        plan.duration
    );
    assert!((plan.duration.removed - 0.4).abs() < 1e-9);

    // Both the picture and the voice were cut, and the caption lane read.
    let picture = plan
        .lanes
        .iter()
        .find(|lane| lane.role == "picture")
        .expect("the picture lane");
    assert_eq!(picture.trimmed.as_deref(), Some(clip.as_str()));
    assert!(
        plan.lanes.iter().any(|lane| lane.role == "voice"),
        "the detached sound is cut with it: {:?}",
        plan.lanes
    );
    assert!(
        plan.lanes
            .iter()
            .all(|lane: &EditorialLane| lane.role != "other"),
        "a lane that is nothing to a cut is not named"
    );

    // The cue across the cut kept the characters it had left.
    assert_eq!(plan.captions.len(), 1);
    assert_eq!(plan.captions[0].was, "一二三四");
    assert_eq!(plan.captions[0].now, "一二");
    assert_eq!(plan.captions[0].removed_chars, 2);
    assert_eq!((plan.captions[0].start, plan.captions[0].len), (0.0, 0.6));

    // The identity: which clip, which timeline, and the timeline itself.
    assert_eq!(plan.identity.clip_id, clip);
    assert!(!plan.identity.linkage, "a cut requires the linkage off");
    assert_eq!(plan.identity.transcript.timing, "fuse");
    assert_eq!(plan.identity.transcript.chars, 10);
    assert!(
        plan.identity.snapshot.contains("picture["),
        "{}",
        plan.identity.snapshot
    );
    assert_eq!(
        plan.identity
            .lanes
            .iter()
            .find(|lane| lane.role == "voice")
            .expect("a voice lane")
            .track_id,
        voice.to_string()
    );
}

#[test]
fn the_replys_batch_reads_back_and_cuts_the_timeline_when_it_is_applied() {
    // The point of the reply's shape: a caller hands the batch back through the
    // same door every other edit comes in by.
    let (mut api, scratch) = scratch_api();
    let (path, clip, voice, _) = project(&mut api, &scratch, true);
    let plan = plan_of(answered(api.dispatch(request(
        &path,
        &clip,
        EditorialSelect::Chars { from: 2, to: 4 },
    ))));
    let json = serde_json::to_value(&plan.batch).expect("the batch serialises");
    let command: crate::wire::Command = serde_json::from_value(json).expect("and reads back");

    let view = match answered(api.dispatch(Request::EditApply {
        path: path.clone(),
        command: Box::new(command),
    })) {
        Reply::View(view) => view,
        other => panic!(
            "not a view: {}",
            serde_json::to_string(&other).unwrap_or_else(|_| "(unprintable)".to_owned())
        ),
    };
    assert!(view.can_undo, "the cut is one step to undo");

    let session = api.sessions.get_mut(&key_of(&path)).expect("the project");
    let clip_id: dm::ItemId = clip.parse().expect("an id");
    let picture = lane_of(session, clip_id);
    let cut = pieces(session, picture);
    assert_eq!(cut.len(), 2, "the clip became two: {cut:?}");
    assert_eq!(cut[0], (0.0, 0.4));
    assert!((cut[1].0 - 0.4).abs() < 1e-9, "{cut:?}");
    assert!((cut[1].1 - 19.6).abs() < 1e-9, "{cut:?}");
    // The voice lane moved by the same amount, so the two still line up.
    assert_eq!(pieces(session, voice), cut);

    // And one undo gives the timeline back.
    answered(api.dispatch(Request::EditUndo { path: path.clone() }));
    let session = api.sessions.get_mut(&key_of(&path)).expect("the project");
    let back = pieces(session, lane_of(session, clip_id));
    assert_eq!(back, [(0.0, 20.0)], "one undo, and the clip is whole again");
}

#[test]
fn the_same_request_twice_gives_the_same_plan_field_by_field() {
    let (mut api, scratch) = scratch_api();
    let (path, clip, _, _) = project(&mut api, &scratch, true);
    let call = || request(&path, &clip, EditorialSelect::Chars { from: 2, to: 4 });
    let first = plan_of(answered(api.dispatch(call())));
    let second = plan_of(answered(api.dispatch(call())));
    assert_eq!(first, second, "a plan is a function of what it was handed");
    // And it wrote nothing: the timeline is still one clip long.
    let session = api.sessions.get_mut(&key_of(&path)).expect("the project");
    let clip_id: dm::ItemId = clip.parse().expect("an id");
    assert_eq!(
        pieces(session, lane_of(session, clip_id)),
        [(0.0, 20.0)],
        "planning is not editing"
    );
}

#[test]
fn a_linked_timeline_is_refused_and_names_the_switch() {
    let (mut api, scratch) = scratch_api();
    let (path, clip, _, _) = project(&mut api, &scratch, false);
    // A file that is there: `speech.candidates` reads its size, and the two
    // methods are meant to be used one after the other.
    let source = scratch.path().join("talk.mp4");
    std::fs::write(&source, b"....ftypisom....").expect("a source file");
    let session = api.sessions.get_mut(&key_of(&path)).expect("the project");
    let sequence = session.document().view.showing.expect("a timeline");
    session
        .apply(&DocCommand::SetTimelineLinkage { sequence, on: true })
        .expect("linkage on");
    let error = error_of(api.dispatch(request(
        &path,
        &clip,
        EditorialSelect::Chars { from: 2, to: 4 },
    )));
    assert!(
        error.message.contains("linkage"),
        "the refusal names it: {error:?}"
    );
    assert!(error.message.contains("setTimelineLinkage"), "{error:?}");
}

#[test]
fn a_clip_the_timeline_does_not_hold_is_refused_before_a_plan_is_made() {
    // The plan's own anchor check has a twin here: a clip id the document does
    // not hold is answered without a snapshot being built at all, and the
    // refusal names the id rather than the first field that would have been
    // read from it.
    let (mut api, scratch) = scratch_api();
    let (path, _, _, _) = project(&mut api, &scratch, false);
    let error = error_of(api.dispatch(request(
        &path,
        "c999",
        EditorialSelect::Chars { from: 0, to: 1 },
    )));
    assert!(error.message.contains("c999"), "{error:?}");
    assert!(error.message.contains("no clip"), "{error:?}");
}

#[test]
fn a_selection_past_the_transcript_names_the_characters_it_asked_for() {
    let (mut api, scratch) = scratch_api();
    let (path, clip, _, _) = project(&mut api, &scratch, false);
    let error = error_of(api.dispatch(request(
        &path,
        &clip,
        EditorialSelect::Chars { from: 0, to: 99 },
    )));
    assert!(error.message.contains("99"), "{error:?}");
    assert!(
        error.message.contains("10"),
        "how many there were: {error:?}"
    );
}

#[test]
fn a_selection_by_candidates_cuts_where_that_call_said_the_gap_was() {
    // The two methods are one pipeline: `speech.candidates` finds the gap and
    // `editorial.cut` takes it, by the index that call reported.
    let (mut api, scratch) = scratch_api();
    let (path, clip, _, _) = project(&mut api, &scratch, false);
    let gaps = match answered(api.dispatch(Request::SpeechCandidates {
        path: path.clone(),
        clip_id: clip.clone(),
        transcript: two_sentences(),
        envelope: None,
        limits: None,
        digest: false,
    })) {
        Reply::Candidates(report) => *report,
        other => panic!(
            "not a report: {}",
            serde_json::to_string(&other).unwrap_or_else(|_| "(unprintable)".to_owned())
        ),
    };
    assert_eq!(gaps.candidates.len(), 1, "{gaps:#?}");
    let suggested = gaps.candidates[0].suggested;
    let plan = plan_of(answered(api.dispatch(Request::EditorialCut {
        path: path.clone(),
        clip_id: clip.clone(),
        transcript: two_sentences(),
        select: EditorialSelect::Candidates { indices: vec![0] },
        lanes: None,
        limits: None,
        envelope: None,
    })));
    assert_eq!(plan.cuts.len(), 1);
    assert!((plan.cuts[0].start * 1000.0 - suggested.start_ms).abs() < 1e-6);
    assert!((plan.cuts[0].end * 1000.0 - suggested.end_ms).abs() < 1e-6);
}

#[test]
fn a_candidate_index_past_the_list_names_which_and_how_many() {
    let (mut api, scratch) = scratch_api();
    let (path, clip, _, _) = project(&mut api, &scratch, false);
    let error = error_of(api.dispatch(Request::EditorialCut {
        path,
        clip_id: clip,
        transcript: two_sentences(),
        select: EditorialSelect::Candidates { indices: vec![7] },
        lanes: None,
        limits: None,
        envelope: None,
    }));
    assert!(error.message.contains('7'), "{error:?}");
    assert!(error.message.contains('1'), "one was offered: {error:?}");
}

#[test]
fn the_limits_and_the_envelope_a_selection_by_candidates_carries_are_read() {
    // A hole of 500 ms under a breath's band: with an envelope it is a breath as
    // well as a silence, and the limits decide which of the two a 150 ms hole is.
    let (mut api, scratch) = scratch_api();
    let (path, clip, _, _) = project(&mut api, &scratch, false);
    let mut points = Vec::new();
    let mut at = 0.0;
    while at <= 1300.0 {
        let quiet = at >= 400.0 && at < 900.0;
        points.push(EnvelopePoint {
            at_ms: at,
            db: if quiet { -30.0 } else { -10.0 },
        });
        at += 10.0;
    }
    let plan = plan_of(answered(api.dispatch(Request::EditorialCut {
        path,
        clip_id: clip,
        transcript: one_hole(),
        select: EditorialSelect::Candidates {
            indices: vec![0, 1],
        },
        lanes: None,
        limits: Some(LimitsChange {
            min_pause_ms: Some(100.0),
            ..LimitsChange::default()
        }),
        envelope: Some(crate::message::EnvelopeInput {
            source: "ffmpeg astats".to_owned(),
            rate_hz: 16_000,
            window_ms: 10.0,
            hop_ms: 10.0,
            points,
        }),
    })));
    // The silence and the breath in it overlap, and two cuts that overlap are
    // one: what is taken out is the hole, once.
    assert_eq!(plan.cuts.len(), 1, "{plan:#?}");
    assert!((plan.cuts[0].start - 0.46).abs() < 1e-6, "{:?}", plan.cuts);
    assert!((plan.cuts[0].end - 0.84).abs() < 1e-6, "{:?}", plan.cuts);
}

#[test]
fn a_request_whose_character_is_not_one_character_is_refused() {
    let (mut api, scratch) = scratch_api();
    let (path, clip, _, _) = project(&mut api, &scratch, false);
    let mut bad = transcript();
    bad.chars[0].ch = "一二".to_owned();
    let error = error_of(api.dispatch(Request::EditorialCut {
        path,
        clip_id: clip,
        transcript: bad,
        select: EditorialSelect::Chars { from: 0, to: 1 },
        lanes: None,
        limits: None,
        envelope: None,
    }));
    assert!(
        error.message.contains("more than one character"),
        "{error:?}"
    );
}

#[test]
fn the_contract_states_a_reply_for_the_cut() {
    let contract = crate::contract::contract_schema();
    let reply = contract["replies"]["editorial.cut"].to_string();
    assert!(reply.contains("EditorialPlan"), "{reply}");
    for field in [
        "batch", "cuts", "lanes", "captions", "duration", "summary", "notes", "identity",
    ] {
        let plan = &contract["$defs"]["EditorialPlan"];
        assert!(
            plan["properties"].get(field).is_some(),
            "the plan states `{field}`: {plan}"
        );
    }
    let select = &contract["$defs"]["EditorialSelect"];
    assert!(select.to_string().contains("chars"), "{select}");
    // And the request itself was tagged with the method the contract names.
    assert!(
        contract["$defs"]["Request"]
            .to_string()
            .contains("editorial.cut"),
        "the request schema carries the method"
    );
}

#[test]
fn the_batch_speaks_the_wire_vocabulary_for_every_command_a_plan_makes() {
    // Every command a plan makes has a wire spelling: a plan that held one the
    // API cannot say would be a batch a caller could not apply.
    let (mut api, scratch) = scratch_api();
    let (path, clip, _, _) = project(&mut api, &scratch, true);
    let plan = plan_of(answered(api.dispatch(request(
        &path,
        &clip,
        EditorialSelect::Keep {
            ranges: vec![
                crate::message::CharacterRange { from: 0, to: 2 },
                crate::message::CharacterRange { from: 8, to: 10 },
            ],
        },
    ))));
    let crate::wire::Command::Batch { commands } = &plan.batch else {
        panic!("a plan is one batch");
    };
    // A `keep` of two ranges takes out everything between and around them, so
    // the plan is a long one: the picture split at 1.6 and the tail trimmed
    // back, the voice cut with it, the cue re-timed.
    assert!(commands.len() > 4, "{commands:#?}");
    let json = serde_json::to_string(&plan.batch).expect("it serialises");
    let back: crate::wire::Command = serde_json::from_str(&json).expect("and reads back");
    assert_eq!(&back, &plan.batch);
    for command in commands {
        let said = serde_json::to_value(command).expect("a command is JSON");
        assert!(
            said.get("op").is_some(),
            "every command names its op: {said}"
        );
    }
    assert_eq!(
        plan.cuts.len(),
        1,
        "one stretch between the two kept ranges"
    );
    assert_eq!(plan.cuts[0].text, "三四五六七八");
}
