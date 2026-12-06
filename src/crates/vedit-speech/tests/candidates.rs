// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The gap analysis: what makes a silence, a pause and a breath, and the two
//! invariants the cut list is assembled on - a candidate never crosses a
//! sentence boundary, and its suggestion never leaves it.
//!
//! Every case here is arithmetic over a transcript this file spells out, so a
//! failure names a rule rather than a model. The one that matters most is the
//! pair `an_envelope_turns_a_quiet_hole_into_a_breath` and
//! `without_an_envelope_no_breath_is_reported`: with nothing measured there is
//! no breath candidate, and that is asserted rather than left to an empty run.

use vedit_speech::candidates::{self, EnvelopePoint, Kind, Limits, Span};
use vedit_speech::transcript::Transcript;
use vedit_speech::{Char, Fail};

/// A transcript from (character, start, end) rows, the way the models build it.
fn transcript(rows: &[(char, f64, f64)]) -> Transcript {
    Transcript::from_chars(
        rows.iter()
            .map(|(ch, start_ms, end_ms)| Char {
                ch: *ch,
                start_ms: *start_ms,
                end_ms: *end_ms,
            })
            .collect(),
    )
    .expect("a transcript")
}

/// Two sentences with 500 ms between them and no hole inside either.
///
/// `你好。` is 0-400 ms and `再见。` is 900-1300 ms, so the only candidate in it
/// is the gap between them - which is what makes it a fixture for the
/// inter-sentence rule and for nothing else.
fn two_sentences() -> Transcript {
    transcript(&[
        ('你', 0.0, 200.0),
        ('好', 200.0, 400.0),
        ('。', 400.0, 400.0),
        ('再', 900.0, 1100.0),
        ('见', 1100.0, 1300.0),
        ('。', 1300.0, 1300.0),
    ])
}

/// One sentence with a 250 ms hole in it: long enough to pause, too short to be
/// a silence.
fn one_pause() -> Transcript {
    transcript(&[
        ('你', 0.0, 200.0),
        ('好', 200.0, 400.0),
        ('，', 400.0, 400.0),
        ('世', 650.0, 850.0),
        ('界', 850.0, 1050.0),
        ('。', 1050.0, 1050.0),
    ])
}

/// Frames every `step` ms from `from` to `to`, both ends included, at `db`,
/// except inside `quiet` where they are at `quiet_db`.
fn envelope(
    from: f64,
    to: f64,
    step: f64,
    db: f64,
    quiet: Option<((f64, f64), f64)>,
) -> Vec<EnvelopePoint> {
    let mut points = Vec::new();
    let mut at = from;
    while at <= to {
        let level = match quiet {
            Some(((start, end), quiet_db)) if at >= start && at < end => quiet_db,
            _ => db,
        };
        points.push(EnvelopePoint {
            at_ms: at,
            db: level,
        });
        at += step;
    }
    points
}

fn kinds(candidates: &[vedit_speech::Candidate]) -> Vec<Kind> {
    candidates.iter().map(|candidate| candidate.kind).collect()
}

/// The spans of a transcript's sentences, as the punctuation divides it.
fn sentence_spans(transcript: &Transcript) -> Vec<Span> {
    transcript
        .sentences
        .iter()
        .map(|sentence| Span {
            start_ms: sentence.start_ms,
            end_ms: sentence.end_ms,
        })
        .collect()
}

#[test]
fn the_gap_between_two_sentences_is_a_silence() {
    let transcript = two_sentences();
    let found = candidates::candidates(&transcript, None, Limits::default());
    assert_eq!(kinds(&found), vec![Kind::Silence], "{found:#?}");
    let silence = &found[0];
    assert_eq!(
        silence.source,
        Span {
            start_ms: 400.0,
            end_ms: 900.0
        }
    );
    // 60 ms in from each end of the gap, which is the default margin.
    assert_eq!(
        silence.suggested,
        Span {
            start_ms: 460.0,
            end_ms: 840.0
        }
    );
    // The sentence it follows, which is the one whose last character is behind
    // the gap.
    assert_eq!(silence.sentence, 0);
    assert_eq!(silence.energy_db, None);
}

