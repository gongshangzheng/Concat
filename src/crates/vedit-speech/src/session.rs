// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The two graphs, opened and run: what turns a clip's 16 kHz samples into
//! [`Heard`] and then into a [`Transcript`].
//!
//! This is the part the rest of the crate was waiting for. [`crate::sensevoice`]
//! reads what a decoder said; [`crate::transcript`] fuses its text with an
//! aligner's times; [`crate::frontend`] makes the features. [`Models`] is the
//! seam between them and ONNX Runtime: it opens both graphs through
//! [`concat_infer`] - which keeps a session open after the first run, sizes the
//! threads to the machine and takes the platform's accelerator ahead of the
//! CPU - runs them the way `models/manifest.toml`'s rows and `docs/model-mirror.md`
//! describe, and hands the answers to the three modules above.
//!
//! ## What each graph is fed, and what comes back
//!
//! **`sensevoice-small/model.onnx`** (the sherpa-onnx export of
//! SenseVoiceSmall). Inputs, by name:
//!
//! | name | shape | what |
//! | --- | --- | --- |
//! | `x` | `[1, rows, 560]` | [`crate::frontend`]'s spliced, shifted features |
//! | `x_length` | `[1]` int32 | `rows` |
//! | `language` | `[1]` int32 | the language query: 3 is `zh`, from the graph's `lang_zh` metadata |
//! | `text_norm` | `[1]` int32 | 14 is inverse text normalisation on, from `with_itn` |
//!
//! and one output, `logits`: `[1, rows, 25055]` raw CTC logits. Everything
//! after that is [`crate::ctc`]: the greedy reading gives the tagged text, the
//! forced alignment gives each token its span, and [`Raw::decode`] takes the
//! tags off.
//!
//! **`fa-zh/model.onnx`** (this repository's own export; see
//! `models/export-fa-zh-onnx.py`). Inputs:
//!
//! | name | shape | what |
//! | --- | --- | --- |
//! | `speech` | `[1, rows, 560]` | the same features, from `fa-zh/am.mvn` |
//! | `speech_lengths` | `[1]` int32 | `rows` |
//! | `token_num` | `[1]` int32 | the characters to align, plus one |
//!
//! and outputs `us_alphas` and `us_peaks`, each `[1, 3 * rows]`. The graph
//! stops there on purpose: the CIF peaks become character times in
//! [`crate::aligner`], outside the graph, the way FunASR does it, because that
//! step has backtracking in time and a fixed graph cannot carry it.
//!
//! ## Times
//!
//! Everything here is in milliseconds from the start of the clip, as both
//! graphs report them - SenseVoice on 60 ms frames, Fa-zh on 20 ms upsampled
//! ones. Moving them onto the document's timeline is the caller's job.
//!
//! ## Determinism
//!
//! Both graphs run on the CPU here, deliberately. The A/B experiment and
//! `models/verify-chinese-onnx.py` both pinned one thread, because two ONNX
//! Runtime runs with different reduction orders differ by about 1e-4 of a
//! logit - the same order as the 0.08 that decides `在` against `再` on this
//! clip. [`Options::cpu`] with `None` means "as many threads as
//! [`concat_infer::threads`] allows"; a run that has to match a recorded
//! answer number for number should be given one.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use concat_infer::ort::Error as OrtError;
use concat_infer::ort::value::{Tensor, TensorRef};
use concat_infer::{Model, Options, Shared};

use crate::Fail;
use crate::aligner;
use crate::bundle::{self, Bundle, FILES};
use crate::ctc;
use crate::frontend::{FrontEnd, Mvn, RATE};
use crate::sensevoice::{Heard, Raw};
use crate::transcript::{Aligned, Transcript};

/// The language query `zh` in SenseVoice's vocabulary, used when the graph
/// carries no metadata to read it from.
pub const LANG_ZH: i32 = 3;

/// The query for inverse text normalisation on (`<|withitn|>`), used when the
/// graph carries no metadata to read it from.
pub const WITH_ITN: i32 = 14;

