// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The word list, end to end inside the document: what it finds in a
//! transcript, what a person selects, and what one undo gives back.
//!
//! Every test builds a real project through the command layer - a clip on the
//! timeline, the transcript's sentences placed on it as caption cues with
//! `placeCaptions` - makes the suggestions against a snapshot of it, and
//! applies the batch through `commands::run`, which is how the window and the
//! API apply it. A test that wants a cue the list cannot trust gives it cues
//! with timed words; one that wants the plain case gives it cues whose words
//! were never timed.
//!
//! # The real take
//!
//! The last test runs on the material 4.1 produced rather than on anything
//! written here: 63 characters with `timing=fuse`, the output of the
//! `zh-transcribe` run recorded in Planner's `transcript.json`. The copy under
//! `tests/fixtures/` is that file, so the test runs on any machine; where the
//! Planner's own directory is there, the test reads it and checks the two say
//! the same thing - line endings aside, which are the checkout's and not the
//! take's - so the copy cannot quietly drift. That
//! take is where the list's honest failure is visible: `在` in `在处理画面` is a
//! preposition, and the list - with `再=在` in it - offers to turn it into `再`,
//! at 0.35, for a person to refuse.
//!
//! These tests read a file, which the crate itself never does; that is why they
//! are here and not in `src`.

use std::path::PathBuf;
use std::time::Instant;

use concat_doc::commands::{Applied, Command, Cue, ItemPatch, run};
use concat_doc::model::{
    CaptionLook, Content, Item, ItemId, LaneId, Media, MediaId, MediaKind, Model, SequenceId, Size,
    TimedWord, Title,
};
use concat_doc::{
    Budget, Document, Entry as Step, History, Origin, TICKS_PER_SECOND, Tick, TickLen, TypedId,
};
use vedit_editorial::Snapshot;
use vedit_editorial::vocab::{
    Fail, MIN_CONFIDENCE, Suggestion, Vocabulary, apply, preselected, suggest,
};
use vedit_speech::sensevoice::is_spoken;
use vedit_speech::{Char, Transcript, sha256};

type Hist = History<Model, Command, ()>;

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

/// A transcript of `text` at 200 ms a character, punctuation taking none.
fn transcript(text: &str) -> Transcript {
    let mut at = 0.0;
    let chars = text
        .chars()
        .map(|ch| {
            let start = at;
            if is_spoken(ch) {
                at += 200.0;
            }
            Char {
                ch,
                start_ms: start,
                end_ms: at,
            }
        })
        .collect();
    Transcript::from_chars(chars).expect("times in order")
}

/// A project with a clip on its main lane and the linkage off.
struct Project {
    h: Hist,
    clip: ItemId,
    sequence: SequenceId,
}

fn project() -> Project {
    project_of(20.0)
}

fn project_of(seconds_long: f64) -> Project {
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
                has_sound: false,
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
    exec(
        &mut h,
        Command::SetTimelineLinkage {
            sequence,
            on: false,
        },
    );
    Project { h, clip, sequence }
}

impl Project {
    fn snapshot(&self) -> Snapshot {
        Snapshot::of(m(&self.h), self.sequence, self.clip, &[]).expect("a snapshot")
    }

    /// A caption lane with the cues given, and its id.
    fn captions(&mut self, cues: Vec<Cue>) -> LaneId {
        created(&exec(
            &mut self.h,
            Command::PlaceCaptions {
                cues,
                look: CaptionLook::default(),
                lane: None,
            },
        ))
    }
}

/// The transcript's sentences as cues, each timed over its own words.
fn cues_of(transcript: &Transcript) -> Vec<Cue> {
    transcript
        .sentences
        .iter()
        .map(|sentence| Cue {
            start: secs(sentence.start_ms / 1000.0),
            len: len((sentence.end_ms - sentence.start_ms) / 1000.0),
            words: sentence.text.clone(),
            times: vec![TimedWord {
                start: 0.0,
                end: (sentence.end_ms - sentence.start_ms) / 1000.0,
                from: 0,
                to: sentence.text.chars().count() as u32,
                keyword: false,
            }],
            heard: None,
        })
        .collect()
}

/// The same, with none of its words timed: a cue from a script, not from a take.
fn untimed_cues_of(transcript: &Transcript) -> Vec<Cue> {
    cues_of(transcript)
        .into_iter()
        .map(|cue| Cue {
            times: Vec::new(),
            ..cue
        })
        .collect()
}

/// A project, its transcript, its word list and what the list found in it.
struct Case {
    project: Project,
    lane: LaneId,
    transcript: Transcript,
    vocabulary: Vocabulary,
    found: Vec<Suggestion>,
}

fn case(text: &str, words: &str) -> Case {
    case_with(text, words, true)
}

