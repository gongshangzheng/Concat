// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! `speech.candidates` through the API: the reply's shape, the identity that
//! makes two runs comparable field by field, the limits that actually applied,
//! and the refusals that name what is missing instead of answering an empty
//! list.
//!
//! Nothing here needs a model or a decoder. The transcript and the envelope
//! arrive in the request, which is the whole point of the method: the clip is
//! only read for its identity, so a fourteen-byte file is enough to stand where
//! a recording would.

use super::*;
use crate::message::{
    CandidateKind, CandidatesReport, EnvelopeInput, EnvelopePoint, LimitsChange, Reply, Request,
    Response, TranscriptChar, TranscriptInput,
};

/// An API with its own scratch config and data folders, and a sink that
/// drops events.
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

fn candidates_of(reply: Reply) -> CandidatesReport {
    match reply {
        Reply::Candidates(report) => *report,
        other => panic!(
            "not a report: {}",
            serde_json::to_string(&other).unwrap_or_else(|_| "(unprintable)".to_owned())
        ),
    }
}

/// A project with one sound clip over a tiny file, and the clip's id. The
/// document is filled in through the command layer, so the clip is the one the
/// window would make and the file is never probed: this method reads a file's
/// size and, when asked, its digest, and nothing else.
fn project_with_a_clip(api: &mut Api, scratch: &tempfile::TempDir) -> (String, String, String) {
    answered(api.dispatch(Request::ProjectCreate {
        location: scratch.path().to_string_lossy().into_owned(),
        name: "gaps".to_owned(),
        video: None,
    }));
    let path = scratch.path().join("gaps").to_string_lossy().into_owned();
    let source = scratch.path().join("clip.wav");
    std::fs::write(&source, b"RIFF....WAVEfmt ").expect("a source file");
    let source = source.to_string_lossy().into_owned();
    let session = api.sessions.get_mut(&key_of(&path)).expect("the project");
    let media = session
        .apply(&DocCommand::AddMedia {
            media: dm::Media {
                path: source.clone(),
                name: "clip.wav".to_owned(),
                kind: dm::MediaKind::Audio,
                length: Some(
                    concat_doc::TickLen::try_from(
                        concat_doc::Tick::from_display_seconds(20.0)
                            .expect("a place")
                            .get(),
                    )
                    .expect("a length"),
                ),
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
            start: concat_doc::Tick::from_display_seconds(0.0).expect("a place"),
        })
        .expect("a clip")
        .applied
        .created
        .expect("a clip")
        .typed()
        .expect("a clip's id");
    (path, source, clip.to_string())
}

/// Two sentences with 500 ms between them: one silence and nothing else.
fn transcript() -> TranscriptInput {
    let rows = [
        ('你', 0.0, 200.0),
        ('好', 200.0, 400.0),
        ('。', 400.0, 400.0),
        ('再', 900.0, 1100.0),
        ('见', 1100.0, 1300.0),
        ('。', 1300.0, 1300.0),
    ];
    rows_of(rows)
}

/// One sentence with a 500 ms hole in it - the comma's gap - which is where a
/// breath is heard: an inhale between two thoughts is a silence first, and only
/// a hole inside a sentence is looked at for one.
fn one_hole() -> TranscriptInput {
    let rows = [
        ('你', 0.0, 200.0),
        ('好', 200.0, 400.0),
        ('，', 400.0, 400.0),
        ('再', 900.0, 1100.0),
        ('见', 1100.0, 1300.0),
        ('。', 1300.0, 1300.0),
    ];
    rows_of(rows)
}

fn rows_of(rows: [(char, f64, f64); 6]) -> TranscriptInput {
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

/// 131 points, 10 ms apart, -10 dBFS around and -30 inside the 400-900 ms gap.
fn envelope() -> EnvelopeInput {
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
    EnvelopeInput {
        source: "ffmpeg astats".to_owned(),
        rate_hz: 16_000,
        window_ms: 10.0,
        hop_ms: 10.0,
        points,
    }
}

fn request(path: &str, clip_id: &str) -> Request {
    Request::SpeechCandidates {
        path: path.to_owned(),
        clip_id: clip_id.to_owned(),
        transcript: transcript(),
        envelope: None,
        limits: None,
        digest: false,
    }
}

#[test]
fn the_reply_carries_the_candidates_the_limits_that_applied_and_the_identity() {
    let (mut api, scratch) = scratch_api();
    let (path, source, clip) = project_with_a_clip(&mut api, &scratch);
    let report = candidates_of(answered(api.dispatch(request(&path, &clip))));

    assert_eq!(report.clip_id, clip);
    assert_eq!(report.candidates.len(), 1, "{report:#?}");
    let silence = &report.candidates[0];
    assert_eq!(silence.kind, CandidateKind::Silence);
    assert_eq!(
        (silence.source.start_ms, silence.source.end_ms),
        (400.0, 900.0)
    );
    // 60 ms in from each end of the gap: the defaults, which the report repeats
    // because they are the values that applied.
    assert_eq!(
        (silence.suggested.start_ms, silence.suggested.end_ms),
        (460.0, 840.0)
    );
    assert_eq!(silence.sentence, 0);
    assert_eq!(silence.energy_db, None);

    // The limits are the ones that decided the answer.
    assert_eq!(report.limits.min_silence_ms, 300.0);
    assert_eq!(report.limits.min_pause_ms, 120.0);
    assert_eq!(report.limits.lead_ms, 60.0);
    assert!(
        report.identity.limits_overridden.is_empty(),
        "nothing was overridden"
    );

    // The identity: the file, how it was timed, and what measured it (nothing).
    assert_eq!(report.identity.source.path, source);
    assert_eq!(report.identity.source.size_bytes, 16);
    assert_eq!(
        report.identity.source.sha256, None,
        "a digest is asked for, not assumed"
    );
    assert_eq!(report.identity.source.clip_id, clip);
    assert_eq!(report.identity.transcript.timing, "fuse");
    assert_eq!(report.identity.transcript.source, "zh-transcribe --json");
    assert_eq!(report.identity.transcript.chars, 6);
    assert_eq!(report.identity.transcript.sentences, 2);
    assert_eq!(report.identity.transcript.first_ms, 0.0);
    assert_eq!(report.identity.transcript.last_ms, 1300.0);
    assert!(
        report.identity.envelope.is_none(),
        "nothing measured the sound"
    );
    // The sentences a candidate is audited against are in the reply, so a
    // caller can check the one invariant this method promises.
    assert_eq!(report.identity.sentences.len(), 2);
    assert_eq!(report.identity.sentences[0].start_ms, 0.0);
    assert_eq!(report.identity.sentences[0].end_ms, 400.0);
    assert_eq!(report.identity.sentences[1].start_ms, 900.0);
}

#[test]
fn an_envelope_in_the_request_is_what_makes_a_breath() {
    let (mut api, scratch) = scratch_api();
    let (path, _, clip) = project_with_a_clip(&mut api, &scratch);
    let with = Request::SpeechCandidates {
        path: path.clone(),
        clip_id: clip.clone(),
        transcript: one_hole(),
        envelope: Some(envelope()),
        limits: None,
        digest: false,
    };
    let report = candidates_of(answered(api.dispatch(with)));
    let breath = report
        .candidates
        .iter()
        .find(|candidate| candidate.kind == CandidateKind::Breath)
        .expect("the 500 ms hole measured at -30 dBFS is a breath");
    assert_eq!(
        (breath.source.start_ms, breath.source.end_ms),
        (400.0, 900.0)
    );
    assert_eq!(breath.energy_db, Some(-30.0));
    // The envelope's own identity is echoed, so the measurement can be repeated.
    let identity = report.identity.envelope.as_ref().expect("an envelope");
    assert_eq!(identity.source, "ffmpeg astats");
    assert_eq!(identity.rate_hz, 16_000);
    assert_eq!(identity.window_ms, 10.0);
    assert_eq!(identity.hop_ms, 10.0);
    assert_eq!(identity.points, 131);
    assert_eq!(identity.first_ms, 0.0);
    assert_eq!(identity.last_ms, 1300.0);

    // The same request without it holds no breath at all, which is the branch
    // the method documents rather than an empty list that could be misread.
    let bare = Request::SpeechCandidates {
        path,
        clip_id: clip,
        transcript: one_hole(),
        envelope: None,
        limits: None,
        digest: false,
    };
    let report = candidates_of(answered(api.dispatch(bare)));
    assert!(
        !report
            .candidates
            .iter()
            .any(|candidate| candidate.kind == CandidateKind::Breath),
        "{report:#?}"
    );
}

#[test]
fn the_limits_reported_are_the_ones_that_applied() {
    let (mut api, scratch) = scratch_api();
    let (path, _, clip) = project_with_a_clip(&mut api, &scratch);
    let overridden = Request::SpeechCandidates {
        path: path.clone(),
        clip_id: clip.clone(),
        transcript: transcript(),
        envelope: None,
        limits: Some(LimitsChange {
            min_silence_ms: Some(450.0),
            lead_ms: Some(20.0),
            ..LimitsChange::default()
        }),
        digest: false,
    };
    let report = candidates_of(answered(api.dispatch(overridden)));
    assert_eq!(report.limits.min_silence_ms, 450.0);
    assert_eq!(report.limits.lead_ms, 20.0);
    // The rest are the defaults, unchanged, and the report says which two were
    // not.
    assert_eq!(report.limits.min_pause_ms, 120.0);
    assert_eq!(
        report.identity.limits_overridden,
        vec!["minSilenceMs".to_owned(), "leadMs".to_owned()]
    );
    // 450 is still under the 500 ms gap, and the narrower lead shows in the
    // suggestion.
    assert_eq!(report.candidates.len(), 1);
    assert_eq!(
        (
            report.candidates[0].suggested.start_ms,
            report.candidates[0].suggested.end_ms
        ),
        (420.0, 840.0)
    );

    // A threshold the gap does not reach leaves nothing: the empty list means
    // the hole was too short, and the reply says so by carrying the 600.
    let strict = Request::SpeechCandidates {
        path,
        clip_id: clip,
        transcript: transcript(),
        envelope: None,
        limits: Some(LimitsChange {
            min_silence_ms: Some(600.0),
            ..LimitsChange::default()
        }),
        digest: false,
    };
    let report = candidates_of(answered(api.dispatch(strict)));
    assert!(report.candidates.is_empty());
    assert_eq!(report.limits.min_silence_ms, 600.0);
}

#[test]
fn the_same_request_twice_gives_the_same_reply_field_by_field() {
    let (mut api, scratch) = scratch_api();
    let (path, _, clip) = project_with_a_clip(&mut api, &scratch);
    let with_digest = Request::SpeechCandidates {
        path,
        clip_id: clip,
        transcript: transcript(),
        envelope: Some(envelope()),
        limits: None,
        digest: true,
    };
    let once = serde_json::to_value(answered(api.dispatch(with_digest.clone()))).expect("json");
    let twice = serde_json::to_value(answered(api.dispatch(with_digest))).expect("json");
    assert_eq!(once, twice);
    // The digest is the file's, so the identity says which bytes were analysed.
    let hash = once["identity"]["source"]["sha256"]
        .as_str()
        .expect("a digest");
    assert_eq!(hash.len(), 64);
    let path = once["identity"]["source"]["path"].as_str().expect("a path");
    assert_eq!(
        hash,
        vedit_speech::sha256::hex_of_file(std::path::Path::new(path))
            .expect("the same bytes")
            .0
    );
}

#[test]
fn a_request_that_cannot_be_analysed_says_what_is_wrong() {
    let (mut api, scratch) = scratch_api();
    let (path, _, clip) = project_with_a_clip(&mut api, &scratch);

    // A transcript timed by a word the API does not have.
    let mut mistimed = transcript();
    mistimed.timing = "approximate".to_owned();
    let error = error_of(api.dispatch(Request::SpeechCandidates {
        path: path.clone(),
        clip_id: clip.clone(),
        transcript: mistimed,
        envelope: None,
        limits: None,
        digest: false,
    }));
    assert!(error.message.contains("fuse or coarse"), "{error:?}");

    // A character that is more than one character.
    let mut doubled = transcript();
    doubled.chars[2].ch = "。任".to_owned();
    let error = error_of(api.dispatch(Request::SpeechCandidates {
        path: path.clone(),
        clip_id: clip.clone(),
        transcript: doubled,
        envelope: None,
        limits: None,
        digest: false,
    }));
    assert!(error.message.contains("character 2"), "{error:?}");

    // A transcript whose times run backwards: named by position.
    let mut backwards = transcript();
    backwards.chars[4].start_ms = 100.0;
    let error = error_of(api.dispatch(Request::SpeechCandidates {
        path: path.clone(),
        clip_id: clip.clone(),
        transcript: backwards,
        envelope: None,
        limits: None,
        digest: false,
    }));
    assert!(error.message.contains("character 4"), "{error:?}");

    // An envelope out of order: refused with the reason, not sorted quietly.
    let mut shuffled = envelope();
    shuffled.points.swap(10, 20);
    let error = error_of(api.dispatch(Request::SpeechCandidates {
        path: path.clone(),
        clip_id: clip.clone(),
        transcript: transcript(),
        envelope: Some(shuffled),
        limits: None,
        digest: false,
    }));
    assert!(error.message.contains("time order"), "{error:?}");

    // Limits that would find nothing: named field by field.
    let error = error_of(api.dispatch(Request::SpeechCandidates {
        path: path.clone(),
        clip_id: clip.clone(),
        transcript: transcript(),
        envelope: None,
        limits: Some(LimitsChange {
            breath_db_low: Some(-10.0),
            breath_db_high: Some(-40.0),
            ..LimitsChange::default()
        }),
        digest: false,
    }));
    assert!(error.message.contains("breathDbLow"), "{error:?}");

    // A clip that is not on the timeline: named.
    let error = error_of(api.dispatch(request(&path, "i9999")));
    assert!(error.message.contains("i9999"), "{error:?}");

    // A project that is not open: refused, not silently analysed.
    let error = error_of(api.dispatch(request("D:\\nowhere", &clip)));
    assert!(!error.message.is_empty());
}

/// The request survives the wire as the contract spells it: camelCase field
/// names, `method` naming the call, and the two input blocks nested whole.
#[test]
fn the_request_reads_and_writes_as_the_contract_spells_it() {
    let json = serde_json::json!({
        "method": "speech.candidates",
        "path": "D:/projects/gaps",
        "clipId": "i7",
        "transcript": {
            "timing": "coarse",
            "chars": [
                { "ch": "你", "startMs": 0.0, "endMs": 200.0 },
                { "ch": "。", "startMs": 200.0, "endMs": 200.0 }
            ]
        },
        "envelope": {
            "rateHz": 16000,
            "windowMs": 10.0,
            "hopMs": 10.0,
            "points": [ { "atMs": 0.0, "db": -30.0 } ]
        },
        "limits": { "minPauseMs": 150.0 },
        "digest": true
    });
    let request: Request = serde_json::from_value(json.clone()).expect("the contract's shape");
    let Request::SpeechCandidates {
        transcript,
        envelope,
        limits,
        digest,
        ..
    } = &request
    else {
        panic!("not the gap analysis: {request:?}");
    };
    assert_eq!(transcript.timing, "coarse");
    assert_eq!(
        transcript.source, "",
        "a field left out is empty, not refused"
    );
    assert_eq!(transcript.chars.len(), 2);
    assert_eq!(transcript.chars[1].ch, "。");
    assert_eq!(envelope.as_ref().expect("an envelope").points.len(), 1);
    assert_eq!(limits.as_ref().expect("limits").min_pause_ms, Some(150.0));
    assert!(digest);
    // The limits block only serializes the fields that were given, so a caller
    // that overrides nothing sends nothing, and what comes out reads back as
    // the same request.
    let written = serde_json::to_value(&request).expect("json");
    let again: Request = serde_json::from_value(written.clone()).expect("its own output");
    assert_eq!(again, request);
    assert_eq!(written["method"], "speech.candidates");
    assert_eq!(
        written["params"],
        serde_json::Value::Null,
        "no params wrapper"
    );
    assert!(written.get("limits").is_some() && written.get("envelope").is_some());
    assert_eq!(written["transcript"]["chars"][0]["startMs"], 0.0);
}

#[cfg(feature = "schema")]
#[test]
fn the_contract_states_a_reply_for_the_gap_analysis() {
    // The reply schema comes from the type, so a field renamed above shows up in
    // the published contract rather than in a doc that drifted from it. The
    // method list itself is held to the request enum by the contract's own
    // test, which fails when a method is added without a reply.
    let contract = crate::contract::contract_schema();
    let reply = &contract["replies"]["speech.candidates"];
    assert!(!reply.is_null(), "the method has a reply");
    // The reply is a `$ref` into the shared definitions; the fields are there.
    let reference = reply["$ref"]
        .as_str()
        .expect("the reply names a definition");
    assert_eq!(reference, "#/$defs/CandidatesReport");
    let report = &contract["$defs"]["CandidatesReport"];
    let text = report.to_string();
    for field in ["candidates", "limits", "identity"] {
        assert!(text.contains(field), "the report names {field}");
    }
    let candidate = contract["$defs"]["CandidateInfo"].to_string();
    for field in ["kind", "source", "suggested", "sentence", "energyDb"] {
        assert!(candidate.contains(field), "a candidate names {field}");
    }
    let identity = contract["$defs"]["AnalysisIdentity"].to_string();
    for field in [
        "source",
        "transcript",
        "envelope",
        "limitsOverridden",
        "sentences",
    ] {
        assert!(identity.contains(field), "the identity names {field}");
    }
    let source = contract["$defs"]["SourceIdentity"].to_string();
    assert!(source.contains("sha256") && source.contains("sizeBytes"));
    let kinds = contract["$defs"]["CandidateKind"].to_string();
    assert!(kinds.contains("silence") && kinds.contains("pause") && kinds.contains("breath"));
}
