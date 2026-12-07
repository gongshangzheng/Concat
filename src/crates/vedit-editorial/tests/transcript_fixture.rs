// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The take 4.1 produced, read and used.
//!
//! `tests/fixtures/planner-4.1-transcript.json` is the `zh-transcribe` run
//! recorded as Planner's `transcript.json`: 63 characters with `timing=fuse`,
//! two sentences and nine marks, the take the editorial tools were argued for
//! on. It is carried in the repository - it *is* the file, not a summary of it -
//! so that a machine with no Planner directory still runs the review tools on
//! real material instead of on something a test typed.
//!
//! 4.3 uses it once, to check that the carried copy and the Planner's own file
//! are the same bytes (that check is repeated here, at the bottom, and skipped
//! where the Planner's directory is not there). Nothing else read it: a
//! fixture with a provenance note and no reader is a fixture nobody would
//! notice going stale. These tests are the readers.
//!
//! # The script, which is not a second fixture
//!
//! A take alone says nothing to [`compare`]: it needs the copy a person read
//! from. That copy is **derived here, at run time, from the take's own words**
//! by [`script_of`]: the take's text with the parallel clause `慢慢来` written
//! twice, which is what a read-through copy with a deliberate repetition looks
//! like, and what the voice then says once. Nothing is typed in, no second file
//! is carried, and [`the_take_read_against_itself_finds_nothing`] shows that
//! the take compared with its own text has nothing to report - so the one
//! finding the derived script produces is the derivation and nothing else.
//! The reader who wants to know what the words are can print the take's text:
//! it is in the failure messages below.
//!
//! # What these tests are, and are not
//!
//! They read a file, which the crate itself never does; that is why they are
//! here and not in `src`. They do not cut, place captions or open a document:
//! the take is enough for the read-through, the word list and the counts, and a
//! take that goes through a timeline is [`vocab`](../vocab.rs)'s business.

use std::path::PathBuf;

use vedit_editorial::script::{Anchor, Kind, Limits, compare};
use vedit_editorial::vocab::{MIN_CONFIDENCE, Vocabulary, preselected, suggest};
use vedit_speech::sensevoice::is_spoken;
use vedit_speech::{Char, Transcript};

/// The take's name under `tests/fixtures/`, in one place.
const TAKE: &str = "planner-4.1-transcript.json";

/// The take's text: 63 characters in two sentences, nine of them marks.
const TEXT: &str = "大家好，呃，今天想跟大家聊聊口播剪辑那个我们先把停顿找出来，再看语气，对吧？最后呢呃在处理画面，别着急，慢慢来，效果反而更好。";

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// The take as the file has it, byte for byte.
fn carried() -> String {
    let path = fixture(TAKE);
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}", path.display()))
}

/// The take as a transcript: the `chars` array the run wrote, in the shape
/// [`Transcript::from_chars`] makes of any character-timed transcript.
///
/// Only the fields the file has are read; the sentences and the text are the
/// ones the crate derives from them, which is the point of asserting on them.
fn take_of(text: &str) -> Transcript {
    let json: serde_json::Value = serde_json::from_str(text).expect("the take is JSON");
    let chars: Vec<Char> = json["chars"]
        .as_array()
        .expect("the take's characters")
        .iter()
        .map(|at| Char {
            ch: at["ch"]
                .as_str()
                .expect("a character")
                .chars()
                .next()
                .expect("one character"),
            start_ms: at["startMs"].as_f64().expect("a start"),
            end_ms: at["endMs"].as_f64().expect("an end"),
        })
        .collect();
    Transcript::from_chars(chars).expect("the aligner's times are in order")
}

/// The read-through copy `compare` is handed, derived from the take's own text:
/// its deliberate repetition `慢慢来` written twice, where the voice said it
/// once.
///
/// This is the whole of the second text. It is made here, on every run, so that
/// there is no second fixture in the repository and no chance of one drifting
/// from the take it was copied out of.
fn script_of(take: &Transcript) -> String {
    take.text.replacen("慢慢来", "慢慢来慢慢来", 1)
}