fn case_with(text: &str, words: &str, timed: bool) -> Case {
    let transcript = transcript(text);
    let mut project = project();
    let cues = if timed {
        cues_of(&transcript)
    } else {
        untimed_cues_of(&transcript)
    };
    let lane = project.captions(cues);
    let vocabulary = Vocabulary::parse(words).expect("the list is a list");
    let found = preview(&project, &transcript, &vocabulary);
    Case {
        project,
        lane,
        transcript,
        vocabulary,
        found,
    }
}

fn preview(project: &Project, transcript: &Transcript, vocabulary: &Vocabulary) -> Vec<Suggestion> {
    let snapshot = project.snapshot();
    suggest(vocabulary, transcript, Some(&snapshot)).expect("nothing to refuse")
}

impl Case {
    /// Applies `selected` as one step of history, giving back the tables before
    /// it and the ones after.
    fn applied(&mut self, selected: &[usize]) -> (Model, Model, vedit_editorial::Plan) {
        let snapshot = self.project.snapshot();
        let plan = apply(
            &snapshot,
            &self.transcript,
            &self.vocabulary,
            &self.found,
            selected,
        )
        .unwrap_or_else(|fail| panic!("applied: {fail}"));
        let before = m(&self.project.h).clone();
        let outcome =
            run(self.project.h.current(), &plan.batch(), Origin(0)).expect("the batch lands");
        let commit = outcome.commit.expect("the words changed");
        let after = commit.document().tables().clone();
        self.project
            .h
            .record(commit, Step::new(vec![plan.batch()], (), ()))
            .unwrap();
        (before, after, plan)
    }

    /// What `apply` says when it refuses `selected`.
    fn refused(&self, selected: &[usize]) -> String {
        let snapshot = self.project.snapshot();
        apply(
            &snapshot,
            &self.transcript,
            &self.vocabulary,
            &self.found,
            selected,
        )
        .expect_err("applied anyway")
        .to_string()
    }

    fn cues(&self) -> Vec<(f64, f64, String, ItemId)> {
        captions_at(m(&self.project.h), self.lane)
    }
}

// ----- what the list finds ------------------------------------------------

#[test]
fn a_hit_is_previewed_with_its_place_its_words_its_confidence_and_its_cue() {
    // The preview a person looks at: where the words are in the transcript,
    // when they were said, what is written and what the list would write, how
    // sure it is, and which cue says them.
    let transcript = transcript("现在处理画面。");
    let mut project = project();
    let _lane = project.captions(cues_of(&transcript));
    let vocabulary = Vocabulary::parse("再=在").expect("one term");
    let before = digest(project.h.current()).0;
    let found = preview(&project, &transcript, &vocabulary);
    let after = digest(project.h.current()).0;

    assert_eq!(found.len(), 1, "{found:?}");
    let suggestion = &found[0];
    assert_eq!(suggestion.term, 0);
    assert_eq!(
        suggestion.heard,
        (1, 2),
        "the second character of the transcript"
    );
    assert_eq!(
        (suggestion.was.as_str(), suggestion.now.as_str()),
        ("在", "再")
    );
    assert_eq!(suggestion.time, (200.0, 400.0), "when it was said");
    assert_eq!(
        suggestion.confidence, 0.35,
        "one character, so the list is sure of nothing"
    );
    assert_eq!(suggestion.conflict, None);
    let cue = suggestion.cue.expect("a cue says it");
    assert_eq!((cue.from, cue.to), (1, 2), "the cue's own characters");
    assert!(suggestion.why.contains('在') && suggestion.why.contains('再'));
    // A preview is a preview: nothing in the document was made.
    assert_eq!(before, after, "suggest made no command");
}

#[test]
fn a_word_list_that_the_transcript_does_not_say_suggests_nothing() {
    let case = case("现在处理画面。", "转场=转厂\n配音=陪音");
    assert!(case.found.is_empty(), "{:?}", case.found);
}

#[test]
fn a_term_hits_only_the_characters_it_lists_and_not_the_ones_around_them() {
    // 剪接 is the term, 剪辑 what was heard: one hit, of the two characters, and
    // the 口 before it and the 那 after it are nobody's business.
    let case = case("口播剪辑那个人", "剪接=剪辑");
    assert_eq!(case.found.len(), 1, "{:?}", case.found);
    assert_eq!(case.found[0].heard, (2, 4));
    assert_eq!(case.found[0].time, (400.0, 800.0));
    assert_eq!(case.found[0].confidence, 0.85);
    assert_eq!(preselected(&case.found), [0], "two characters are enough");
}

