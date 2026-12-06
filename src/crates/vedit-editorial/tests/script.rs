// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The read-through on the material the repository carries, and on a script long
//! enough to be worth timing.
//!
//! The sample in `experiments/model-ab` is the real thing: the reference text is
//! the script a person read, and the transcript `results.json` records for the
//! same twenty seconds - the aligner's own character times, from `timed_chars` -
//! is what was heard. It was read as written, so the plain comparison finds
//! nothing: the script says `口播剪辑。那个，` where the transcript has
//! `口播剪辑那个`, and punctuation is not aligned.
//!
//! The four kinds of finding are therefore shown on the same material with one
//! edit each - a clause left out of the reading, a clause the script does not
//! have, a clause said twice, and a clause the script repeats on purpose - so
//! every number in the output is the aligner's own: the characters are the
//! sample's, and the times are its times, moved by the length of the stretch that
//! was spliced in. Nothing is invented, and the two files are read and never
//! written.
//!
//! These tests read files, which the crate itself never does; that is why they
//! are here and not in `src`.

use std::path::PathBuf;
use std::time::Instant;

use vedit_editorial::script::{Kind, Limits, Report, chars_of, compare};
use vedit_speech::sensevoice::is_spoken;
use vedit_speech::{Char, Transcript, sha256};

/// The sample's script, as the read-through copy would be typed.
fn script() -> String {
    fixture("fixtures/reference.txt")
}

fn fixture(name: &str) -> String {
    let path = fixture_path(name);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .join("experiments/model-ab")
        .join(name)
}

/// The transcript `results.json` records for the sample.
///
/// The text is the pipeline's own and the times are its `timed_chars`, stitched
/// the way [`Transcript::fuse`] stitches an aligner's answer: a spoken character
/// takes the next time in order, and punctuation takes none and sits at the end of
/// the character before it.
fn sample() -> Transcript {
    let results: serde_json::Value =
        serde_json::from_str(&fixture("results.json")).expect("results.json is JSON");
    let pipeline = &results["pipelines"][0];
    let text = pipeline["text"].as_str().expect("the pipeline's text");
    let timed: Vec<Char> = pipeline["timed_chars"]
        .as_array()
        .expect("the timed characters")
        .iter()
        .map(|at| Char {
            ch: at["char"]
                .as_str()
                .expect("a character")
                .chars()
                .next()
                .expect("one character"),
            start_ms: at["start_ms"].as_f64().expect("a start"),
            end_ms: at["end_ms"].as_f64().expect("an end"),
        })
        .collect();

    let mut chars = Vec::with_capacity(text.chars().count());
    let mut next = timed.iter();
    let mut last_end = 0.0;
    for ch in text.chars() {
        if ch.is_whitespace() {
            continue;
        }
        let times = if is_spoken(ch) {
            let at = next.next().expect("a time for every spoken character");
            assert_eq!(at.ch, ch, "the times are in the text's own order");
            last_end = at.end_ms;
            (at.start_ms, at.end_ms)
        } else {
            (last_end, last_end)
        };
        chars.push(Char {
            ch,
            start_ms: times.0,
            end_ms: times.1,
        });
    }
    assert!(next.next().is_none(), "every time was used");
    Transcript::from_chars(chars).expect("the aligner's times are in order")
}

/// The characters `spoken` covers in `transcript`, punctuation between them and
/// all: from its first character up to one past the punctuation that closes it,
/// so a copy spliced in reads as the sentence it was.
fn block(transcript: &Transcript, spoken: &str) -> (usize, usize) {
    let wanted: Vec<char> = spoken.chars().collect();
    let chars = &transcript.chars;
    for start in 0..chars.len() {
        if chars[start].ch != wanted[0] {
            continue;
        }
        let (mut at, mut matched) = (start, 0);
        while at < chars.len() {
            if !is_spoken(chars[at].ch) {
                at += 1;
                continue;
            }
            if chars[at].ch != wanted[matched] {
                break;
            }
            matched += 1;
            at += 1;
            if matched == wanted.len() {
                while at < chars.len() && !is_spoken(chars[at].ch) && !chars[at].ch.is_whitespace()
                {
                    at += 1;
                }
                return (start, at);
            }
        }
    }
    panic!("`{spoken}` is not in the transcript as one run");
}