/// One character of the take, and when it was said, held against the values
/// this file was written from.
///
/// The failure message names the character and how far out its end is: a take
/// that moved should read as "`在` ends 200 ms later than it did", not as an
/// index that dislikes the file.
fn char_at(take: &Transcript, at: usize, ch: char, start_ms: f64, end_ms: f64) {
    let found = take
        .chars
        .get(at)
        .unwrap_or_else(|| panic!("the take has no character {at}"));
    assert_eq!(
        (found.ch, found.start_ms, found.end_ms),
        (ch, start_ms, end_ms),
        "character {at} of the take is `{}` at {}-{} ms, and this test was written against \
         `{ch}` at {start_ms}-{end_ms} ms: its end is {:.0} ms out, its start {:.0} ms",
        found.ch,
        found.start_ms,
        found.end_ms,
        found.end_ms - end_ms,
        found.start_ms - start_ms,
    );
}

/// One sentence of the take, and when it was said.
fn sentence_said(take: &Transcript, index: usize, start_ms: f64, end_ms: f64) {
    let sentence = take
        .sentences
        .get(index)
        .unwrap_or_else(|| panic!("the take has no sentence {}", index + 1));
    assert_eq!(
        (sentence.start_ms, sentence.end_ms),
        (start_ms, end_ms),
        "sentence {} of the take runs {}-{} ms, and this test was written against {start_ms}-\
         {end_ms} ms: its end is {:.0} ms out",
        index + 1,
        sentence.start_ms,
        sentence.end_ms,
        sentence.end_ms - end_ms,
    );
}

// ----- what the take is --------------------------------------------------

#[test]
fn the_take_is_63_characters_in_two_sentences_with_nine_marks() {
    let text = carried();
    // The file's own numbers, before anything is made of them: the `chars`
    // array is 63 long and the take is the fused reading, where the aligner's
    // times are the transcript's.
    let json: serde_json::Value = serde_json::from_str(&text).expect("the take is JSON");
    assert_eq!(
        json["chars"]
            .as_array()
            .expect("the take's characters")
            .len(),
        63,
        "the file's own `chars` array"
    );
    assert_eq!(json["timing"], "fuse", "the take's timing");

    let take = take_of(&text);
    assert_eq!(take.chars.len(), 63, "63 characters");
    assert_eq!(take.text, TEXT, "the take's text");

    // Nine marks - four commas and a question mark in the first sentence, four
    // commas and a full stop in the second - at their own places.
    let marks: Vec<(usize, char)> = take
        .chars
        .iter()
        .enumerate()
        .filter(|(_, at)| !is_spoken(at.ch))
        .map(|(index, at)| (index, at.ch))
        .collect();
    assert_eq!(
        marks,
        [
            (3, '，'),
            (5, '，'),
            (29, '，'),
            (34, '，'),
            (37, '？'),
            (47, '，'),
            (51, '，'),
            (55, '，'),
            (62, '。'),
        ],
        "nine marks, in the take's own places"
    );

    // Two sentences, split at the question mark and the full stop, and each one
    // covering exactly the characters it says.
    assert_eq!(take.sentences.len(), 2, "the punctuation divides it twice");
    let mut at = 0;
    for (index, (said, count)) in [
        (
            "大家好，呃，今天想跟大家聊聊口播剪辑那个我们先把停顿找出来，再看语气，对吧？",
            38,
        ),
        ("最后呢呃在处理画面，别着急，慢慢来，效果反而更好。", 25),
    ]
    .into_iter()
    .enumerate()
    {
        let sentence = &take.sentences[index];
        assert_eq!(sentence.text, said, "sentence {}", index + 1);
        let range = at..at + count;
        assert_eq!(
            take.chars[range.clone()]
                .iter()
                .map(|at| at.ch)
                .collect::<String>(),
            said,
            "sentence {} is characters {range:?} of the take",
            index + 1
        );
        at += count;
    }
    assert_eq!(at, 63, "the two sentences are the whole take");
    sentence_said(&take, 0, 50.0, 9650.0);
    sentence_said(&take, 1, 9830.0, 18065.0);

    // The take begins on its first character's start and ends on its last
    // one's end, and the silence between the sentences is the take's own.
    char_at(&take, 0, '大', 50.0, 270.0);
    // The one character the word list is read against below: 在 in 在处理画面,
    // which is the 在 of `再=在`.
    char_at(&take, 42, '在', 11330.0, 11570.0);
    char_at(&take, 37, '？', 9650.0, 9650.0);
    char_at(&take, 38, '最', 9830.0, 10070.0);
    char_at(&take, 62, '。', 18065.0, 18065.0);
}