#[test]
fn a_full_width_hit_is_the_surest_one_there_is() {
    // The same glyphs written wide and narrow: nothing about the speech is
    // being guessed, so the list is sure.
    let case = case("第１段讲剪辑。", "1=１");
    assert_eq!(case.found.len(), 1, "{:?}", case.found);
    assert_eq!(case.found[0].was, "１");
    assert_eq!(case.found[0].confidence, 0.95);
    assert_eq!(preselected(&case.found), [0]);
}

#[test]
fn a_hit_that_differs_only_in_case_is_sure_of_itself() {
    let case = case("ai剪辑那个", "AI=ai");
    assert_eq!(case.found.len(), 1, "{:?}", case.found);
    assert_eq!(
        (case.found[0].was.as_str(), case.found[0].now.as_str()),
        ("ai", "AI")
    );
    assert_eq!(case.found[0].confidence, 0.90);
}

#[test]
fn a_variant_that_folds_to_the_terms_own_spelling_suggests_nothing() {
    // `AI=ai` without `| case` also reads the acronym itself as the variant, so
    // the list used to offer to write `AI` where the transcript already says
    // `AI`. There is nothing to rewrite, and a suggestion that says so is noise
    // a person has to refuse.
    let itself = case("AI剪辑那个", "AI=ai");
    assert!(itself.found.is_empty(), "{:?}", itself.found);
    // The other case of the same letters is a suggestion, though: that one
    // writes something the cue does not say yet.
    let other = case("ai剪辑那个", "AI=ai");
    assert_eq!(other.found.len(), 1, "{:?}", other.found);
}

#[test]
fn a_case_only_difference_is_judged_the_same_with_or_without_the_flag() {
    // `| case` says what counts as the same word when the transcript is
    // searched. It says nothing about how sure the list is once it has found
    // one, and judging by the flag made the 0.90 "other case" answer
    // unreachable for a term that asked for its case.
    for words in ["AI=ai | case", "AI=ai"] {
        let hit = case("ai剪辑那个", words);
        assert_eq!(hit.found.len(), 1, "{words}: {:?}", hit.found);
        assert_eq!(
            hit.found[0].confidence, 0.90,
            "{words}: `ai` for `AI` is a keyboard, not a different word: {:?}",
            hit.found[0]
        );
    }
}

#[test]
fn a_one_character_hit_is_the_least_sure_and_is_left_to_a_person() {
    // 在 is a perfectly good preposition: the list offers, and does not tick.
    let case = case("在处理画面。", "再=在");
    assert_eq!(case.found.len(), 1, "{:?}", case.found);
    assert_eq!(case.found[0].confidence, 0.35);
    assert!(case.found[0].confidence < MIN_CONFIDENCE);
    assert!(
        preselected(&case.found).is_empty(),
        "the confidence is what keeps this out of the batch"
    );
}

#[test]
fn a_hit_that_changes_the_number_of_characters_says_so_in_its_confidence() {
    // 慢 for 慢慢: a replacement that adds a character moves the cue's own
    // timings, and the list says so before anything is selected.
    let case = case("慢下来。", "慢慢=慢");
    assert_eq!(case.found.len(), 1, "{:?}", case.found);
    assert_eq!(
        (case.found[0].was.as_str(), case.found[0].now.as_str()),
        ("慢", "慢慢")
    );
    assert_eq!(case.found[0].confidence, 0.60);
}

#[test]
fn an_empty_word_list_suggests_nothing() {
    let case = case("现在处理画面。", "");
    assert!(case.vocabulary.is_empty());
    assert!(case.found.is_empty());
}

#[test]
fn an_empty_transcript_suggests_nothing() {
    let transcript = transcript("");
    let project = project();
    let vocabulary = Vocabulary::parse("再=在").expect("one term");
    let found = suggest(&vocabulary, &transcript, Some(&project.snapshot())).expect("previewed");
    assert!(transcript.chars.is_empty());
    assert!(found.is_empty());
}

#[test]
fn a_long_transcript_is_suggested_and_the_time_it_took_is_printed() {
    // The boundary the brief asks about: a transcript far longer than a take,
    // with a list that hits it again and again.
    let text = "口播剪辑那个人我们把停顿找出来".repeat(150);
    let transcript = transcript(&text);
    let vocabulary = Vocabulary::parse("剪接=剪辑").expect("one term");
    let started = Instant::now();
    let found = suggest(&vocabulary, &transcript, None).expect("nothing to refuse");
    let took = started.elapsed();
    assert_eq!(transcript.chars.len(), 2250);
    assert_eq!(found.len(), 150, "once per repetition");
    assert_eq!(found[0].heard, (2, 4));
    println!(
        "[long transcript] {} suggestions over {} characters in {took:?}",
        found.len(),
        transcript.chars.len()
    );
}

// ----- the list itself ----------------------------------------------------

