// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! What the two models' recorded output comes to, and what a missing model
//! says.
//!
//! The records are real: `fixtures/sensevoice-raw.json` is SenseVoiceSmall's
//! answer for `experiments/model-ab/fixtures/sample.wav`, and
//! `experiments/model-ab/work/reference.json` is Fa-zh's alignment of the
//! same clip, both produced by the A/B experiment. Neither is a hand-written
//! expectation, so a test here fails when the code stops agreeing with what
//! the models actually said.

use std::path::{Path, PathBuf};

use vedit_speech::Fail;
use vedit_speech::bundle::{ALIGNER, Bundle, FILES, MODELS, SENSEVOICE};
use vedit_speech::sensevoice::{Emotion, Event, Itn, Raw};
use vedit_speech::transcript::{Aligned, Transcript};

/// What the decoder said, word for word, once its tags are off.
const SAID: &str = "大家好，呃，今天想跟大家聊聊口播剪辑那个我们先把停顿找出来，再看语气，\
                    对吧？最后呢呃再处理画面，别着急，慢慢来，效果反而更好。";

/// The repository root, from this crate's directory.
fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// SenseVoiceSmall's recorded answer for the sample.
fn heard() -> vedit_speech::Heard {
    let raw: Raw = serde_json::from_str(include_str!("fixtures/sensevoice-raw.json"))
        .expect("the fixture is the model's own output");
    raw.decode()
        .expect("the model's own tags are in its vocabulary")
}

/// Fa-zh's recorded alignment of that same sample: `char` and two times, one
/// row per spoken character.
fn reference() -> Vec<Aligned> {
    #[derive(serde::Deserialize)]
    struct Record {
        chars: Vec<Row>,
    }
    #[derive(serde::Deserialize)]
    struct Row {
        #[serde(rename = "char")]
        ch: String,
        start_ms: f64,
        end_ms: f64,
    }

    let path = repo().join("experiments/model-ab/work/reference.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|err| {
        panic!(
            "{}: {err}. The A/B experiment's reference is an input to these tests.",
            path.display()
        )
    });
    let record: Record =
        serde_json::from_str(&text).expect("the reference is the aligner's output");
    record
        .chars
        .iter()
        .map(|row| {
            let mut chars = row.ch.chars();
            let ch = chars.next().expect("a character");
            assert!(
                chars.next().is_none(),
                "one character per row, got `{}`",
                row.ch
            );
            Aligned {
                ch,
                start_ms: row.start_ms,
                end_ms: row.end_ms,
            }
        })
        .collect()
}

#[test]
fn the_decoder_output_keeps_punctuation_and_the_words_that_were_said() {
    let heard = heard();

    assert_eq!(heard.language.as_deref(), Some("zh"));
    assert_eq!(heard.emotion, Some(Emotion::Neutral));
    assert_eq!(heard.event, Some(Event::Speech));
    assert_eq!(heard.itn, Some(Itn::With));

    // Every character the model wrote, in the order it wrote them: the
    // colloquial words are not tidied away and the punctuation is still
    // there, which is what makes the transcript something a reviewer can
    // read.
    assert_eq!(heard.text, SAID);
    assert_eq!(
        heard.text.matches('呃').count(),
        2,
        "the filler `呃` is kept"
    );
    assert_eq!(
        heard.text.matches("那个").count(),
        1,
        "the filler `那个` is kept"
    );
    for mark in ['，', '？', '。'] {
        assert!(heard.text.contains(mark), "the model's `{mark}` is kept");
    }

    // One token per character here, each with the span the model gave it.
    assert_eq!(heard.tokens.len(), 63);
    assert_eq!(
        heard.spoken().count(),
        54,
        "the characters the aligner lines times up with"
    );
}

#[test]
fn a_tag_the_vocabulary_does_not_have_is_refused() {
    let raw = Raw {
        text: "<|zh|><|KLINGON|>你好".into(),
        words: vec!["你".into(), "好".into()],
        timestamp: vec![[0, 100], [100, 200]],
    };
    let err = raw.decode().expect_err("a tag the model cannot produce");
    let message = err.to_string();
    assert!(message.contains("<|KLINGON|>"), "{message}");
}