/// How a model's threads are set: the CPU, as many threads as the machine
/// offers, and never the accelerator.
///
/// The GPU providers reorder float additions, and this chain's answers are
/// compared against recorded runs number for number. `concat_infer` still
/// falls back to the CPU and logs it if the runtime here cannot register the
/// provider at all, so nothing is lost by asking only for the CPU.
const OPTIONS: Options = Options {
    accelerate: false,
    threads: None,
};

/// One open graph, and where it came from - so an error can name the file.
struct Graph {
    model: Shared,
    path: PathBuf,
    what: &'static str,
}

impl Graph {
    fn open(path: &Path, what: &'static str, loading: &mut dyn FnMut()) -> Result<Self, Fail> {
        let mut told = false;
        let mut once = || {
            if !told {
                told = true;
                loading();
            }
        };
        let model =
            concat_infer::cached(path, OPTIONS, &mut once).map_err(|why| Fail::Session {
                model: what,
                why: format!("{}: {why}", path.display()),
            })?;
        Ok(Self {
            model,
            path: path.to_path_buf(),
            what,
        })
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Model>, Fail> {
        self.model.lock().map_err(|_| Fail::Session {
            model: self.what,
            why: format!("the session for {} is poisoned", self.path.display()),
        })
    }
}

/// Both graphs, their front ends, and the tables they read.
///
/// Built from an opened [`Bundle`] - which is what proves the twelve files are
/// where they belong before anything tries to read 1.1 GB of them.
pub struct Models {
    sensevoice: Graph,
    aligner: Option<Graph>,
    /// SenseVoice's front end: 7/6 splice, its own `am.mvn`.
    heard_front: FrontEnd,
    /// Fa-zh's front end, when the aligner is open.
    aligned_front: Option<FrontEnd>,
    /// `sensevoice-small/tokens.json`, id to token.
    vocab: Vec<String>,
    /// `fa-zh/seg_dict`, the word list its tokenizer splits on.
    segments: HashMap<String, String>,
    /// The language query the graph's metadata names, or [`LANG_ZH`].
    language: i32,
    /// The normalisation query, or [`WITH_ITN`].
    normalisation: i32,
}

impl Models {
    /// Opens both models under `bundle`'s root, or the first that will not
    /// open. `loading` is called once, when the first graph is really being
    /// read - which takes seconds, and is the one wait a progress bar wants
    /// to say something about.
    pub fn open(bundle: &Bundle, loading: &mut dyn FnMut()) -> Result<Self, Fail> {
        let mut models = Self::hear_only(bundle, loading)?;
        let dir = bundle.dir(bundle::ALIGNER);
        let graph = Graph::open(&dir.join("model.onnx"), bundle::ALIGNER, loading)?;
        let (lfr_m, lfr_n) = splice(&dir.join("config.yaml"))?;
        let front = FrontEnd::from_config(Some(Mvn::read(&dir.join("am.mvn"))?), lfr_m, lfr_n);
        models.aligned_front = Some(front);
        models.segments = read_segments(&dir.join("seg_dict"))?;
        models.aligner = Some(graph);
        Ok(models)
    }

    /// Opens SenseVoice alone: what a machine with one model can offer. The
    /// transcript is then [`Transcript::coarse`], and its times are the
    /// decoder's own - coarse enough that
    /// [`crate::transcript::Deviation::within`] refuses them.
    pub fn hear_only(bundle: &Bundle, loading: &mut dyn FnMut()) -> Result<Self, Fail> {
        let dir = bundle.dir(bundle::SENSEVOICE);
        let graph = Graph::open(&dir.join("model.onnx"), bundle::SENSEVOICE, loading)?;
        let (lfr_m, lfr_n) = splice(&dir.join("config.yaml"))?;
        let front = FrontEnd::from_config(Some(Mvn::read(&dir.join("am.mvn"))?), lfr_m, lfr_n);
        let vocab = read_tokens(&dir.join("tokens.json"))?;
        let (language, normalisation) = queries(&graph)?;
        Ok(Self {
            sensevoice: graph,
            aligner: None,
            heard_front: front,
            aligned_front: None,
            vocab,
            segments: HashMap::new(),
            language,
            normalisation,
        })
    }