#[test]
fn a_word_list_is_read_from_lines_with_comments_blank_lines_and_flags() {
    let text = "# the project's own spellings\n\n再=在\n\n剪接=剪辑,剪片\nAI=ai , Ai | case\n";
    let vocabulary = Vocabulary::parse(text).expect("three terms");
    assert_eq!(vocabulary.len(), 3);
    assert_eq!(vocabulary.terms[0].correct, "再");
    assert_eq!(vocabulary.terms[0].variants, ["在"]);
    assert!(!vocabulary.terms[0].case_sensitive);
    assert_eq!(vocabulary.terms[1].variants, ["剪辑", "剪片"]);
    assert_eq!(vocabulary.terms[2].correct, "AI");
    assert_eq!(vocabulary.terms[2].variants, ["ai", "Ai"]);
    assert!(vocabulary.terms[2].case_sensitive);
}

#[test]
fn a_case_sensitive_term_matches_only_its_own_case() {
    // `AI` is the acronym; `ai` and `Ai` are heard as it, and nothing else. The
    // case is part of the word here, so `AI` itself is not a hit: that is what
    // the flag is for. How sure the list is of a hit it did make does not ask
    // the flag - `ai` for `AI` is the same letters in another case, 0.90.
    let asked = case("ai剪辑，Ai剪辑", "AI=ai,Ai | case");
    assert_eq!(asked.found.len(), 2, "{:?}", asked.found);
    assert_eq!(asked.found[0].confidence, 0.90);
    let acronym = case("AI剪辑", "AI=ai | case");
    assert!(
        acronym.found.is_empty(),
        "the acronym is not its own variant under the flag: {:?}",
        acronym.found
    );
    // The same term without the flag reads `AI` as `ai` too - and the one the
    // transcript already spells right is no suggestion at all.
    let loose = case_with("ai剪辑，AI剪辑", "AI=ai", true);
    assert_eq!(
        loose.found.len(),
        1,
        "without the flag the acronym is a variant as well, and the one the \
         transcript already says is nothing to rewrite: {:?}",
        loose.found
    );
}

#[test]
fn a_line_that_is_not_a_term_is_refused_by_its_line_number() {
    for (text, at) in [
        ("再=在\nnot a term\n", 2),
        ("再=在\n转场=\n", 2),
        ("再=在\n转场=转厂,,转场\n", 2),
        ("再=在\n转场=转厂 | strict\n", 2),
    ] {
        let fail = Vocabulary::parse(text).expect_err("refused");
        assert!(
            matches!(&fail, Fail::BadTerm { at: line, .. } if *line == at),
            "{fail:?}"
        );
        assert!(fail.to_string().contains(&at.to_string()), "{fail}");
    }
}

#[test]
fn a_variant_that_is_the_correct_spelling_is_refused() {
    let fail = Vocabulary::parse("再=再").expect_err("a term that rewrites itself");
    assert!(matches!(fail, Fail::BadTerm { at: 1, .. }), "{fail:?}");
    assert!(fail.to_string().contains("itself"), "{fail}");
}

#[test]
fn a_spelling_the_list_already_has_is_refused() {
    let fail = Vocabulary::parse("再=在\n再=载").expect_err("two terms for one word");
    assert!(
        matches!(
            &fail,
            Fail::DuplicateTerm {
                at: 2,
                first: 1,
                ..
            }
        ),
        "{fail:?}"
    );
    assert!(fail.to_string().contains('再'), "{fail}");
}

// ----- what is marked, and never applied ----------------------------------

#[test]
fn two_suggestions_over_the_same_characters_are_both_marked() {
    // 在处 is read as 处理 by one term and 在 as 再 by another, and the two cover
    // the same beginning of the word: nothing here says which is meant.
    let case = case("在处理画面。", "处理=在处\n再=在");
    assert_eq!(case.found.len(), 2, "{:?}", case.found);
    for suggestion in &case.found {
        assert!(
            suggestion.conflict.is_some(),
            "{suggestion:?} covers characters another one does"
        );
    }
    assert!(preselected(&case.found).is_empty());
}

#[test]
fn the_same_characters_matched_by_two_terms_are_both_marked() {
    // 在 is a mis-hearing of 再 and of 载 as far as a list knows.
    let case = case("在画面。", "再=在\n载=在");
    assert_eq!(case.found.len(), 2, "{:?}", case.found);
    for suggestion in &case.found {
        let why = suggestion.conflict.as_deref().expect("marked");
        assert!(why.contains("term"), "{why}");
    }
    assert!(preselected(&case.found).is_empty());
}

