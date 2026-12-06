// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The two models a Chinese transcription needs, and the error a missing one
//! is.
//!
//! Both are downloaded rather than shipped, and both are more than their
//! weights: SenseVoice's tokenizer is a SentencePiece model beside a token
//! table, and each model's front end carries its own `am.mvn` statistics.
//! [`FILES`] is that list, and it is the same list `models/manifest.toml`
//! keeps for the mirror and `concat-host`'s `CHINESE_SPEECH_MODELS` keeps for
//! the downloader; a test here fails if the three stop agreeing.
//!
//! This crate asks whether the files are there, and - on request - whether
//! they are the file the table names. The downloader already checks each file
//! against the digest before it lets anything call the model installed, so
//! [`Bundle::open`] only looks for the files; a caller that wants the bytes
//! proved calls [`Bundle::verify`], which hashes all twelve.

use std::path::{Path, PathBuf};

use crate::Fail;
use crate::sha256;

/// SenseVoiceSmall: transcription, punctuation, and the colloquial words
/// kept as they were spoken.
pub const SENSEVOICE: &str = "sensevoice-small";

/// Fa-zh (`iic/speech_timestamp_prediction-v1-16k-offline`): forced alignment
/// of a transcript to its sound, which is where the character times come
/// from - SenseVoice's own are a fifth of a second out at the median.
pub const ALIGNER: &str = "fa-zh";

/// Both models, in the order a transcription loads them.
pub const MODELS: [&str; 2] = [SENSEVOICE, ALIGNER];

/// One file of one model: the name it has on the mirror, the name it has once
/// installed, and what proves it arrived whole.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct File {
    /// The model it belongs to: one of [`MODELS`].
    pub model: &'static str,
    /// The flat asset name on the mirror, `models/manifest.toml`'s `id`.
    pub mirror_id: &'static str,
    /// The name it has in the installed model directory, which is the name
    /// the inference code expects.
    pub local: &'static str,
    /// Its size, for a progress bar.
    pub bytes: u64,
    /// What the download must hash to.
    pub sha256: &'static str,
}

/// Every file both models are installed as.
pub const FILES: [File; 12] = [
    File {
        model: "sensevoice-small",
        mirror_id: "sensevoice-small-model.onnx",
        local: "model.onnx",
        bytes: 937_617_178,
        sha256: "977016bd9c79f9eb343430b5cc305e07ab64d5212dff41b0dcfa1694bee9a8cb",
    },
    File {
        model: "sensevoice-small",
        mirror_id: "sensevoice-small-config.yaml",
        local: "config.yaml",
        bytes: 1_855,
        sha256: "f71e239ba36705564b5bf2d2ffd07eece07b8e3f2bbf6d2c99d8df856339ac19",
    },
    File {
        model: "sensevoice-small",
        mirror_id: "sensevoice-small-configuration.json",
        local: "configuration.json",
        bytes: 396,
        sha256: "02810a7f8e9e8aee10370a265f7e799728ce25b4c00cdbf4602b303ee395a38e",
    },
    File {
        model: "sensevoice-small",
        mirror_id: "sensevoice-small-am.mvn",
        local: "am.mvn",
        bytes: 11_203,
        sha256: "29b3c740a2c0cfc6b308126d31d7f265fa2be74f3bb095cd2f143ea970896ae5",
    },
    File {
        model: "sensevoice-small",
        mirror_id: "sensevoice-small-tokens.json",
        local: "tokens.json",
        bytes: 352_064,
        sha256: "a2594fc1474e78973149cba8cd1f603ebed8c39c7decb470631f66e70ce58e97",
    },
    File {
        model: "sensevoice-small",
        mirror_id: "sensevoice-small-tokens.model",
        local: "chn_jpn_yue_eng_ko_spectok.bpe.model",
        bytes: 377_341,
        sha256: "aa87f86064c3730d799ddf7af3c04659151102cba548bce325cf06ba4da4e6a8",
    },
    File {
        model: "fa-zh",
        mirror_id: "fa-zh-model.onnx",
        local: "model.onnx",
        bytes: 157_819_387,
        sha256: "78b0a8c74092d71410d25b5a9589a15d68104730b2015174a0435a3d055bf784",
    },
    File {
        model: "fa-zh",
        mirror_id: "fa-zh-config.yaml",
        local: "config.yaml",
        bytes: 2_455,
        sha256: "bf673207f2a2e2263403d64adec49666166c047dc74bc03153b0e7882f8d09b4",
    },
    File {
        model: "fa-zh",
        mirror_id: "fa-zh-configuration.json",
        local: "configuration.json",
        bytes: 448,
        sha256: "fbb37220a629e1eb5468c8486fcd5f5650bc0817b28551530e5485db41662c73",
    },
    File {
        model: "fa-zh",
        mirror_id: "fa-zh-am.mvn",
        local: "am.mvn",
        bytes: 11_203,
        sha256: "29b3c740a2c0cfc6b308126d31d7f265fa2be74f3bb095cd2f143ea970896ae5",
    },
    File {
        model: "fa-zh",
        mirror_id: "fa-zh-tokens.json",
        local: "tokens.json",
        bytes: 93_676,
        sha256: "2b20c2b12572d682afff84ce1c8d560f67b8b32a4c1f21567411d141ed352127",
    },
    File {
        model: "fa-zh",
        mirror_id: "fa-zh-seg-dict",
        local: "seg_dict",
        bytes: 8_287_834,
        sha256: "59a2ef803a3f1648ad03a2e1480db1c1ee0c0d7dc4ef4dbd16cea33944329022",
    },
];