    /// Whether a transcript from here gets character-accurate times. False
    /// means [`Transcript::coarse`], whose deviation is a fifth of a second
    /// at the mean - usable for a sentence, not for a cut.
    pub fn aligns(&self) -> bool {
        self.aligner.is_some()
    }

    /// What was said, with the decoder's own coarse times.
    pub fn hear(&self, pcm: &[f32]) -> Result<Heard, Fail> {
        let raw = self.raw(pcm)?;
        raw.decode()
    }

    /// The decoder's answer before the tags are read: the tagged line, the
    /// tokens, and the spans the forced alignment gave them.
    pub fn raw(&self, pcm: &[f32]) -> Result<Raw, Fail> {
        let (features, rows) = self.heard_front.features(pcm);
        if rows == 0 {
            return Err(Fail::NoFrames { samples: pcm.len() });
        }
        let (logits, emitted) = self.run_sensevoice(&features, rows)?;
        let vocab = self.vocab.len();
        let ids = ctc::greedy(&logits, emitted, vocab);
        let text: String = ids
            .iter()
            .filter_map(|id| self.vocab.get(*id).map(String::as_str))
            .collect::<String>();

        // The tags the model put in front of the words are decoded on the
        // first four frames, which the reference then skips: the alignment
        // covers `emitted - 4`, and the tokens it is given are the ones after
        // the tags.
        let tagged = leading_tags(&ids, &self.vocab);
        let targets: Vec<usize> = ids[tagged..].to_vec();
        let mut wanted: Vec<usize> = Vec::with_capacity(targets.len() + 1);
        wanted.push(ctc::BLANK);
        for id in &targets {
            if !wanted.contains(id) {
                wanted.push(*id);
            }
        }
        let blank_column = wanted.iter().position(|id| *id == ctc::BLANK).unwrap_or(0);
        let frames = emitted.saturating_sub(4);
        if frames == 0 || targets.is_empty() {
            return Ok(Raw {
                text,
                words: Vec::new(),
                timestamp: Vec::new(),
            });
        }
        let mut scores = Vec::with_capacity(frames * wanted.len());
        for frame in 4..emitted {
            let row = &logits[frame * vocab..(frame + 1) * vocab];
            let (scores_of_frame, _) = ctc::log_prob_of(row, &wanted);
            scores.extend_from_slice(&scores_of_frame);
        }
        let target_columns: Vec<usize> = targets
            .iter()
            .map(|id| wanted.iter().position(|w| w == id).unwrap_or(0))
            .collect();
        let path = ctc::forced_align(&scores, frames, wanted.len(), blank_column, &target_columns);
        // The path holds columns of `wanted`, so the spans are read back
        // through it and named by the ids those columns hold.
        let spans = ctc::spans(&path, &wanted, blank_column, &target_columns);

        // `model.py`'s own reading of a span: 60 ms a frame, the spike's
        // middle taken off (`- 30`), and the last frame capped at the
        // emission's own length.
        let rate = 60.0;
        let last = frames as f64 * rate - 30.0;
        let mut words = Vec::with_capacity(spans.len());
        let mut timestamp = Vec::with_capacity(spans.len());
        for span in &spans {
            let Some(token) = self.vocab.get(span.id) else {
                continue;
            };
            let start = ((span.start as f64 * rate - 30.0) / 1000.0).max(0.0);
            let end = ((span.end as f64 * rate - 30.0) / 1000.0).min(last / 1000.0);
            let start = (start * 1000.0) as u32;
            let end = (end * 1000.0) as u32;
            words.push(token.clone());
            timestamp.push([start, end.max(start)]);
        }
        let (words, timestamp) = post(words, timestamp);
        // The alignment visited every state, or it did not: a token that never
        // appears on the path would put its neighbour's time on its characters.
        let aligned: usize = words
            .iter()
            .map(|word| word.chars().filter(|ch| ch.is_alphanumeric()).count())
            .sum();
        let spoken: usize = targets
            .iter()
            .filter_map(|id| self.vocab.get(*id))
            .map(|token| token.chars().filter(|ch| ch.is_alphanumeric()).count())
            .sum();
        if aligned != spoken {
            return Err(Fail::Unaligned {
                spoken,
                tokens: aligned,
            });
        }
        Ok(Raw {
            text,
            words,
            timestamp,
        })
    }