#[test]
fn a_replacement_that_changes_the_length_of_a_timed_cue_is_marked() {
    // The cue's words are timed over its characters; 慢 for 慢慢 would move every
    // word after the replacement, so the cue is one to re-time.
    let case = case("慢下来。", "慢慢=慢");
    assert_eq!(case.found.len(), 1, "{:?}", case.found);
    let why = case.found[0].conflict.as_deref().expect("marked");
    assert!(why.contains("timed"), "{why}");
    assert!(preselected(&case.found).is_empty());
    // The same replacement in a cue nobody timed is the ordinary case.
    let loose = case_with("慢下来。", "慢慢=慢", false);
    assert_eq!(loose.found[0].conflict, None, "{:?}", loose.found[0]);
    assert_eq!(preselected(&loose.found), [0]);
}

#[test]
fn words_no_cue_says_are_marked_because_there_is_nothing_to_rewrite() {
    let transcript = transcript("现在处理画面。");
    let project = project();
    let vocabulary = Vocabulary::parse("再=在").expect("one term");
    let found = suggest(&vocabulary, &transcript, Some(&project.snapshot())).expect("previewed");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].cue, None, "no caption lane says it");
    assert!(found[0].conflict.is_some());
}

#[test]
fn a_marked_suggestion_is_refused_by_name_when_it_is_selected() {
    // Marked means marked: a caller that passes the index anyway is told which
    // one and why, and the document is not touched.
    let case = case("在画面。", "再=在\n载=在");
    let fail = case.refused(&[0]);
    assert!(fail.contains("suggestion 0"), "{fail}");
    assert!(fail.contains("marked"), "{fail}");
}

// ----- applying what a person selected ------------------------------------

#[test]
fn three_suggestions_with_two_selected_change_only_their_two_cues() {
    let mut case = case("第一句在。第二句在。第三句在。", "再=在");
    assert_eq!(case.found.len(), 3, "{:?}", case.found);
    assert_eq!(
        preselected(&case.found),
        Vec::<usize>::new(),
        "one character each: a person picks, the crate does not"
    );
    let third = case.found[2].cue.expect("the third cue").item;
    let (_, after, plan) = case.applied(&[0, 1]);

    assert_eq!(plan.commands.len(), 2, "one command per cue that changed");
    assert!(matches!(plan.batch(), Command::Batch { .. }));
    assert_eq!(
        captions_at(&after, case.lane)
            .iter()
            .map(|cue| cue.2.clone())
            .collect::<Vec<_>>(),
        ["第一句再。", "第二句再。", "第三句在。"],
        "the third one is untouched"
    );
    assert_eq!(
        item_of(&after, third),
        item_of(m(&case.project.h), third),
        "and its item was not rewritten at all"
    );
}

#[test]
fn two_suggestions_in_one_cue_are_one_command() {
    // A cue is one object: two lists' worth of words in it are one patch and
    // one undo, not two.
    let mut case = case("看剪辑，在说话。", "剪接=剪辑\n再=在");
    assert_eq!(case.found.len(), 2, "{:?}", case.found);
    let (_, after, plan) = case.applied(&[0, 1]);
    assert_eq!(plan.commands.len(), 1, "{:?}", plan.commands);
    assert_eq!(plan.summary.notes.len(), 1, "one note per command");
    assert_eq!(plan.summary.captions.len(), 1, "one cue changed");
    let cues = captions_at(&after, case.lane);
    assert_eq!(cues.len(), 1, "{cues:?}");
    assert_eq!(cues[0].2, "看剪接，再说话。");
    // Its place and its length are not the command's business.
    assert_eq!((cues[0].0, cues[0].1), (0.0, 1.2), "{cues:?}");
}

#[test]
fn one_undo_gives_the_subtitles_back_byte_for_byte() {
    let mut case = case("现在处理画面。", "再=在");
    let (before_raw, before_bare) = digest(case.project.h.current());
    let (_, after, plan) = case.applied(&[0]);
    assert_eq!(
        captions_at(&after, case.lane)[0].2,
        "现再处理画面。",
        "the subtitle says the term now"
    );
    let (applied_raw, _) = digest(case.project.h.current());
    assert_ne!(applied_raw, before_raw, "the batch changed the subtitle");

    let back = case.project.h.undo().expect("one undo").document;
    let (undone_raw, undone_bare) = digest(&back);
    assert_eq!(
        undone_bare, before_bare,
        "everything but the id count, byte for byte"
    );
    assert_eq!(
        undone_raw, before_raw,
        "and the id count did not move either"
    );
    assert_eq!(case.cues()[0].2, "现在处理画面。");
    println!(
        "[undo] before {before_raw}\n       undone {undone_raw}\n       (id count left out) {before_bare}"
    );
    assert_eq!(plan.commands.len(), 1);
}

