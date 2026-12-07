// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! `script.compare` and `vocab.suggest` through the API: the read-through of a
//! script against a real take, the word list held against the same take, and the
//! three refusals that must name what is wrong instead of answering anyway.
//!
//! The material is 4.1's own: the `zh-transcribe` take the repository carries
//! (`planner-4.1-transcript.json`, 63 characters) and the script it was read
//! from (`experiments/model-ab/fixtures/reference.txt`). The take says `在处理画面`
//! where the script has `再处理画面`, which is the false positive a one-character
//! term produces and the reason `preselected` exists.

use super::*;
use crate::message::{
    Reply, Request, Response, ScriptItemKind, ScriptLimitsChange, ScriptReport, TranscriptInput,
    VocabularySuggestions,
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

fn report_of(reply: Reply) -> ScriptReport {
    match reply {
        Reply::Script(report) => *report,
        other => panic!(
            "not a read-through: {}",
            serde_json::to_string(&other).unwrap_or_else(|_| "(unprintable)".to_owned())
        ),
    }
}

fn suggestions_of(reply: Reply) -> VocabularySuggestions {
    match reply {
        Reply::Vocabulary(found) => *found,
        other => panic!(
            "not a word list's answer: {}",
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

/// A file of the repository, from this crate's folder.
fn file(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// 4.1's take, as the API carries a transcript.
fn planner_input() -> TranscriptInput {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../vedit-editorial/tests/fixtures/planner-4.1-transcript.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    serde_json::from_str(&text).expect("the carried take is a transcript a request can carry")
}

/// The script the take was read from.
fn script() -> String {
    file("experiments/model-ab/fixtures/reference.txt")
}

/// A project with twenty seconds of video on its main lane, playing at its own
/// speed, and - when `captions` is set - the take's sentences on a caption lane.
fn project(api: &mut Api, scratch: &tempfile::TempDir, captions: bool) -> (String, String) {
    answered(api.dispatch(Request::ProjectCreate {
        location: scratch.path().to_string_lossy().into_owned(),
        name: "read-through".to_owned(),
        video: None,
    }));
    let path = scratch
        .path()
        .join("read-through")
        .to_string_lossy()
        .into_owned();
    // A file that is there: the two methods name a clip of the project, and a
    // clip needs a file behind it.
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
    session
        .apply(&DocCommand::SetTimelineLinkage {
            sequence,
            on: false,
        })
        .expect("linkage off");
    if captions {
        let heard = transcript_of(&planner_input()).expect("the take reads");
        let cues: Vec<concat_doc::commands::Cue> = heard
            .sentences
            .iter()
            .map(|sentence| concat_doc::commands::Cue {
                start: secs(sentence.start_ms / 1000.0),
                len: length((sentence.end_ms - sentence.start_ms) / 1000.0),
                words: sentence.text.clone(),
                times: vec![dm::TimedWord {
                    start: 0.0,
                    end: (sentence.end_ms - sentence.start_ms) / 1000.0,
                    from: 0,
                    to: sentence.text.chars().count() as u32,
                    keyword: false,
                }],
                heard: None,
            })
            .collect();
        session
            .apply(&DocCommand::PlaceCaptions {
                cues,
                look: dm::CaptionLook::default(),
                lane: None,
            })
            .expect("a caption lane");
    }
    (path, clip.to_string())
}

fn read_through(
    path: &str,
    clip_id: &str,
    script: &str,
    limits: Option<ScriptLimitsChange>,
) -> Request {
    Request::ScriptCompare {
        path: path.to_owned(),
        clip_id: clip_id.to_owned(),
        transcript: planner_input(),
        script: script.to_owned(),
        limits,
    }
}

fn word_list(path: &str, clip_id: &str, vocabulary: &str, snapshot: bool) -> Request {
    Request::VocabSuggest {
        path: path.to_owned(),
        clip_id: clip_id.to_owned(),
        transcript: planner_input(),
        vocabulary: vocabulary.to_owned(),
        snapshot,
    }
}

#[test]
fn the_read_through_names_what_was_skipped_and_what_was_added_and_invents_no_time() {
    let (mut api, scratch) = scratch_api();
    let (path, clip) = project(&mut api, &scratch, true);
    // The script as typed, with one clause the reading went without (最后呢) and
    // one the reading said that the script does not have (另外还有一点).
    let script = script()
        .replace("最后呢，", "")
        .replace("那个，", "那个，另外还有一点，");
    let report = report_of(answered(
        api.dispatch(read_through(&path, &clip, &script, None)),
    ));

    println!(
        "[real] {} items · {} matched · {} missing · {} extra · {} restarted · {} repeated",
        report.items.len(),
        report.summary.matched,
        report.summary.missing,
        report.summary.extra,
        report.summary.restarted,
        report.summary.repeated
    );
    for line in &report.summary.lines {
        println!("[real] {line}");
    }

    // Both halves of the same defect: a clause skipped and a clause added.
    assert!(report.summary.missing >= 1, "{:?}", report.summary);
    assert!(report.summary.extra >= 1, "{:?}", report.summary);

    // The skipped clause: where it is in the script, the two stretches that were
    // heard either side of it, and no time of its own - nothing was said there.
    let missing = report
        .items
        .iter()
        .find(|item| item.kind == ScriptItemKind::Missing && item.script_text.is_some())
        .expect("a skipped clause");
    assert_eq!(
        missing.script_text.as_deref(),
        Some("另外还有一点"),
        "{:?}",
        missing
    );
    assert!(missing.script.is_some(), "its place in the script");
    assert_eq!(missing.heard, None, "it was not heard");
    assert_eq!(missing.time, None, "and it has no time of its own");
    assert_eq!(missing.heard_text, None);
    let before = missing.near_before.expect("the last stretch that matched");
    let after = missing.near_after.expect("the next stretch that matched");
    assert!(
        before.time.end_ms > 0.0 && after.time.start_ms > before.time.end_ms,
        "the two sides are heard, in order: {before:?} then {after:?}"
    );

    // What was said without the script, quoted as the transcript has it.
    let extra = report
        .items
        .iter()
        .find(|item| item.kind == ScriptItemKind::Extra)
        .expect("a clause the script does not have");
    assert_eq!(extra.heard_text.as_deref(), Some("最后呢"), "{extra:?}");
    assert_eq!(extra.script, None, "the script does not have it");
    assert!(extra.time.is_some(), "it was said, so it has a time");
    assert!(
        extra.script_text.is_none(),
        "and nothing to quote from the script"
    );

    // Identity: which clip, how long the script is, how many characters were
    // heard, and the timeline itself.
    assert_eq!(report.identity.clip_id, clip);
    assert_eq!(report.identity.transcript.chars, 63, "4.1's own take");
    assert!(report.identity.script_chars > 60, "{:?}", report.identity);
    assert!(report.identity.limits_overridden.is_empty());
    assert!(
        report.identity.snapshot.contains("picture["),
        "{}",
        report.identity.snapshot
    );
    assert_eq!(report.limits.merge_gap_chars, 1);
    assert_eq!(report.limits.max_cells, 25_000_000);

    // And on the wire: the words are the crate's, and a `missing` without a time
    // has no `time` key at all rather than a null one.
    let wire = serde_json::to_value(&report).expect("the report serialises");
    let items = wire["items"].as_array().expect("items");
    let skipped = items
        .iter()
        .find(|item| item["scriptText"] == "另外还有一点")
        .expect("the skipped clause on the wire");
    assert_eq!(skipped["kind"], "missing");
    assert!(skipped.get("time").is_none(), "{skipped}");
    assert!(skipped.get("nearBefore").is_some(), "{skipped}");
    assert!(skipped.get("nearAfter").is_some(), "{skipped}");
    assert!(
        items.iter().any(|item| item["kind"] == "extra"),
        "an extra is on the wire too"
    );
}

#[test]
fn the_take_read_as_written_has_nothing_to_report_beyond_the_punctuation() {
    // The proof that the alignment does not report the writer's commas: the same
    // script, read as typed, comes back as matched stretches and nothing else.
    let (mut api, scratch) = scratch_api();
    let (path, clip) = project(&mut api, &scratch, false);
    let report = report_of(answered(api.dispatch(read_through(
        &path,
        &clip,
        &script(),
        None,
    ))));
    assert!(
        report
            .items
            .iter()
            .all(|item| item.kind == ScriptItemKind::Matched),
        "{}",
        serde_json::to_string(&report.items).expect("serialises")
    );
    assert_eq!(report.summary.matched, report.items.len());
    assert!(report.summary.lines.is_empty(), "{:?}", report.summary);
}

#[test]
fn the_word_list_finds_the_false_positive_in_a_cue_and_does_not_tick_it() {
    let (mut api, scratch) = scratch_api();
    let (path, clip) = project(&mut api, &scratch, true);
    let found = suggestions_of(answered(api.dispatch(word_list(
        &path,
        &clip,
        "# 4.3's list for this take\n再=在\n转场=转厂\n",
        true,
    ))));

    println!(
        "[real] {} suggestion(s), {} ticked: {:?}",
        found.suggestions.len(),
        found.preselected.len(),
        found
            .suggestions
            .iter()
            .map(|suggestion| (
                suggestion.was.as_str(),
                suggestion.now.as_str(),
                suggestion.confidence,
                suggestion.preselected
            ))
            .collect::<Vec<_>>()
    );

    // 在 in 在处理画面 is a preposition: one character, 0.35, not ticked, and the
    // cue that says it is named.
    assert_eq!(found.suggestions.len(), 1, "{found:?}");
    let hit = &found.suggestions[0];
    assert_eq!((hit.was.as_str(), hit.now.as_str()), ("在", "再"));
    assert_eq!(hit.confidence, 0.35);
    assert!(!hit.preselected);
    assert_eq!(hit.conflict, None);
    assert!(
        found.preselected.is_empty(),
        "a 0.35 hit is left to a person"
    );
    assert!(hit.time.start_ms >= 11_000.0, "{hit:?}");
    let cue = hit.cue.clone().expect("the second cue says it");
    assert!(!cue.clip_id.is_empty());
    assert!(cue.to > cue.from);
    assert!(!hit.why.is_empty(), "every hit says why");

    // What the answer was made from.
    assert_eq!(found.identity.terms, 2);
    assert!(found.identity.snapshot);
    assert_eq!(found.identity.transcript.chars, 63);
    assert!(
        found.identity.timeline.contains("caption["),
        "{}",
        found.identity.timeline
    );
}

#[test]
fn a_word_list_without_the_timeline_previews_the_words_alone() {
    let (mut api, scratch) = scratch_api();
    let (path, clip) = project(&mut api, &scratch, false);
    let found = suggestions_of(answered(api.dispatch(word_list(
        &path,
        &clip,
        "再=在\n转场=转厂\n",
        false,
    ))));
    assert_eq!(found.suggestions.len(), 1, "{found:?}");
    assert_eq!(found.suggestions[0].cue, None, "nothing was placed");
    assert_eq!(found.suggestions[0].confidence, 0.35);
    assert!(found.preselected.is_empty());
    assert!(!found.identity.snapshot);
}

#[test]
fn a_clip_that_does_not_play_at_its_own_pace_is_refused_by_name() {
    let (mut api, scratch) = scratch_api();
    let (path, clip) = project(&mut api, &scratch, true);
    let anchor: dm::ItemId = clip.parse().expect("a clip's id");
    api.sessions
        .get_mut(&key_of(&path))
        .expect("the project")
        .apply(&DocCommand::SetClipSpeed {
            item: anchor,
            speed: dm::Speed::new(3, 2).expect("one and a half"),
            ripple: false,
        })
        .expect("the clip plays at 1.5x");

    // Both methods read the same clock, so both refuse in the same sentence.
    let refused = error_of(api.dispatch(read_through(&path, &clip, &script(), None)));
    println!("[real] script.compare: {}", refused.message);
    assert!(refused.message.contains(&clip), "{}", refused.message);
    assert!(
        refused.message.contains("does not play at its own pace"),
        "{}",
        refused.message
    );
    assert!(refused.message.contains("1.5"), "{}", refused.message);

    let refused = error_of(api.dispatch(word_list(&path, &clip, "再=在\n", true)));
    println!("[real] vocab.suggest: {}", refused.message);
    assert!(
        refused.message.contains("does not play at its own pace"),
        "{}",
        refused.message
    );
}

#[test]
fn a_comparison_too_long_to_align_is_refused_with_the_numbers() {
    let (mut api, scratch) = scratch_api();
    let (path, clip) = project(&mut api, &scratch, false);
    // A script with nothing in common with the take, read backwards so that not
    // even its ends match: the alignment settles the common head and tail before
    // it measures anything, and a pair that agrees where it starts and ends is
    // answered without a table whatever the limit says.
    let nothing_alike: String = script().chars().rev().collect();
    let refused = error_of(api.dispatch(read_through(
        &path,
        &clip,
        &nothing_alike,
        Some(ScriptLimitsChange {
            max_cells: Some(16),
            ..ScriptLimitsChange::default()
        }),
    )));
    println!("[real] {}", refused.message);
    assert!(
        refused.message.contains("needs a table"),
        "{}",
        refused.message
    );
    assert!(refused.message.contains("16"), "{}", refused.message);
    assert!(
        refused.message.contains("raise the limit"),
        "it says what to do about it: {}",
        refused.message
    );

    // The same comparison, one threshold raised: it runs, and the reply says
    // which value applied rather than the default it came from.
    let report = report_of(answered(api.dispatch(read_through(
        &path,
        &clip,
        &script(),
        Some(ScriptLimitsChange {
            max_cells: Some(1_000_000),
            merge_gap_chars: Some(0),
            ..ScriptLimitsChange::default()
        }),
    ))));
    assert_eq!(report.limits.max_cells, 1_000_000);
    assert_eq!(report.limits.merge_gap_chars, 0);
    assert_eq!(
        report.identity.limits_overridden,
        ["mergeGapChars".to_owned(), "maxCells".to_owned()],
        "the fields it was given, in the order the wire spells them"
    );
    // At zero the two texts may not fall out of step at all, so the one
    // character the take misread - 在 for 再 - is now its own finding.
    assert!(report.summary.missing >= 1, "{:?}", report.summary);
    assert!(report.summary.extra >= 1, "{:?}", report.summary);
}

#[test]
fn a_line_that_is_not_a_term_is_refused_with_its_line_number() {
    let (mut api, scratch) = scratch_api();
    let (path, clip) = project(&mut api, &scratch, false);
    let refused = error_of(api.dispatch(word_list(&path, &clip, "再=在\n转场转厂\n", true)));
    println!("[real] {}", refused.message);
    assert!(refused.message.contains("term 2"), "{}", refused.message);
    assert!(refused.message.contains('='), "{}", refused.message);

    // And a spelling the list already has, with the line that had it first.
    let refused = error_of(api.dispatch(word_list(&path, &clip, "再=在\n再=载\n", true)));
    println!("[real] {}", refused.message);
    assert!(refused.message.contains("term 2"), "{}", refused.message);
    assert!(refused.message.contains("term 1"), "{}", refused.message);
}

#[test]
fn a_clip_the_project_does_not_have_is_refused_by_name() {
    let (mut api, scratch) = scratch_api();
    let (path, _clip) = project(&mut api, &scratch, false);
    for refused in [
        error_of(api.dispatch(read_through(&path, "nope", &script(), None))),
        error_of(api.dispatch(word_list(&path, "nope", "再=在\n", false))),
    ] {
        assert!(refused.message.contains("nope"), "{}", refused.message);
    }
}

#[test]
#[cfg(feature = "schema")]
fn the_contract_names_both_methods_and_their_replies() {
    // The registration itself: a method the schema does not answer is a method
    // no caller can discover, and the contract's own test cannot see that this
    // file exists.
    let contract = crate::contract::contract_schema();
    let replies = contract["replies"].as_object().expect("replies");
    for method in ["script.compare", "vocab.suggest"] {
        let reply = replies.get(method).unwrap_or_else(|| panic!("{method}"));
        assert!(reply.is_object(), "{method}: {reply}");
        assert!(
            reply.get("$ref").is_some() || reply.get("oneOf").is_some(),
            "{method} replies with a type, not an empty object: {reply}"
        );
    }
}