    /// The aligner's times for what was heard, one per spoken character.
    ///
    /// Fa-zh is given the characters the transcript has and returns a spike
    /// for each; [`aligner::timestamps`] turns those into the per-character
    /// boundaries.
    pub fn align(&self, heard: &Heard, pcm: &[f32]) -> Result<Vec<Aligned>, Fail> {
        let (Some(graph), Some(front)) = (&self.aligner, &self.aligned_front) else {
            return Err(Fail::NotInstalled {
                model: bundle::ALIGNER,
            });
        };
        let chars: Vec<char> = heard.spoken().collect();
        if chars.is_empty() {
            return Ok(Vec::new());
        }
        let text = chars
            .iter()
            .map(char::to_string)
            .collect::<Vec<String>>()
            .join(" ");
        let tokens = segment(&text, &self.segments);
        let token_num = tokens.len() + 1;
        if tokens.len() != chars.len() {
            return Err(Fail::Segmented {
                chars: chars.len(),
                tokens: tokens.len(),
            });
        }
        let (features, rows) = front.features(pcm);
        if rows == 0 {
            return Err(Fail::NoFrames { samples: pcm.len() });
        }
        let (alphas, peaks) = lock_run(graph, |session| {
            let fail = |error: OrtError| Fail::Session {
                model: bundle::ALIGNER,
                why: error.to_string(),
            };
            let outputs = session
                .run(concat_infer::ort::inputs![
                    "speech" => TensorRef::from_array_view(([1usize, rows, front.columns()], features.as_slice())).map_err(fail)?,
                    "speech_lengths" => Tensor::from_array(([1usize], vec![rows as i32])).map_err(fail)?,
                    "token_num" => Tensor::from_array(([1usize], vec![token_num as i32])).map_err(fail)?,
                ])
                .map_err(fail)?;
            let take = |name: &str| -> Result<Vec<f32>, Fail> {
                outputs
                    .get(name)
                    .ok_or_else(|| Fail::Session {
                        model: bundle::ALIGNER,
                        why: format!("the graph has no output named `{name}`"),
                    })?
                    .try_extract_tensor::<f32>()
                    .map_err(fail)
                    .map(|(_, data)| data.to_vec())
            };
            Ok((take("us_alphas")?, take("us_peaks")?))
        })?;
        aligner::timestamps(&alphas, &peaks, &chars, &tokens)
    }

    /// The whole chain: hear the clip, align it, fuse the two.
    ///
    /// Without an aligner this is [`Transcript::coarse`], and the times are
    /// the decoder's own; [`Self::aligns`] says which happened.
    pub fn transcript(&self, pcm: &[f32]) -> Result<Transcript, Fail> {
        let heard = self.hear(pcm)?;
        if self.aligner.is_none() {
            return Ok(Transcript::coarse(&heard));
        }
        let aligned = self.align(&heard, pcm)?;
        Transcript::fuse(&heard, &aligned)
    }

    /// The rate both models hear at. A clip at another rate is the caller's
    /// to resample.
    pub fn rate(&self) -> usize {
        RATE
    }

    /// What both graphs say their inputs and outputs are, as `ort` reads them
    /// out of the model: `(inputs, outputs)` per model, each a name.
    ///
    /// This is what a run report quotes when it says which graph was fed what,
    /// and what a mismatch is read against: the names [`Self::raw`] and
    /// [`Self::align`] feed are the ones in this crate's documentation, and a
    /// graph that disagrees says so here rather than in a run's error.
    pub fn describe(&self) -> Result<Vec<(&'static str, Vec<String>, Vec<String>)>, Fail> {
        let mut out = Vec::new();
        for graph in std::iter::once(&self.sensevoice).chain(self.aligner.as_ref()) {
            let model = graph.lock()?;
            let session = model.session();
            out.push((
                graph.what,
                session
                    .inputs()
                    .iter()
                    .map(|i| i.name().to_owned())
                    .collect(),
                session
                    .outputs()
                    .iter()
                    .map(|o| o.name().to_owned())
                    .collect(),
            ));
        }
        Ok(out)
    }