#[test]
fn nothing_but_the_words_of_the_cue_changed() {
    let mut case = case("现在处理画面。", "再=在");
    let cue = case.found[0].cue.expect("a cue").item;
    let (before, after, _) = case.applied(&[0]);
    assert_eq!(after.media, before.media, "the bin is the same");
    assert_eq!(
        after.sequences, before.sequences,
        "the timeline is the same"
    );
    assert_eq!(after.lanes, before.lanes, "the lanes are the same");
    assert_eq!(
        after.items.len(),
        before.items.len(),
        "no item came or went"
    );
    for (id, item) in before.items.iter() {
        if id == cue {
            // The cue keeps its place, its length, its offset and its link, and
            // takes new words timed over the same speech.
            let now = item_of(&after, id);
            assert_eq!(now.start, item.start);
            assert_eq!(now.len, item.len);
            assert_eq!(now.offset, item.offset);
            assert_eq!(now.lane, item.lane);
            assert_eq!(now.link, item.link);
            let Content::Title(title) = &now.content else {
                panic!("a caption keeps its title");
            };
            assert_eq!(title.content, "现再处理画面。");
            assert_eq!(title.words.len(), 1, "one word, timed over the whole cue");
            assert_eq!(title.words[0].start, words_of(item)[0].start);
            assert_eq!(title.words[0].end, words_of(item)[0].end);
        } else {
            assert_eq!(
                item_of(&after, id),
                **item,
                "item {id} is not the word list's business"
            );
        }
    }
}

#[test]
fn the_transcript_is_read_and_given_back_as_the_same_bytes() {
    let mut case = case("现在处理画面。", "再=在");
    let before = sha256::hex(
        serde_json::to_string(&case.transcript)
            .expect("a transcript serialises")
            .as_bytes(),
    );
    assert_eq!(case.found.len(), 1);
    case.applied(&[0]);
    let after = sha256::hex(
        serde_json::to_string(&case.transcript)
            .expect("still serialises")
            .as_bytes(),
    );
    assert_eq!(before, after, "the transcript was not touched");
}

// ----- what apply refuses ------------------------------------------------

#[test]
fn an_index_past_the_end_is_refused_by_name() {
    let case = case("现在处理画面。", "再=在");
    let fail = apply(
        &case.project.snapshot(),
        &case.transcript,
        &case.vocabulary,
        &case.found,
        &[3],
    )
    .expect_err("nothing there");
    assert!(
        matches!(
            fail,
            Fail::NoSuchSuggestion {
                index: 3,
                suggestions: 1
            }
        ),
        "{fail:?}"
    );
    let said = fail.to_string();
    assert!(said.contains("suggestion 3"), "{said}");
    assert!(said.contains("offered"), "{said}");
}

#[test]
fn selecting_the_same_suggestion_twice_is_refused_by_name() {
    let case = case("现在处理画面。", "再=在");
    let fail = case.refused(&[0, 0]);
    assert!(fail.contains("suggestion 0"), "{fail}");
    assert!(fail.contains("twice"), "{fail}");
}

#[test]
fn selecting_nothing_is_refused_by_name() {
    let case = case("现在处理画面。", "再=在");
    let fail = case.refused(&[]);
    assert!(fail.contains("nothing was selected"), "{fail}");
}

#[test]
fn a_timeline_with_no_caption_lane_is_refused_by_name() {
    let case = case("现在处理画面。", "再=在");
    let bare = project();
    let fail = apply(
        &bare.snapshot(),
        &case.transcript,
        &case.vocabulary,
        &case.found,
        &[0],
    )
    .expect_err("nothing to rewrite");
    assert!(matches!(fail, Fail::NoCaptionLane { .. }), "{fail:?}");
    assert!(fail.to_string().contains("caption lane"), "{fail}");
}

#[test]
fn a_suggestion_made_without_a_snapshot_is_refused_by_name() {
    let case = case("现在处理画面。", "再=在");
    let loose = suggest(&case.vocabulary, &case.transcript, None).expect("previewed");
    assert_eq!(loose.len(), 1);
    assert_eq!(loose[0].cue, None);
    let fail = apply(
        &case.project.snapshot(),
        &case.transcript,
        &case.vocabulary,
        &loose,
        &[0],
    )
    .expect_err("no cue to rewrite");
    assert!(matches!(fail, Fail::NoCue { index: 0, .. }), "{fail:?}");
}

#[test]
fn a_transcript_that_moved_under_a_suggestion_is_refused_by_name() {
    let case = case("现在处理画面。", "再=在");
    let moved = transcript("现左处理画面。");
    let fail = apply(
        &case.project.snapshot(),
        &moved,
        &case.vocabulary,
        &case.found,
        &[0],
    )
    .expect_err("the transcript says something else");
    assert!(matches!(fail, Fail::Stale { index: 0, .. }), "{fail:?}");
    assert!(fail.to_string().contains('左'), "{fail}");
}

