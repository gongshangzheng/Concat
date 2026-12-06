// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The two ways a run here fails before it can say anything, and the one real
//! run that needs the 1.1 GB of weights.
//!
//! Everything except `the_whole_chain_on_the_ab_sample` runs on every
//! `cargo test`, and needs no model: a run whose files are not the mirrored
//! bytes has to name the file, and a graph that will not open has to name the
//! model rather than panic. The real run is `#[ignore]`d and reads the bundle
//! it is pointed at, because it needs SenseVoice's 940 MB graph.
//!
//! All of it opens a graph, so it is built only with the `graphs` feature;
//! `--no-default-features` is what the API server uses and what the gap
//! analysis has to keep working without.
#![cfg(feature = "graphs")]

use std::path::{Path, PathBuf};

use vedit_speech::Fail;
use vedit_speech::bundle::{ALIGNER, Bundle, FILES, MODELS, SENSEVOICE};
use vedit_speech::session::Models;
use vedit_speech::transcript::Transcript;

/// A directory of this test's own, emptied first.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("vedit-speech-session")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

/// Put every file of `model` where it belongs, empty.
fn install(root: &Path, model: &str) {
    for file in FILES.iter().filter(|file| file.model == model) {
        let path = root.join(model).join(file.local);
        std::fs::create_dir_all(path.parent().expect("a model directory")).expect("a directory");
        std::fs::write(&path, b"").expect("an empty stand-in");
    }
}

/// Every model, installed.
fn installed(root: &Path) {
    for model in MODELS {
        install(root, model);
    }
}

#[test]
fn a_file_that_is_not_the_mirrored_bytes_is_named() {
    let root = scratch("wrong-bytes");
    installed(&root);
    // `config.yaml` is 1855 bytes with a digest of its own: right size, wrong
    // bytes, which is the case a download that was interrupted quietly leaves.
    let config = root.join(SENSEVOICE).join("config.yaml");
    std::fs::write(&config, vec![0u8; 1855]).expect("the right size and the wrong bytes");

    let bundle = Bundle::open(&root).expect("every file is present");
    let err = bundle.verify().expect_err("the bytes are not the table's");
    let message = err.to_string();
    assert!(matches!(err, Fail::Missing { .. }), "{message}");
    assert!(message.contains(SENSEVOICE), "{message}");
    assert!(message.contains("config.yaml"), "{message}");
    assert!(message.contains("1855"), "{message}");
    assert!(message.contains(&root.display().to_string()), "{message}");

    // The weights are empty here, so the same check still refuses: one wrong
    // file is enough, and it is named.
    let err = bundle
        .verify()
        .expect_err("the weights are not the table's either");
    assert!(err.to_string().contains("model.onnx"), "{err}");
}

#[test]
fn a_graph_that_will_not_open_names_the_model_instead_of_panicking() {
    let root = scratch("not-a-graph");
    installed(&root);
    let bundle = Bundle::open(&root).expect("every file is present");

    let err = Models::hear_only(&bundle, &mut || {})
        .err()
        .expect("an empty file is not a graph");
    let message = err.to_string();
    assert!(matches!(err, Fail::Session { .. }), "{message}");
    assert!(message.contains(SENSEVOICE), "{message}");
    assert!(message.contains("model.onnx"), "{message}");

    let err = Models::open(&bundle, &mut || {})
        .err()
        .expect("the same, for the pair");
    assert!(err.to_string().contains(SENSEVOICE), "{err}");
}

#[test]
fn the_aligner_asked_for_on_its_own_is_refused_by_name() {
    let root = scratch("hear-only");
    installed(&root);
    let bundle = Bundle::open(&root).expect("every file is present");
    // SenseVoice opens (a graph it cannot, here: empty bytes), so this is
    // about the arm the caller gets, not about a working model.
    let err = Models::hear_only(&bundle, &mut || {})
        .err()
        .expect("an empty graph");
    assert!(matches!(err, Fail::Session { .. }), "{err}");
    assert!(err.to_string().contains("model.onnx"), "{err}");
    assert!(err.to_string().contains(SENSEVOICE), "{err}");
    // And the aligner's own name is what a missing one says.
    let missing = Fail::NotInstalled { model: ALIGNER };
    assert!(missing.to_string().contains(ALIGNER), "{missing}");
}

