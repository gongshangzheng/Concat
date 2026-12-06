// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Chinese speech transcription for the vedit workflow.
//!
//! The chain the design (`openspec/changes/migrate-vedit-features-to-concat`,
//! D4) picked has two models: SenseVoiceSmall hears the speech and puts the
//! punctuation in, and Fa-zh aligns that text to the sound so every character
//! has a start and an end. This crate is the character-timed transcript that
//! falls out of the two, and the failure a missing model produces.
//!
//! - [`bundle`] - the twelve files the two models are installed as, and the
//!   error naming the model that is not there.
//! - [`sensevoice`] - the decoder's own output: its event tags, the spoken
//!   text with the colloquial words and punctuation left in, and the coarse
//!   per-token times it reports.
//! - [`transcript`] - that text fused with the aligner's per-character times,
//!   split into sentences, with the measurement that says how far the times
//!   are from a reference.
//!
//! What this crate does **not** do yet is run the two models. Both are
//! mirrored as PyTorch checkpoints (`model.pt`), and running them from Rust
//! needs ONNX graphs the mirror does not carry; see `README.md` for the
//! measurements, the gap, and what closing it takes. So the pieces here are
//! the ones that can be verified against recorded model output today, and
//! they are the pieces the review tools (tasks 3.4 onwards) consume.
//!
//! The models are Apache-2.0; nothing here ships a weight.

pub mod bundle;
pub mod sensevoice;
pub mod transcript;

pub use bundle::Bundle;
pub use sensevoice::{Emotion, Event, Heard, Itn, Raw};
pub use transcript::{Aligned, Char, Deviation, Sentence, Transcript};

/// Why a Chinese transcription could not be produced.
///
/// Every arm names what failed. A missing model names the model, because the
/// person seeing the message is the one who has to download it; a shape that
/// does not line up names both counts, because a silent repair would put a
/// character's time on its neighbour and every cut made from it would be
/// wrong.
#[derive(Debug, thiserror::Error)]
pub enum Fail {
    /// A model the transcription needs is not installed.
    #[error(
        "the `{model}` model is not installed: {} is missing {} of its files ({})",
        .dir.display(),
        .files.len(),
        .files.join(", ")
    )]
    Missing {
        /// The model, as the mirror and Settings name it.
        model: &'static str,
        /// The directory it should have been installed in.
        dir: std::path::PathBuf,
        /// The files that were not there.
        files: Vec<String>,
    },
    /// The decoder reported an event tag the model's vocabulary does not
    /// have, so the text cannot be trusted to be the model's.
    #[error("SenseVoice reported the tag `{0}`, which is not in the model's vocabulary")]
    UnknownTag(String),
    /// The decoder reported a different number of tokens and of times.
    #[error("SenseVoice reported {tokens} tokens but {spans} times")]
    TokensAndSpans {
        /// How many tokens the decoder reported.
        tokens: usize,
        /// How many times it reported.
        spans: usize,
    },
    /// The aligner's characters do not line up with the ones the decoder
    /// heard, so its times belong to some other text.
    #[error(
        "the aligner returned {aligned} characters for the {spoken} spoken ones \
         in the transcript{}",
        .first_difference.as_ref().map(|d| format!("; they first differ at {d}")).unwrap_or_default()
    )]
    AlignmentMismatch {
        /// How many spoken characters the decoder's text has.
        spoken: usize,
        /// How many characters the aligner returned.
        aligned: usize,
        /// Where the two sequences first differ, if they are the same length.
        first_difference: Option<String>,
    },
}