#[test]
fn cue_words_that_moved_under_a_suggestion_are_refused_by_name() {
    let mut case = case("现在处理画面。", "再=在");
    let item = case.found[0].cue.expect("a cue").item;
    // The cue edited by hand: the same words, one character different, where
    // the suggestion was aimed.
    let mut title = title_of(m(&case.project.h), item);
    title.content = "现左处理画面。".to_string();
    let _ = exec(
        &mut case.project.h,
        Command::UpdateClip {
            item,
            patch: ItemPatch {
                title: Some(title),
                ..ItemPatch::default()
            },
        },
    );
    let fail = case.refused(&[0]);
    assert!(fail.contains("cue"), "{fail}");
    assert!(fail.contains('左'), "{fail}");
}

#[test]
fn a_cue_taken_out_of_the_captions_is_refused_by_name() {
    let mut case = case("现在处理画面。", "再=在");
    let item = case.found[0].cue.expect("a cue").item;
    let _ = exec(
        &mut case.project.h,
        Command::RemoveClips {
            items: vec![item],
            ripple: false,
        },
    );
    let fail = case.refused(&[0]);
    assert!(fail.contains(&item.to_string()), "{fail}");
    assert!(fail.contains("caption lane"), "{fail}");
}

// ----- the take 4.1 produced ----------------------------------------------

#[test]
fn the_planner_transcript_is_previewed_applied_and_undone_in_a_real_project() {
    let transcript = planner_transcript();
    assert_eq!(transcript.chars.len(), 63, "4.1's own take");
    println!("[real] transcript: {}", transcript.text);
    let before_sha = sha256::hex(
        serde_json::to_string(&transcript)
            .expect("a transcript serialises")
            .as_bytes(),
    );

    // A real project: a clip, and the take's own sentences placed on it.
    let mut project = project_of(20.0);
    let lane = project.captions(cues_of(&transcript));
    let vocabulary =
        Vocabulary::parse("# 4.3's list for this take\n再=在\n转场=转厂\n").expect("two terms");
    let snapshot = project.snapshot();
    let found = suggest(&vocabulary, &transcript, Some(&snapshot)).expect("previewed");

    // One of the two terms hits, and it is the false positive the brief asks
    // for: 在 in 在处理画面 is a preposition. One character, 0.35, not ticked.
    println!("[real] {} suggestion(s):", found.len());
    for suggestion in &found {
        println!(
            "  term {} `{}` -> `{}`, characters {:?}, {:.2}-{:.2} s, cue {:?}, confidence {:.2}, \
             preselected: {}",
            suggestion.term,
            suggestion.was,
            suggestion.now,
            suggestion.heard,
            suggestion.time.0 / 1000.0,
            suggestion.time.1 / 1000.0,
            suggestion.cue.map(|at| (at.item, at.from, at.to)),
            suggestion.confidence,
            suggestion.is_preselected()
        );
        println!("  why: {}", suggestion.why);
    }
    assert_eq!(
        found.len(),
        1,
        "one term hits, the other does not: {found:?}"
    );
    assert_eq!(found[0].was, "在");
    assert_eq!(found[0].now, "再");
    assert_eq!(found[0].confidence, 0.35);
    assert!(found[0].cue.is_some(), "the second cue says it");
    assert!(
        preselected(&found).is_empty(),
        "the list does not tick the false positive"
    );
    assert!(
        found.iter().all(|suggestion| suggestion.term == 0),
        "转场=转厂 does not hit this take at all: {found:?}"
    );

    // A person looked at it, decided - wrongly, on this word - and selected it
    // by hand, which is the only way a 0.35 hit reaches the document.
    let (before_raw, before_bare) = digest(project.h.current());
    let plan = apply(&snapshot, &transcript, &vocabulary, &found, &[0]).expect("selected by hand");
    println!("[real] batch: {:?}", plan.batch());
    println!("[real] note: {}", plan.summary.notes[0]);
    let outcome = run(project.h.current(), &plan.batch(), Origin(0)).expect("the batch lands");
    let commit = outcome.commit.expect("the words changed");
    let after = commit.document().tables().clone();
    project
        .h
        .record(commit, Step::new(vec![plan.batch()], (), ()))
        .unwrap();
    for cue in captions_at(&after, lane) {
        println!(
            "[real] cue {} {:.3}-{:.3} s: {}",
            cue.3, cue.0, cue.1, cue.2
        );
    }
    let (applied_raw, _) = digest(project.h.current());
    let back = project.h.undo().expect("one undo").document;
    let (undone_raw, undone_bare) = digest(&back);
    println!("[real] document before  {before_raw}");
    println!("[real] document applied {applied_raw}");
    println!("[real] document undone  {undone_raw}");
    println!("[real] without the id count: before {before_bare}, undone {undone_bare}");
    assert_eq!(undone_bare, before_bare, "one undo, byte for byte");
    assert_eq!(undone_raw, before_raw);
    assert_ne!(applied_raw, before_raw, "the batch changed the subtitle");

    // And the transcript is the same bytes it was read as.
    let after_sha = sha256::hex(
        serde_json::to_string(&transcript)
            .expect("still serialises")
            .as_bytes(),
    );
    println!("[real] transcript sha256 before {before_sha}");
    println!("[real] transcript sha256 after  {after_sha}");
    assert_eq!(before_sha, after_sha);
}