#[test]
fn the_take_read_against_itself_finds_nothing() {
    // The control for the derived script below: against its own text the take
    // has one matched stretch, the whole of it, and no finding at all. So the
    // repetition the derived script writes is the only thing in it that is not
    // the take.
    let take = take_of(&carried());
    let report = compare(TEXT, &take, Limits::default()).expect("small enough to align");
    assert_eq!(report.items.len(), 1, "{:?}", report.items);
    let whole = &report.items[0];
    assert_eq!(whole.kind, Kind::Matched);
    assert_eq!(
        whole.script,
        Some((0, 62)),
        "the whole text, the marks aside"
    );
    assert_eq!(whole.heard, Some((0, 62)));
    assert_eq!(whole.time, Some((50.0, 18065.0)), "from the first start");
    assert_eq!(report.findings().count(), 0, "{:?}", report.items);
    assert_eq!(report.summary.matched_chars, 54, "54 characters were said");
}

// ----- the take held against a script drawn from it ----------------------

#[test]
fn the_take_is_read_against_a_script_drawn_from_its_own_words() {
    let take = take_of(&carried());
    let script = script_of(&take);
    assert_eq!(
        script,
        "大家好，呃，今天想跟大家聊聊口播剪辑那个我们先把停顿找出来，再看语气，对吧？最后呢呃在处理画面，别着急，慢慢来慢慢来，效果反而更好。",
        "the derived script is the take's text with 慢慢来 written twice"
    );
    let report = compare(&script, &take, Limits::default()).expect("small enough to align");
    println!("[take] derived script: {script}");
    for line in &report.summary.lines {
        println!("[take] {line}");
    }

    // Three stretches: the take up to the first 慢慢来, the copy of it nobody
    // said, and the words after.
    assert_eq!(report.items.len(), 3, "{:?}", report.items);
    assert_eq!(report.items[0].kind, Kind::Matched);
    assert_eq!(report.items[1].kind, Kind::Missing);
    assert_eq!(report.items[2].kind, Kind::Matched);

    // The finding, to the character: a copy of the parallel clause the script
    // writes a second time and the voice read once.
    let missing = &report.items[1];
    assert_eq!(
        missing.script,
        Some((55, 58)),
        "characters 55 to 57 of the script"
    );
    assert_eq!(missing.script_text(&script).as_deref(), Some("慢慢来"));
    assert_eq!(
        missing.heard, None,
        "the voice does not have the words at all"
    );
    // Nobody said it, so it has no time of its own - and nothing invents one.
    assert_eq!(missing.time, None, "a 漏说 has no time of its own");
    assert_eq!(missing.again, Vec::new());

    // What it has instead: the stretch before it and the one after, both heard,
    // both timed. These two pairs of milliseconds are the assertion that the
    // take is what the file says it is.
    let before: Anchor = missing.near_before.expect("the take says all of it before");
    let after: Anchor = missing.near_after.expect("and all of it after");
    assert_eq!(
        (before.script, before.heard, before.time),
        ((0, 55), (0, 55), (50.0, 14450.0)),
        "the take up to the first copy, from its first start to its last end"
    );
    assert_eq!(
        (after.script, after.heard, after.time),
        ((59, 65), (56, 62), (14850.0, 18065.0)),
        "and the words after it, timed off the take's own characters"
    );

    // The two matched stretches carry the same times, and the words they say.
    assert_eq!(report.items[0].time, Some((50.0, 14450.0)));
    assert_eq!(
        report.items[0].heard_text(&take).as_deref(),
        Some(
            "大家好，呃，今天想跟大家聊聊口播剪辑那个我们先把停顿找出来，再看语气，对吧？最后呢呃在处理画面，别着急，慢慢来"
        )
    );
    assert_eq!(report.items[2].time, Some((14850.0, 18065.0)));
    assert_eq!(
        report.items[2].heard_text(&take).as_deref(),
        Some("效果反而更好")
    );

    // And the counts the panel shows: one finding, in one line.
    assert_eq!(report.findings().count(), 1, "{:?}", report.items);
    assert_eq!(report.summary.matched, 2);
    assert_eq!(report.summary.missing, 1);
    assert_eq!(report.summary.matched_chars, 54);
    assert_eq!(report.summary.extra, 0);
    assert_eq!(report.summary.restarted, 0);
    assert_eq!(report.summary.repeated, 0);
    assert_eq!(report.summary.lines.len(), 1, "{:?}", report.summary.lines);
    assert!(
        report.summary.lines[0].starts_with("missing"),
        "{:?}",
        report.summary.lines[0]
    );
    assert!(
        report.summary.lines[0].contains("慢慢来"),
        "{:?}",
        report.summary.lines[0]
    );
}