#[test]
fn a_hole_between_two_characters_of_one_sentence_is_a_pause() {
    let transcript = one_pause();
    let found = candidates::candidates(&transcript, None, Limits::default());
    assert_eq!(kinds(&found), vec![Kind::Pause], "{found:#?}");
    assert_eq!(
        found[0].source,
        Span {
            start_ms: 400.0,
            end_ms: 650.0
        }
    );
    assert_eq!(found[0].sentence, 0);
    // A pause is never reported between sentences: this one is inside the only
    // sentence there is.
    assert!(
        found[0].source.inside(&sentence_spans(&transcript)[0]),
        "a pause lies inside its sentence"
    );
}

#[test]
fn an_envelope_turns_a_quiet_hole_into_a_breath() {
    let transcript = one_pause();
    // The hole is 400-650 ms. Around it the sound is at speech level (-10
    // dBFS); inside it, at -30, which is the breath band.
    let envelope = envelope(0.0, 1050.0, 10.0, -10.0, Some(((400.0, 650.0), -30.0)));
    let found = candidates::candidates(&transcript, Some(&envelope), Limits::default());
    assert_eq!(
        kinds(&found),
        vec![Kind::Pause, Kind::Breath],
        "the same hole is a place to cut and a breath to duck: {found:#?}"
    );
    let breath = found
        .iter()
        .find(|candidate| candidate.kind == Kind::Breath)
        .expect("a breath");
    assert_eq!(
        breath.source,
        Span {
            start_ms: 400.0,
            end_ms: 650.0
        }
    );
    // 25 frames 10 ms apart, so the run is 250 ms long: inside 120-700.
    assert_eq!(breath.energy_db, Some(-30.0));
    assert_eq!(
        breath.suggested,
        Span {
            start_ms: 460.0,
            end_ms: 590.0
        }
    );
    assert_eq!(breath.sentence, 0);
}

#[test]
fn without_an_envelope_no_breath_is_reported() {
    let transcript = one_pause();
    let found = candidates::candidates(&transcript, None, Limits::default());
    assert_eq!(kinds(&found), vec![Kind::Pause], "{found:#?}");
    assert!(
        !found.iter().any(|candidate| candidate.kind == Kind::Breath),
        "no envelope measured the hole, so nothing may call it a breath"
    );
    // And it is not that the hole failed a threshold: the same transcript with
    // a quiet envelope does produce one, so the difference is the measurement
    // and only the measurement.
    let quiet = envelope(0.0, 1050.0, 10.0, -10.0, Some(((400.0, 650.0), -30.0)));
    let measured = candidates::candidates(&transcript, Some(&quiet), Limits::default());
    assert!(
        measured
            .iter()
            .any(|candidate| candidate.kind == Kind::Breath),
        "the same hole is a breath once something measures it"
    );
}

#[test]
fn a_breath_outside_the_band_is_not_reported() {
    let transcript = one_pause();
    // The hole at speech level: it is a pause, not an inhale.
    let loud = envelope(0.0, 1050.0, 10.0, -10.0, None);
    let found = candidates::candidates(&transcript, Some(&loud), Limits::default());
    assert!(!found.iter().any(|candidate| candidate.kind == Kind::Breath));
    // And at the room's floor: nothing was heard, so nothing is a breath
    // either. Below the band is the noise, above it is the words.
    let floor = envelope(0.0, 1050.0, 10.0, -10.0, Some(((400.0, 650.0), -70.0)));
    let found = candidates::candidates(&transcript, Some(&floor), Limits::default());
    assert!(!found.iter().any(|candidate| candidate.kind == Kind::Breath));
}

#[test]
fn a_breath_longer_than_max_breath_ms_is_a_silence_not_a_breath() {
    // A 900 ms hole, quiet enough to be a breath but too long to be one.
    let transcript = transcript(&[
        ('你', 0.0, 200.0),
        ('，', 200.0, 200.0),
        ('世', 1100.0, 1300.0),
        ('。', 1300.0, 1300.0),
    ]);
    let quiet = envelope(0.0, 1300.0, 10.0, -10.0, Some(((200.0, 1100.0), -30.0)));
    let found = candidates::candidates(&transcript, Some(&quiet), Limits::default());
    assert_eq!(kinds(&found), vec![Kind::Silence], "{found:#?}");
    // With the ceiling raised it is a breath again, which is what makes the
    // default a threshold rather than a silent filter.
    let raised = Limits {
        max_breath_ms: 1000.0,
        ..Limits::default()
    };
    let found = candidates::candidates(&transcript, Some(&quiet), raised);
    assert_eq!(kinds(&found), vec![Kind::Silence, Kind::Breath]);
}