/// The reading with one more go at `spoken` spliced in straight after it.
///
/// The second attempt's first character starts where the first attempt's last one
/// ended, and everything after it moves up by that much: the times are the
/// sample's own, moved by the length of what was spliced, not new numbers.
fn said_twice(transcript: &Transcript, spoken: &str) -> Transcript {
    let (start, end) = block(transcript, spoken);
    let again = transcript.chars[end - 1].end_ms - transcript.chars[start].start_ms;
    let move_up = |at: &Char| Char {
        ch: at.ch,
        start_ms: at.start_ms + again,
        end_ms: at.end_ms + again,
    };
    let mut chars: Vec<Char> = transcript.chars[..end].to_vec();
    chars.extend(transcript.chars[start..end].iter().map(move_up));
    chars.extend(transcript.chars[end..].iter().map(move_up));
    Transcript::from_chars(chars).expect("the times are still in order")
}

/// The reading with `spoken` left out: the characters are gone, and the silence
/// where they were is what a skipped clause leaves behind.
fn skipped(transcript: &Transcript, spoken: &str) -> Transcript {
    let (start, end) = block(transcript, spoken);
    let mut chars = transcript.chars.clone();
    chars.drain(start..end);
    Transcript::from_chars(chars).expect("the times are still in order")
}

/// What the report says, item by item, for `--nocapture` to show.
fn show(title: &str, script: &str, transcript: &Transcript, report: &Report) {
    println!(
        "\n== {title} ==\n   script {} characters · heard {} characters · {} items · {} findings",
        chars_of(script).len(),
        transcript.chars.len(),
        report.items.len(),
        report.findings().count()
    );
    for item in &report.items {
        println!(
            "   {:<9} script {:?} «{}» · heard {:?} «{}» · time {:?}",
            item.kind.word(),
            item.script,
            item.script_text(script).unwrap_or_default(),
            item.heard,
            item.heard_text(transcript).unwrap_or_default(),
            item.time
        );
    }
    for line in &report.summary.lines {
        println!("   summary: {line}");
    }
}

fn read(script: &str, transcript: &Transcript) -> Report {
    compare(script, transcript, Limits::default()).expect("small enough to align")
}

#[test]
fn the_sample_was_read_as_written() {
    let script = script();
    let transcript = sample();
    let report = read(&script, &transcript);
    show("the sample, read as written", &script, &transcript, &report);
    // Every said character of the script was heard, in order, and the only
    // difference between the two is the transcriber's punctuation: no finding at
    // all on a take that followed the script.
    assert!(report.findings().next().is_none(), "{:?}", report.items);
    assert_eq!(report.items.len(), 1);
    assert_eq!(report.summary.matched_chars, 54);
}

#[test]
fn a_clause_left_out_of_the_reading_is_missing() {
    // The sample with 最后呢 never said: the voice goes from the question
    // straight to 呃. The reviewer is told where it is in the script and the two
    // stretches either side of it - and no time, because nothing was said there.
    let script = script();
    let transcript = skipped(&sample(), "最后呢");
    let report = read(&script, &transcript);
    show("a clause left out", &script, &transcript, &report);
    let findings: Vec<_> = report.findings().collect();
    assert_eq!(findings.len(), 1, "{:?}", report.items);
    let missing = findings[0];
    assert_eq!(missing.kind, Kind::Missing);
    assert_eq!(missing.script_text(&script).as_deref(), Some("最后呢"));
    assert_eq!(missing.time, None, "nothing was said there");
    assert_eq!(missing.heard, None);
    let before = missing.near_before.expect("the question before it");
    let after = missing.near_after.expect("and 呃 after it");
    assert!(before.time.0 < after.time.0, "in time order");
    assert!(before.time.1 <= after.time.0);
}

#[test]
fn a_clause_the_script_does_not_have_is_extra() {
    // The other way round: the script goes without 最后呢, the reading says it.
    let script = script().replace("最后呢，", "");
    let transcript = sample();
    let report = read(&script, &transcript);
    show(
        "a clause the script does not have",
        &script,
        &transcript,
        &report,
    );
    let findings: Vec<_> = report.findings().collect();
    assert_eq!(findings.len(), 1, "{:?}", report.items);
    let extra = findings[0];
    assert_eq!(extra.kind, Kind::Extra);
    assert_eq!(extra.heard_text(&transcript).as_deref(), Some("最后呢"));
    let time = extra.time.expect("it was heard");
    assert!(time.0 < time.1);
}