    fn run_sensevoice(&self, features: &[f32], rows: usize) -> Result<(Vec<f32>, usize), Fail> {
        let graph = &self.sensevoice;
        let columns = self.heard_front.columns();
        let (language, normalisation) = (self.language, self.normalisation);
        lock_run(graph, |session| {
            let fail = |error: OrtError| Fail::Session {
                model: bundle::SENSEVOICE,
                why: error.to_string(),
            };
            let outputs = session
                .run(concat_infer::ort::inputs![
                    "x" => TensorRef::from_array_view(([1usize, rows, columns], features)).map_err(fail)?,
                    "x_length" => Tensor::from_array(([1usize], vec![rows as i32])).map_err(fail)?,
                    "language" => Tensor::from_array(([1usize], vec![language])).map_err(fail)?,
                    "text_norm" => Tensor::from_array(([1usize], vec![normalisation])).map_err(fail)?,
                ])
                .map_err(fail)?;
            let (shape, data) = outputs
                .get("logits")
                .ok_or_else(|| Fail::Session {
                    model: bundle::SENSEVOICE,
                    why: "the graph has no output named `logits`".to_owned(),
                })?
                .try_extract_tensor::<f32>()
                .map_err(fail)?;
            // The graph emits four more frames than it was given rows: the
            // four query frames the language and tag tokens ride on come
            // back with the transcript's own, which is why the emission and
            // not `rows` is the frame count everything downstream uses.
            let emitted = match shape.len() {
                3 => shape[1].max(0) as usize,
                _ => {
                    return Err(Fail::Session {
                        model: bundle::SENSEVOICE,
                        why: format!("the logits came back shaped {shape:?}"),
                    });
                }
            };
            Ok((data.to_vec(), emitted))
        })
    }
}

/// Runs `work` on a graph, in the shape [`concat_infer::Model::run`] wants.
fn lock_run<T>(
    graph: &Graph,
    work: impl FnMut(&mut concat_infer::ort::session::Session) -> Result<T, Fail>,
) -> Result<T, Fail> {
    let mut model = graph.lock()?;
    let mut work = work;
    model
        .run(|session| work(session).map_err(|fail| fail.to_string()))
        .map_err(|why| Fail::Session {
            model: graph.what,
            why,
        })
}

/// How many tokens at the front of `ids` are the model's tags.
fn leading_tags(ids: &[usize], vocab: &[String]) -> usize {
    ids.iter()
        .take_while(|id| {
            vocab
                .get(**id)
                .is_some_and(|token| token.starts_with("<|") && token.ends_with("|>"))
        })
        .count()
}

/// `post` in `funasr/models/sense_voice/model.py`: drop the word-start
/// markers, and join a run of Latin letters into one word - Chinese
/// punctuation and characters each stand alone.
fn post(words: Vec<String>, timestamp: Vec<[u32; 2]>) -> (Vec<String>, Vec<[u32; 2]>) {
    const WORD_START: char = '\u{2581}';
    let mut out_words: Vec<String> = Vec::with_capacity(words.len());
    let mut out_times: Vec<[u32; 2]> = Vec::with_capacity(timestamp.len());
    let mut previous: Option<String> = None;
    for (index, (word, times)) in words.into_iter().zip(timestamp).enumerate() {
        // A bare marker is the tokenizer's word break, not text.
        if word == WORD_START.to_string() {
            previous = None;
            continue;
        }
        let stripped = if index == 0 || word.starts_with(WORD_START) {
            word.trim_start_matches(WORD_START).to_owned()
        } else {
            word.clone()
        };
        if index > 0
            && !word.starts_with(WORD_START)
            && previous.as_deref().is_some_and(latin)
            && latin(&word)
        {
            // A run of Latin letters is one word: its span runs to the end of
            // the letter that was just heard.
            let joined = format!("{}{word}", previous.as_deref().unwrap_or_default());
            if let Some(last) = out_times.last_mut() {
                last[1] = times[1];
            }
            if let Some(last) = out_words.last_mut() {
                *last = joined.clone();
            }
            previous = Some(joined);
            continue;
        }
        out_words.push(stripped);
        out_times.push(times);
        previous = Some(word.trim_start_matches(WORD_START).to_owned());
    }
    (out_words, out_times)
}

/// Whether every character is a Latin letter, `str.isalpha() and
/// str.isascii()` for the joining rule above.
fn latin(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|ch| ch.is_ascii_alphabetic())
}