#[test]
fn a_token_without_a_time_is_refused() {
    let raw = Raw {
        text: "<|zh|><|withitn|>你好".into(),
        words: vec!["你".into(), "好".into()],
        timestamp: vec![[0, 100]],
    };
    let err = raw.decode().expect_err("two tokens and one time");
    assert!(
        matches!(
            err,
            Fail::TokensAndSpans {
                tokens: 2,
                spans: 1
            }
        ),
        "{err}"
    );
}

#[test]
fn the_fused_transcript_keeps_every_character_within_the_tolerance() {
    let heard = heard();
    let reference = reference();
    let transcript = Transcript::fuse(&heard, &reference).expect("the aligner read the same text");

    // Fusing must not move a time: the aligner's boundaries are the ones the
    // cut will be made on, and a shift of even one frame per character would
    // add up over a sentence.
    let deviation = transcript
        .deviation(&reference)
        .expect("the same characters");
    assert_eq!(deviation.mae_ms, 0.0, "{deviation:?}");
    assert!(deviation.within(100.0), "{deviation:?}");

    assert_eq!(
        transcript.text, heard.text,
        "no character was dropped or added"
    );
    assert_eq!(
        transcript
            .chars
            .iter()
            .filter(|c| !c.ch.is_alphanumeric())
            .count(),
        9
    );

    // Punctuation sits on the boundary of the character before it, which is
    // where the sentence break has to fall.
    let comma = transcript
        .chars
        .iter()
        .find(|c| c.ch == '，')
        .expect("a comma");
    assert_eq!(comma.start_ms, comma.end_ms, "punctuation takes no time");
    assert!(comma.start_ms > 0.0);

    assert_eq!(transcript.sentences.len(), 2, "{:?}", transcript.sentences);
    assert_eq!(
        transcript.sentences[0].text,
        "大家好，呃，今天想跟大家聊聊口播剪辑那个我们先把停顿找出来，再看语气，对吧？"
    );
    assert_eq!(
        transcript.sentences[1].text,
        "最后呢呃再处理画面，别着急，慢慢来，效果反而更好。"
    );
    for pair in transcript.sentences.windows(2) {
        assert!(
            pair[0].end_ms <= pair[1].start_ms,
            "sentences do not overlap"
        );
    }
    assert_eq!(
        transcript.sentences[1].end_ms,
        transcript.chars.last().expect("characters").end_ms
    );
}

#[test]
fn the_decoder_times_alone_miss_the_hundred_millisecond_target() {
    let heard = heard();
    let reference = reference();
    let transcript = Transcript::coarse(&heard);
    let deviation = transcript
        .deviation(&reference)
        .expect("the same characters");

    // The A/B experiment measured 173 ms mean and 320 ms at the ninety-fifth
    // percentile for this model on this clip. A run that comes out near those
    // numbers says the coarse path is what it was: a sentence-level answer,
    // not a character-level one.
    assert!(
        !deviation.within(100.0),
        "coarse times are not character-accurate: {deviation:?}"
    );
    assert!(
        (150.0..=200.0).contains(&deviation.mae_ms),
        "mean {}, the experiment measured 173.3",
        deviation.mae_ms
    );
    assert!(
        deviation.p95_ms >= 300.0,
        "ninety-fifth percentile {}",
        deviation.p95_ms
    );
    assert!(
        deviation.max_ms >= 2000.0,
        "worst character {}",
        deviation.max_ms
    );
    assert_eq!(deviation.chars, 54);
}

#[test]
fn a_bundle_with_no_models_names_the_one_that_is_missing() {
    let root = scratch("empty");
    let err = Bundle::open(&root).expect_err("no models are installed");
    let message = err.to_string();
    assert!(message.contains(SENSEVOICE), "{message}");
    assert!(message.contains("model.onnx"), "{message}");
    assert!(message.contains(&root.display().to_string()), "{message}");

    install(&root, SENSEVOICE);
    let err = Bundle::open(&root).expect_err("the aligner is still missing");
    let message = err.to_string();
    assert!(message.contains(ALIGNER), "{message}");
    assert!(message.contains("seg_dict"), "{message}");
}