#[test]
fn a_clause_said_twice_is_restarted() {
    // 最后呢呃再处理画面 read, thrown away, and read again from its beginning.
    let script = script();
    let transcript = said_twice(&sample(), "最后呢呃再处理画面");
    let report = read(&script, &transcript);
    show("a clause said twice", &script, &transcript, &report);
    let findings: Vec<_> = report.findings().collect();
    assert_eq!(findings.len(), 1, "{:?}", report.items);
    let restarted = findings[0];
    assert_eq!(restarted.kind, Kind::Restarted);
    assert_eq!(restarted.again.len(), 2, "every attempt is kept");
    let words: Vec<char> = transcript.chars.iter().map(|at| at.ch).collect();
    let quoted: Vec<String> = restarted
        .again
        .iter()
        .map(|span| words[span.0..span.1].iter().collect())
        .collect();
    assert_eq!(quoted, ["最后呢呃再处理画面", "最后呢呃再处理画面"]);
    assert!(restarted.again[0].1 <= restarted.again[1].0, "in order");
}

#[test]
fn a_repetition_the_script_makes_on_purpose_is_repeated_and_never_extra() {
    // The spec's scenario: a parallel clause in the script, read twice, is a
    // repetition and not a stutter - and so nothing beside it is reported either.
    let closing = "别着急，慢慢来，效果反而更好。";
    let script = format!("{}{closing}", script().trim_end());
    let transcript = said_twice(&sample(), "别着急慢慢来效果反而更好");
    let report = read(&script, &transcript);
    show(
        "a repetition made on purpose",
        &script,
        &transcript,
        &report,
    );
    assert!(
        report.of_kind(Kind::Extra).next().is_none(),
        "a deliberate repetition is never a slip: {:?}",
        report.items
    );
    let findings: Vec<_> = report.findings().collect();
    assert_eq!(findings.len(), 1, "{:?}", report.items);
    let repeated = findings[0];
    assert_eq!(repeated.kind, Kind::RepeatedInScript);
    assert_eq!(
        repeated.script_text(&script).as_deref(),
        Some("别着急，慢慢来，效果反而更好。别着急，慢慢来，效果反而更好")
    );
    assert_eq!(repeated.again.len(), 2, "both copies are in the report");
    let time = repeated.time.expect("both copies were heard");
    assert!(time.1 > time.0);
}

#[test]
fn the_fixtures_are_read_and_never_written() {
    let path = fixture_path("fixtures/reference.txt");
    let before = std::fs::read(&path).expect("the script");
    let script = script();
    let transcript = sample();
    let _ = read(&script, &transcript);
    let _ = read(&script, &said_twice(&transcript, "最后呢呃再处理画面"));
    let _ = read(&script, &skipped(&transcript, "最后呢"));
    let after = std::fs::read(&path).expect("still the script");
    assert_eq!(before, after, "the sample was not touched");
    // And the transcript itself, hashed before and after: the same bytes.
    let digest = |transcript: &Transcript| {
        sha256::hex(
            serde_json::to_string(transcript)
                .expect("a transcript serialises")
                .as_bytes(),
        )
    };
    let before = digest(&transcript);
    let _ = read(&script, &transcript);
    assert_eq!(
        before,
        digest(&transcript),
        "the transcript was not touched"
    );
}

#[test]
fn a_script_of_two_thousand_characters_is_compared_in_milliseconds() {
    // The brief's performance case: two thousand characters a side, a finding
    // every hundred or so. The time is printed for the report; the assertion is
    // only that it is a telephone call and not a coffee break.
    let sentence = "今天我们先把停顿找出来，再看语气，对吧？最后呢，再处理画面，别着急，慢慢来。";
    let script: String = sentence.repeat(72);
    let mut read_out = String::with_capacity(script.len() + 64);
    for (index, ch) in script.chars().enumerate() {
        // Every seventh sentence is read with a word missing, so the comparison
        // has real work to do rather than one long match.
        if index % 7 == 3 && ch == '语' {
            continue;
        }
        read_out.push(ch);
    }
    let mut at = 0.0;
    let chars: Vec<Char> = read_out
        .chars()
        .map(|ch| {
            let start = at;
            if is_spoken(ch) {
                at += 150.0;
            }
            Char {
                ch,
                start_ms: start,
                end_ms: at,
            }
        })
        .collect();
    let transcript = Transcript::from_chars(chars).expect("times in order");
    let started = Instant::now();
    let report = read(&script, &transcript);
    let took = started.elapsed();
    println!(
        "\n== {sentence_count} characters of script against {} of transcript: {took:?} ({} findings)",
        chars_of(&read_out).len(),
        report.findings().count(),
        sentence_count = chars_of(&script).len()
    );
    assert!(report.findings().count() > 5, "the mismatches are found");
    assert!(
        took.as_secs() < 5,
        "two thousand characters took {took:?}, which is not milliseconds"
    );
}