#[test]
fn a_candidate_never_crosses_a_sentence_boundary() {
    // The case the rule is about: a hole that a careless reading would stretch
    // from the middle of one sentence into the middle of the next. `你好。` is
    // 0-400, `再见。` is 900-1300, and the 500 ms between them belongs to
    // neither: the candidate is the gap, and it reaches into neither sentence.
    let transcript = two_sentences();
    let quiet = envelope(0.0, 1300.0, 10.0, -10.0, Some(((400.0, 900.0), -30.0)));
    let found = candidates::candidates(&transcript, Some(&quiet), Limits::default());
    assert!(!found.is_empty());
    let spans = sentence_spans(&transcript);
    for candidate in &found {
        let covered: Vec<usize> = spans
            .iter()
            .enumerate()
            .filter(|(_, span)| {
                let overlap = candidate.source.end_ms.min(span.end_ms)
                    - candidate.source.start_ms.max(span.start_ms);
                overlap > 1e-6
            })
            .map(|(index, _)| index)
            .collect();
        assert!(
            covered.len() <= 1,
            "{} {candidate:?} covers a stretch of {} sentences: {covered:?}",
            candidate.kind,
            covered.len()
        );
        // Whatever it covers, it covers no *spoken* time of a sentence it does
        // not belong to: a silence between sentences touches each end and
        // nothing else.
        for (index, span) in spans.iter().enumerate() {
            if index == candidate.sentence {
                continue;
            }
            let inside = candidate.source.start_ms >= span.start_ms
                && candidate.source.end_ms <= span.end_ms;
            assert!(
                !inside,
                "{} belongs to sentence {} and lies inside sentence {index}",
                candidate.kind, candidate.sentence
            );
        }
    }
    // The one candidate is the gap itself.
    assert_eq!(kinds(&found), vec![Kind::Silence]);
    assert_eq!(
        found[0].source,
        Span {
            start_ms: 400.0,
            end_ms: 900.0
        }
    );
    assert_eq!(found[0].sentence, 0);
}

#[test]
fn a_suggestion_stays_inside_its_candidate_and_its_sentence() {
    let transcript = one_pause();
    let quiet = envelope(0.0, 1050.0, 10.0, -10.0, Some(((400.0, 650.0), -30.0)));
    let found = candidates::candidates(&transcript, Some(&quiet), Limits::default());
    assert_eq!(found.len(), 2);
    let spans = sentence_spans(&transcript);
    for candidate in &found {
        assert!(
            candidate.suggested.inside(&candidate.source),
            "{} suggests {candidate:?}",
            candidate.kind
        );
        assert!(
            candidate.suggested.inside(&spans[candidate.sentence]),
            "{} suggests outside sentence {}: {candidate:?}",
            candidate.kind,
            candidate.sentence
        );
        // Whole milliseconds, the unit the times arrive in.
        assert_eq!(candidate.suggested.start_ms.fract(), 0.0);
        assert_eq!(candidate.suggested.end_ms.fract(), 0.0);
    }
}

#[test]
fn a_candidate_shorter_than_its_margins_collapses_to_a_point() {
    let transcript = one_pause();
    let wide = Limits {
        lead_ms: 1000.0,
        tail_ms: 1000.0,
        ..Limits::default()
    };
    let found = candidates::candidates(&transcript, None, wide);
    let pause = &found[0];
    assert_eq!(pause.kind, Kind::Pause);
    assert_eq!(
        pause.suggested.start_ms, pause.suggested.end_ms,
        "the margins do not fit, so the suggestion is the point between them"
    );
    assert!(pause.suggested.inside(&pause.source));
}

#[test]
fn an_empty_transcript_has_no_candidates() {
    let transcript = transcript(&[]);
    assert!(transcript.sentences.is_empty());
    let found = candidates::candidates(&transcript, None, Limits::default());
    assert!(found.is_empty());
    // An empty transcript is not a failure: there is nothing to analyse and
    // nothing is claimed.
    candidates::check(&transcript, None, Limits::default())
        .expect("an empty transcript is analysed");
}