/// 4.1's take: the `zh-transcribe` run recorded as Planner's `transcript.json`.
///
/// The Planner's own file is read where it is there - that is the file the run
/// happened on, and it is what this test says it read - and the copy this crate
/// carries is what the test runs on anywhere else. Where both are there they
/// say the same thing, or the copy has drifted from the take.
fn planner_transcript() -> Transcript {
    let carried =
        std::fs::read_to_string(fixture("planner-4.1-transcript.json")).expect("the carried take");
    let planner = std::env::var("CONCAT_PLANNER_TRANSCRIPT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("D:/concat-deps/planner-4.1/transcript.json"));
    if let Ok(theirs) = std::fs::read_to_string(&planner) {
        // Compared across line endings, not after parsing. The repository's
        // `.gitattributes` is `* text=auto`, so a checkout with
        // `core.autocrlf=true` - this one - hands the carried copy CRLF where
        // the Planner wrote LF: one byte of the checkout's, not of the take.
        // Normalising both sides keeps this a byte-for-byte comparison of what
        // the run actually said; comparing the parsed JSON instead would let a
        // key order or a number's spelling drift past, which is the very thing
        // this check exists to catch.
        let wanted = without_line_endings(&theirs);
        let have = without_line_endings(&carried);
        assert_eq!(
            wanted,
            have,
            "{} is not the take this crate carries{}",
            planner.display(),
            first_difference(&wanted, &have, &theirs, &carried)
        );
        println!("[real] read {}", planner.display());
        return from_json(&theirs);
    }
    println!(
        "[real] {} is not here; reading the carried copy",
        planner.display()
    );
    from_json(&carried)
}

fn from_json(text: &str) -> Transcript {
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

/// The same text with every line ended the one way, so two copies of a file can
/// be compared for what they say rather than for how the machine that wrote
/// them out ends a line.
fn without_line_endings(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// Where two texts first differ and how long each is, as the tail of a failure
/// message: a real drift should read as "at 1234" rather than as two walls of
/// JSON.
fn first_difference(wanted: &str, have: &str, theirs: &str, carried: &str) -> String {
    let at = wanted
        .bytes()
        .zip(have.bytes())
        .position(|(one, other)| one != other)
        .unwrap_or_else(|| wanted.len().min(have.len()));
    format!(
        " (planner {} bytes, carried {} bytes, first difference at {at})",
        theirs.len(),
        carried.len()
    )
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

// ----- reading a document the tests made ----------------------------------

/// The document as the file writes it, and the same with the id counter left
/// out - which is the difference an undo is allowed to keep.
fn digest(document: &Document<Model>) -> (String, String) {
    let text = concat_doc::file::write(document);
    let raw = sha256::hex(text.as_bytes());
    let mut value: serde_json::Value = serde_json::from_str(&text).expect("the file's own JSON");
    if let Some(object) = value.as_object_mut() {
        object.remove("mint");
    }
    let bare = sha256::hex(
        serde_json::to_string(&value)
            .expect("JSON again")
            .as_bytes(),
    );
    (raw, bare)
}

fn item_of(model: &Model, id: ItemId) -> Item {
    (**model.items.get(id).expect("the item")).clone()
}

fn title_of(model: &Model, id: ItemId) -> Title {
    match item_of(model, id).content {
        Content::Title(title) => title,
        _ => panic!("{id} is a caption"),
    }
}

fn words_of(item: &Item) -> Vec<TimedWord> {
    match &item.content {
        Content::Title(title) => title.words.clone(),
        _ => Vec::new(),
    }
}

fn captions_at(model: &Model, lane: LaneId) -> Vec<(f64, f64, String, ItemId)> {
    let mut out: Vec<(f64, f64, String, ItemId)> = model
        .items
        .index()
        .on_lane(lane)
        .filter_map(|(id, start, end)| {
            let item = model.items.get(id)?;
            let Content::Title(title) = &item.content else {
                return None;
            };
            Some((
                ms(seconds(start)),
                ms(seconds(end)),
                title.content.clone(),
                id,
            ))
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}