#[test]
fn a_complete_install_opens() {
    let root = scratch("complete");
    for model in MODELS {
        install(&root, model);
    }
    let bundle = Bundle::open(&root).expect("every file is there");
    assert_eq!(bundle.root(), root.as_path());
    assert_eq!(bundle.dir(SENSEVOICE), root.join(SENSEVOICE));
    let weights = FILES
        .iter()
        .find(|file| file.model == ALIGNER && file.local == "model.onnx")
        .expect("the aligner's weights");
    assert_eq!(bundle.path(weights), root.join(ALIGNER).join("model.onnx"));
    assert_eq!(weights.bytes, 157_819_387);
}

#[test]
fn the_model_table_agrees_with_the_mirror() {
    #[derive(serde::Deserialize)]
    struct Manifest {
        model: Vec<Row>,
    }
    #[derive(serde::Deserialize)]
    struct Row {
        id: String,
        family: String,
        file: String,
        bytes: u64,
        sha256: String,
    }

    let path = repo().join("models/manifest.toml");
    let text = std::fs::read_to_string(&path).expect("the mirror's table");
    let manifest: Manifest = toml::from_str(&text).expect("the mirror's table parses");
    let mirrored: Vec<Row> = manifest
        .model
        .into_iter()
        .filter(|row| row.family == "vedit")
        .collect();

    assert_eq!(
        mirrored.len(),
        FILES.len(),
        "the two tables have the same rows"
    );
    for file in FILES {
        let row = mirrored
            .iter()
            .find(|row| row.id == file.mirror_id)
            .unwrap_or_else(|| panic!("`{}` is not in {}", file.mirror_id, path.display()));
        assert_eq!(
            row.file, file.mirror_id,
            "the mirror is flat: asset name is file name"
        );
        assert_eq!(row.bytes, file.bytes, "`{}` bytes", file.mirror_id);
        assert_eq!(row.sha256, file.sha256, "`{}` digest", file.mirror_id);
    }
}

#[test]
fn the_model_table_agrees_with_the_downloader() {
    // `concat-host`'s table is what installs each file under the name this
    // crate reads it by, so the two have to name the same files the same way.
    // The table is Rust, not data, so it is read the way a person reads it:
    // each entry opens with its `id` and closes with its `licence`.
    let path = repo().join("src/crates/concat-host/src/models.rs");
    let text = std::fs::read_to_string(&path).expect("the downloader's table");
    let name = |line: &str, field: &str| -> Option<String> {
        let value = line.trim().strip_prefix(field)?.strip_prefix(':')?.trim();
        Some(value.trim_end_matches(',').trim_matches('"').to_string())
    };
    let mut rows: Vec<(String, String, String)> = Vec::new();
    let (mut id, mut model) = (None, None);
    for line in text.lines() {
        if let Some(value) = name(line, "id") {
            id = Some(value);
        } else if let Some(value) = name(line, "model") {
            model = Some(value);
        } else if let Some(local) = name(line, "local") {
            let staged = (id.clone(), model.clone(), local);
            if let (Some(id), Some(model), local) = staged {
                rows.push((id, model, local));
            }
        }
    }

    assert_eq!(
        rows.len(),
        FILES.len(),
        "the downloader installs the same twelve files"
    );
    for file in FILES {
        let row = rows
            .iter()
            .find(|(id, _, _)| id == file.mirror_id)
            .unwrap_or_else(|| panic!("`{}` is not in {}", file.mirror_id, path.display()));
        assert_eq!(row.1, file.model, "`{}` model", file.mirror_id);
        assert_eq!(row.2, file.local, "`{}` installed name", file.mirror_id);
    }
}

/// A directory of this test's own, emptied first.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("vedit-speech")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

/// Put `model`'s files where they belong, empty: this crate asks only whether
/// they are there, and the downloading side is what checks the bytes.
fn install(root: &Path, model: &str) {
    for file in FILES.iter().filter(|file| file.model == model) {
        let path = root.join(model).join(file.local);
        std::fs::create_dir_all(path.parent().expect("a model directory")).expect("a directory");
        std::fs::write(&path, b"").expect("an empty stand-in");
    }
}