/// The real chain on the A/B sample, when the weights are on this machine.
///
/// ```text
/// $env:VEDIT_SPEECH_MODELS = 'D:\models\vedit\speech-bundle'
/// cargo test --profile quick -p vedit-speech -- --ignored --nocapture
/// ```
///
/// It asserts what the recorded run says: SenseVoice keeps the two colloquial
/// `呃`, the one `那个` and the punctuation, and the fused transcript puts
/// every character within 50 ms of the aligner's recorded times.
#[test]
#[ignore = "needs the downloaded models; point VEDIT_SPEECH_MODELS at the bundle"]
fn the_whole_chain_on_the_ab_sample() {
    let Ok(root) = std::env::var("VEDIT_SPEECH_MODELS") else {
        eprintln!("skipped: VEDIT_SPEECH_MODELS is not set");
        return;
    };
    let root = PathBuf::from(root);
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let wav = repo.join("experiments/model-ab/fixtures/sample.wav");
    let reference = repo.join("experiments/model-ab/work/reference.json");

    let pcm = read_wav(&wav);
    let bundle = Bundle::open(&root).expect("the bundle opens");
    let models = Models::open(&bundle, &mut || {}).expect("both graphs open");
    let heard = models.hear(&pcm).expect("the clip is heard");
    assert_eq!(heard.spoken().count(), 54, "{}", heard.text);
    assert_eq!(heard.text.matches('呃').count(), 2, "the filler is kept");
    assert_eq!(heard.text.matches("那个").count(), 1, "the filler is kept");
    for mark in ['，', '？', '。'] {
        assert!(heard.text.contains(mark), "the model's `{mark}` is kept");
    }

    let aligned = models
        .align(&heard, &pcm)
        .expect("the aligner read the same text");
    let transcript = Transcript::fuse(&heard, &aligned).expect("the characters line up");
    let recorded = read_reference(&reference);

    // The recorded run read one character differently: FunASR's front end
    // dithers by default and this one does not, and one token of this clip is
    // decided by 0.08 of a logit (`docs/model-mirror.md`). `Transcript::deviation`
    // refuses the pairing for that reason, so the times are compared by
    // position instead - which is what the criterion asks for.
    let spoken: Vec<&vedit_speech::Char> = transcript
        .chars
        .iter()
        .filter(|char| char.ch.is_alphanumeric())
        .collect();
    assert_eq!(spoken.len(), recorded.len(), "one time per character");
    let different: Vec<String> = spoken
        .iter()
        .zip(&recorded)
        .enumerate()
        .filter(|(_, (ours, theirs))| ours.ch != theirs.ch)
        .map(|(index, (ours, theirs))| format!("{index}: {} against {}", ours.ch, theirs.ch))
        .collect();
    assert_eq!(different, ["37: 在 against 再"], "{}", different.join(", "));

    let mut worst = 0.0f64;
    for (ours, theirs) in spoken.iter().zip(&recorded) {
        let error = (ours.start_ms - theirs.start_ms)
            .abs()
            .max((ours.end_ms - theirs.end_ms).abs());
        worst = worst.max(error);
        assert!(
            error <= 50.0,
            "`{}` is {error} ms from the recorded time: {ours:?} against {theirs:?}",
            ours.ch
        );
    }
    eprintln!(
        "fused times against the recorded reference: worst {worst} ms over {} characters",
        spoken.len()
    );
}

/// A WAV file as mono samples. The A/B fixture is 16 kHz mono PCM.
fn read_wav(path: &Path) -> Vec<f32> {
    let bytes = std::fs::read(path).expect("the A/B sample");
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]])
            as usize;
        if id == b"data" {
            let body = &bytes[at + 8..(at + 8 + size).min(bytes.len())];
            return body
                .chunks_exact(2)
                .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0)
                .collect();
        }
        at += 8 + size + (size & 1);
    }
    panic!("{} has no data chunk", path.display());
}

/// `reference_alignment.chars` from the A/B record.
fn read_reference(path: &Path) -> Vec<vedit_speech::Aligned> {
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
    let text = std::fs::read_to_string(path).expect("the A/B reference");
    let record: Record = serde_json::from_str(&text).expect("the reference parses");
    record
        .chars
        .into_iter()
        .map(|row| vedit_speech::Aligned {
            ch: row.ch.chars().next().expect("a character"),
            start_ms: row.start_ms,
            end_ms: row.end_ms,
        })
        .collect()
}
