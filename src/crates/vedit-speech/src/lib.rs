// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Chinese speech transcription for the vedit workflow.
//!
//! The chain the design (`openspec/changes/migrate-vedit-features-to-concat`,
//! D4) picked has two models: SenseVoiceSmall hears the speech and puts the
//! punctuation in, and Fa-zh aligns that text to the sound so every character
//! has a start and an end. This crate is that chain, from a clip's 16 kHz
//! samples to the character-timed transcript the review tools cut on.
//!
//! - [`bundle`] - the twelve files the two models are installed as, the check
//!   that their bytes are the mirrored bytes, and the error naming the model
//!   that is not there.
//! - [`frontend`] - what both graphs take instead of sound: Kaldi
//!   filterbanks, the low frame rate splice, and the `am.mvn` statistics.
//! - [`session`] - the two ONNX graphs on [`concat_infer`], the seam between
//!   them and the modules below.
//! - [`ctc`] - reading SenseVoice's emission: the greedy text, and the forced
//!   alignment that gives each token its span.
//! - [`aligner`] - Fa-zh's CIF peaks read into per-character times.
//! - [`sensevoice`] - the decoder's own output: its event tags, the spoken
//!   text with the colloquial words and punctuation left in, and the coarse
//!   per-token times it reports.
//! - [`transcript`] - that text fused with the aligner's per-character times,
//!   split into sentences, with the measurement that says how far the times
//!   are from a reference.
//! - [`candidates`] - the gaps the review tools cut on: the silence between two
//!   sentences, the pause between two characters, and the breath an energy
//!   envelope hears in a hole.
//!
//! [`Models::transcript`] is the whole chain in one call. Its input is
//! 16 kHz mono samples in `f32` between -1 and 1 - the shape `concat-media`
//! hands out, and the rate both models were trained at; a clip at another rate
//! has to be resampled before it gets here, and nothing in this crate guesses
//! at that.
//!
//! Everything from [`transcript`] down is arithmetic over times and needs no
//! model, which is what the `graphs` feature is for: a consumer that only reads
//! a finished transcript - `concat-api`, serving `speech.candidates` - builds
//! this crate with `default-features = false` and does not link an inference
//! runtime for a question about where the pauses are.
//!
//! The models are Apache-2.0; nothing here ships a weight.

pub mod aligner;
pub mod bundle;
pub mod candidates;
pub mod ctc;
pub mod frontend;
pub mod sensevoice;
#[cfg(feature = "graphs")]
pub mod session;
pub mod transcript;

/// SHA-256, the one hash this fork spells an identity with: the twelve model
/// files are checked against the table in `models/manifest.toml` with it, and
/// `concat-api` hashes a clip's source into `speech.candidates`'s identity
/// with it, so a reply can be compared against a file that has not moved.
pub mod sha256;

pub use bundle::Bundle;
pub use candidates::{Candidate, EnvelopePoint, Kind, Limits, Span};
pub use frontend::{FrontEnd, Mvn};
pub use sensevoice::{Emotion, Event, Heard, Itn, Raw};
#[cfg(feature = "graphs")]
pub use session::Models;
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
    /// A model the transcription needs is not installed: a file is missing,
    /// or is not the bytes the mirror carries.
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
        /// The files that were not there, or were not the file the table
        /// carries.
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
    /// The forced alignment gave a different number of tokens than the text
    /// has characters, so some token's time would land on another's.
    #[error(
        "the forced alignment gave {tokens} tokens for the {spoken} spoken characters \
         in the transcript"
    )]
    Unaligned {
        /// How many spoken characters the text has.
        spoken: usize,
        /// How many tokens the alignment reported.
        tokens: usize,
    },
    /// The aligner fired a different number of times than the characters it
    /// was given, so its times cannot be put one to a character.
    #[error("the aligner fired {peaks} times for the {chars} characters it was given")]
    Fired {
        /// How many characters were sent to the aligner.
        chars: usize,
        /// How many times it fired.
        peaks: usize,
    },
    /// The aligner's tokenizer split the text into a different number of
    /// tokens than there are characters, so a compute-time budget spent on
    /// one character would land on another.
    #[error("the aligner's tokenizer split {chars} characters into {tokens} tokens")]
    Segmented {
        /// How many characters were sent.
        chars: usize,
        /// How many tokens came back.
        tokens: usize,
    },
    /// A clip too short to have a single frame of features - 400 samples,
    /// 25 ms.
    #[error("the clip is {samples} samples, shorter than one 25 ms frame at 16 kHz")]
    NoFrames {
        /// How many samples it had.
        samples: usize,
    },
    /// The aligner is not open, so the question cannot be answered.
    #[error(
        "the `{model}` model is not installed, so a character-accurate transcript \
         cannot be made; the decoder's own times are a fifth of a second out"
    )]
    NotInstalled {
        /// Which model was wanted.
        model: &'static str,
    },
    /// A graph would not open or would not run.
    #[error("the `{model}` model's session failed: {why}")]
    Session {
        /// Which model.
        model: &'static str,
        /// What ONNX Runtime said.
        why: String,
    },
    /// `am.mvn` could not be read: the statistics every feature is shifted and
    /// scaled by.
    #[error("{}: {why}", .path.display())]
    Mvn {
        /// The file that would not read.
        path: std::path::PathBuf,
        /// What went wrong.
        why: String,
    },
    /// A model's `config.yaml`, `tokens.json` or `seg_dict` could not be read.
    #[error("{}: {why}", .path.display())]
    Config {
        /// The file that would not read.
        path: std::path::PathBuf,
        /// What went wrong.
        why: String,
    },
    /// The transcript handed over cannot be analysed: a character with no
    /// time, times that go backwards, or a character that is not one.
    #[error("the transcript cannot be analysed: {why}")]
    Transcript {
        /// What is wrong with it, and where.
        why: String,
    },
    /// The energy envelope handed over cannot be used: a point with no
    /// measurement, points out of order, or an empty list where `None` was
    /// meant.
    #[error("the energy envelope cannot be used: {why}")]
    Envelope {
        /// What is wrong with it, and where.
        why: String,
    },
    /// The analysis limits cannot be used.
    #[error("the analysis limits cannot be used: {why}")]
    Limits {
        /// What is wrong with them, and which field.
        why: String,
    },
}