/// One model as it is installed: where it lives, and what of it is there.
#[derive(Clone, Debug)]
pub struct Bundle {
    root: PathBuf,
}

impl Bundle {
    /// The models installed under `root`, or the first one that is not.
    ///
    /// `root` is the model directory the host hands out - `concat-host`'s
    /// `AppDirs` decides which one that is - and each model has a directory
    /// of its own under it, so the inference code sees the layout the A/B
    /// experiment tested.
    pub fn open(root: &Path) -> Result<Self, Fail> {
        for model in MODELS {
            let dir = root.join(model);
            let missing: Vec<String> = FILES
                .iter()
                .filter(|file| file.model == model && !dir.join(file.local).is_file())
                .map(|file| file.local.to_string())
                .collect();
            if !missing.is_empty() {
                return Err(Fail::Missing {
                    model,
                    dir,
                    files: missing,
                });
            }
        }
        Ok(Self {
            root: root.to_path_buf(),
        })
    }

    /// Where the models are installed.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Where one model's files are.
    pub fn dir(&self, model: &str) -> PathBuf {
        self.root.join(model)
    }

    /// Where one installed file is.
    pub fn path(&self, file: &File) -> PathBuf {
        self.dir(file.model).join(file.local)
    }

    /// Hash all twelve files against the table, and name any that is not the
    /// file the mirror carries.
    ///
    /// `models/mirror-report.md` records the same digests, so a run that
    /// passes here is reading the bytes the A/B experiment measured. It reads
    /// 1.1 GB, which takes a couple of seconds: worth doing once before a run
    /// that will be compared against a recorded answer, not on every open.
    ///
    /// A wrong file is [`Fail::Missing`] with the file named, the same as an
    /// absent one: from the caller's side the model is not installed, and the
    /// cure is the same download.
    pub fn verify(&self) -> Result<(), Fail> {
        for model in MODELS {
            let dir = self.dir(model);
            let mut wrong: Vec<String> = Vec::new();
            for file in FILES.iter().filter(|file| file.model == model) {
                let path = dir.join(file.local);
                match sha256::hex_of_file(&path) {
                    Ok((digest, bytes)) if digest == file.sha256 && bytes == file.bytes => {}
                    Ok((digest, bytes)) => wrong.push(format!(
                        "{} ({} bytes, sha256 {digest}; the table says {} bytes, sha256 {})",
                        file.local, bytes, file.bytes, file.sha256
                    )),
                    Err(error) => wrong.push(format!("{} ({error})", file.local)),
                }
            }
            if !wrong.is_empty() {
                return Err(Fail::Missing {
                    model,
                    dir,
                    files: wrong,
                });
            }
        }
        Ok(())
    }
}

/// The files of one model.
pub fn files_of(model: &str) -> impl Iterator<Item = &'static File> + '_ {
    FILES.iter().filter(move |file| file.model == model)
}