/// `config.yaml`'s `lfr_m` and `lfr_n`, defaulting to 7 and 6 - the values
/// both models carry.
fn splice(path: &Path) -> Result<(usize, usize), Fail> {
    let text = std::fs::read_to_string(path).map_err(|error| Fail::Config {
        path: path.to_path_buf(),
        why: error.to_string(),
    })?;
    let read = |key: &str| -> Option<usize> {
        text.lines()
            .map(str::trim)
            .find(|line| line.starts_with(key))
            .and_then(|line| line.split_once(':'))
            .and_then(|(_, value)| value.trim().parse().ok())
    };
    Ok((read("lfr_m").unwrap_or(7), read("lfr_n").unwrap_or(6)))
}

/// A `tokens.json`: the vocabulary, id to token.
fn read_tokens(path: &Path) -> Result<Vec<String>, Fail> {
    let text = std::fs::read_to_string(path).map_err(|error| Fail::Config {
        path: path.to_path_buf(),
        why: error.to_string(),
    })?;
    serde_json::from_str(&text).map_err(|error| Fail::Config {
        path: path.to_path_buf(),
        why: error.to_string(),
    })
}

/// `seg_dict`: a word and what it splits into, one per line.
fn read_segments(path: &Path) -> Result<HashMap<String, String>, Fail> {
    let text = std::fs::read_to_string(path).map_err(|error| Fail::Config {
        path: path.to_path_buf(),
        why: error.to_string(),
    })?;
    let mut out = HashMap::new();
    for line in text.lines() {
        let mut fields = line.split_whitespace();
        let Some(word) = fields.next() else { continue };
        out.insert(word.to_owned(), fields.collect::<Vec<&str>>().join(" "));
    }
    Ok(out)
}

/// `seg_tokenize` from `funasr/tokenizer/char_tokenizer.py`: every word the
/// dictionary knows is replaced by what it splits into, and a character it
/// does not know is `<unk>`.
fn segment(text: &str, segments: &HashMap<String, String>) -> Vec<String> {
    let mut out = Vec::new();
    for word in text.split_whitespace() {
        let word = word.to_lowercase();
        if let Some(split) = segments.get(&word) {
            out.extend(split.split_whitespace().map(str::to_owned));
        } else if word
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ('\u{4e00}'..='\u{9fa5}').contains(&ch))
        {
            for ch in word.chars() {
                let one = ch.to_string();
                match segments.get(&one) {
                    Some(split) => out.extend(split.split_whitespace().map(str::to_owned)),
                    None => out.push("<unk>".to_owned()),
                }
            }
        } else {
            out.push("<unk>".to_owned());
        }
    }
    out
}

/// The language and `text_norm` queries, from the graph's own metadata - the
/// values `docs/model-mirror.md` records the export carrying - with the
/// documented constants when it carries none.
fn queries(graph: &Graph) -> Result<(i32, i32), Fail> {
    let model = graph.lock()?;
    let metadata = model.session().metadata().map_err(|why| Fail::Session {
        model: graph.what,
        why: why.to_string(),
    })?;
    let read = |key: &str, fallback: i32| {
        metadata
            .custom(key)
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(fallback)
    };
    Ok((read("lang_zh", LANG_ZH), read("with_itn", WITH_ITN)))
}

/// The weights files this chain reads, for a caller that wants to say how big
/// the install is.
pub fn weights() -> impl Iterator<Item = &'static bundle::File> {
    FILES.iter().filter(|file| file.local == "model.onnx")
}
