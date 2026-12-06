// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Voice envelopes and BGM ducking keys for the vedit workflow.
//!
//! The prototype answers one question: can Concat's existing volume
//! keyframes carry speech-driven BGM ducking well enough that a separate
//! pre-rendered mix is unnecessary? [`envelope`] measures the voice;
//! [`ducking`] turns that measurement into a gain curve and a short list
//! of linear keys; [`keys`] turns the keys into one `concat-doc` batch,
//! which is one undo step.
//!
//! Nothing here writes a project or calls FFmpeg's sidechain compressor.
//! The keys go through the same `setClipKey` path a person's automation
//! uses, so the export, the preview and undo all see one kind of edit.
//!
//! The 5.1 comparison found the edit and undo path sound, but the fixed
//! depth and hold/release ride does not match the external sidechain, and
//! the export's `volume=...:eval=frame` collapses a short attack into one
//! step. See `README.md` for the measurements and the decision to use an
//! external pre-rendered bed for delivery.

pub mod compare;
pub mod ducking;
pub mod envelope;
pub mod keys;

pub use ducking::{DuckKey, DuckPlan, DuckingParams, SpeechSpan};
pub use envelope::{Envelope, analyze, analyze_file};
pub use keys::{batch_json, commands, request_json};