#[test]
fn one_sentence_with_no_holes_has_no_candidates() {
    let transcript = transcript(&[('你', 0.0, 200.0), ('好', 200.0, 400.0)]);
    let found = candidates::candidates(&transcript, None, Limits::default());
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn limits_override_the_defaults() {
    let transcript = one_pause();
    // A 250 ms hole is a pause by default, nothing at all once a pause has to
    // be 300 ms, and a silence once the silence threshold drops under it.
    let strict = Limits {
        min_pause_ms: 300.0,
        ..Limits::default()
    };
    assert!(candidates::candidates(&transcript, None, strict).is_empty());
    let loose = Limits {
        min_silence_ms: 200.0,
        ..Limits::default()
    };
    let found = candidates::candidates(&transcript, None, loose);
    assert_eq!(kinds(&found), vec![Kind::Silence], "{found:#?}");
    // A breath's band moves with the limits too.
    let quiet = envelope(0.0, 1050.0, 10.0, -10.0, Some(((400.0, 650.0), -30.0)));
    let deaf = Limits {
        breath_db_high: -40.0,
        ..Limits::default()
    };
    assert!(
        !candidates::candidates(&transcript, Some(&quiet), deaf)
            .iter()
            .any(|candidate| candidate.kind == Kind::Breath)
    );
}

#[test]
fn the_same_inputs_give_the_same_candidates_twice() {
    let transcript = two_sentences();
    let quiet = envelope(0.0, 1300.0, 10.0, -10.0, Some(((400.0, 900.0), -30.0)));
    let once = candidates::candidates(&transcript, Some(&quiet), Limits::default());
    let twice = candidates::candidates(&transcript, Some(&quiet), Limits::default());
    assert_eq!(once, twice);
}

#[test]
fn check_names_what_is_wrong_with_an_envelope() {
    let transcript = one_pause();
    let out_of_order = vec![
        EnvelopePoint {
            at_ms: 100.0,
            db: -30.0,
        },
        EnvelopePoint {
            at_ms: 90.0,
            db: -30.0,
        },
    ];
    let fail = candidates::check(&transcript, Some(&out_of_order), Limits::default())
        .expect_err("points out of order");
    assert!(
        matches!(&fail, Fail::Envelope { why } if why.contains("time order")),
        "{fail}"
    );
    let empty: Vec<EnvelopePoint> = Vec::new();
    let fail = candidates::check(&transcript, Some(&empty), Limits::default())
        .expect_err("an empty envelope");
    assert!(
        matches!(&fail, Fail::Envelope { why } if why.contains("no points")),
        "{fail}"
    );
    let not_a_number = vec![EnvelopePoint {
        at_ms: 10.0,
        db: f64::NAN,
    }];
    let fail = candidates::check(&transcript, Some(&not_a_number), Limits::default())
        .expect_err("a level that is not a number");
    assert!(matches!(fail, Fail::Envelope { .. }), "{fail}");
}

#[test]
fn check_names_what_is_wrong_with_the_limits() {
    let transcript = one_pause();
    let swapped = Limits {
        breath_db_low: -10.0,
        breath_db_high: -40.0,
        ..Limits::default()
    };
    let fail = candidates::check(&transcript, None, swapped).expect_err("a swapped band");
    assert!(
        matches!(&fail, Fail::Limits { why } if why.contains("breathDbLow")),
        "{fail}"
    );
    let negative = Limits {
        min_pause_ms: -1.0,
        ..Limits::default()
    };
    let fail = candidates::check(&transcript, None, negative).expect_err("a negative duration");
    assert!(
        matches!(&fail, Fail::Limits { why } if why.contains("minPauseMs")),
        "{fail}"
    );
}

#[test]
fn a_transcript_with_a_time_that_goes_backwards_is_refused() {
    let fail = Transcript::from_chars(vec![
        Char {
            ch: '好',
            start_ms: 200.0,
            end_ms: 400.0,
        },
        Char {
            ch: '你',
            start_ms: 100.0,
            end_ms: 150.0,
        },
    ])
    .expect_err("characters out of order");
    assert!(
        matches!(&fail, Fail::Transcript { why } if why.contains("before the character")),
        "{fail}"
    );
    let fail = Transcript::from_chars(vec![Char {
        ch: '好',
        start_ms: 400.0,
        end_ms: 200.0,
    }])
    .expect_err("a character that ends before it starts");
    assert!(
        matches!(&fail, Fail::Transcript { why } if why.contains("before it starts")),
        "{fail}"
    );
}