// ----- the take held against a word list ---------------------------------

#[test]
fn the_take_is_read_against_a_word_list_and_the_one_hit_is_left_to_a_person() {
    // 4.3's list for this take, and its honest failure: `在` in `在处理画面` is
    // a preposition, and the list - with `再=在` in it - offers to turn it into
    // `再`. One hit, at 0.35, unticked.
    let take = take_of(&carried());
    let vocabulary = Vocabulary::parse("再=在").expect("one term");
    let found = suggest(&vocabulary, &take, None).expect("nothing to refuse");
    println!("[take] {} suggestion(s): {found:?}", found.len());
    assert_eq!(found.len(), 1, "{found:?}");

    let hit = &found[0];
    assert_eq!(hit.term, 0, "the list's one term");
    assert_eq!(
        (hit.was.as_str(), hit.now.as_str()),
        ("在", "再"),
        "what is written and what the list would write"
    );
    assert_eq!(hit.heard, (42, 43), "the 在 of 在处理画面");
    assert_eq!(
        hit.time,
        (11330.0, 11570.0),
        "when it was said, off the take's own characters"
    );
    assert_eq!(
        hit.confidence, 0.35,
        "one syllable, so the list decides nothing"
    );
    assert!(
        hit.confidence < MIN_CONFIDENCE,
        "below the line this crate ticks at"
    );
    assert!(
        preselected(&found).is_empty(),
        "the list does not tick a one-character hit: {found:?}"
    );
    // A preview with no document names no cue and marks nothing: the only reason
    // this one is not applied by machine is the confidence.
    assert_eq!(hit.cue, None, "no snapshot, so no cue to name");
    assert_eq!(hit.conflict, None);
}

// ----- the carried copy, and the file it came from ------------------------

#[test]
fn the_carried_take_is_the_planners_copy_byte_for_byte() {
    let carried = std::fs::read(fixture(TAKE)).expect("the carried take");
    let planner = std::env::var("CONCAT_PLANNER_TRANSCRIPT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("D:/concat-deps/planner-4.1/transcript.json"));
    let theirs = match std::fs::read(&planner) {
        Ok(bytes) => bytes,
        Err(_) => {
            println!(
                "[take] {} is not here; the carried copy is all there is",
                planner.display()
            );
            return;
        }
    };
    // Compared across line endings, and still compared as bytes. The
    // repository's `.gitattributes` sends this folder through `-text`, so a
    // checkout of it has the run's own line ending here; a copy of the take
    // that reached some other machine as a text file would have that machine's.
    // Normalising both sides first keeps this a byte-for-byte comparison of what
    // the run said - comparing the parsed JSON instead would let a key order or
    // a number's spelling drift past, which is the very thing this check exists
    // to catch.
    let wanted = without_line_endings(&theirs);
    let have = without_line_endings(&carried);
    assert!(
        wanted == have,
        "{} is not the take this crate carries{}",
        planner.display(),
        difference(&wanted, &have, &theirs, &carried)
    );
    println!(
        "[take] read {}: {} bytes, the carried copy {}",
        planner.display(),
        theirs.len(),
        carried.len()
    );
}

/// The same bytes with every line ended the one way, so two copies of a file can
/// be compared for what they say rather than for how the machine that wrote them
/// ends a line.
fn without_line_endings(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut previous = None;
    for byte in bytes {
        if *byte == b'\n' && previous == Some(b'\r') {
            out.pop();
        }
        out.push(*byte);
        previous = Some(*byte);
    }
    out
}

/// Where two files first differ and how long each is, as the tail of a failure
/// message: a real drift should read as "at 1234" rather than as two walls of
/// JSON.
fn difference(wanted: &[u8], have: &[u8], theirs: &[u8], carried: &[u8]) -> String {
    let at = wanted
        .iter()
        .zip(have)
        .position(|(one, other)| one != other)
        .unwrap_or_else(|| wanted.len().min(have.len()));
    format!(
        " (planner {} bytes, carried {} bytes, first difference at {at})",
        theirs.len(),
        carried.len()
    )
}
