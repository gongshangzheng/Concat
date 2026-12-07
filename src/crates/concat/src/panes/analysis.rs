// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The read-aloud analysis panel: a clip's sound read in, transcribed, and
//! the gaps a spoken piece can be cut on, listed in the window.
//!
//! One run is three stages, and the panel shows which one it is in: the
//! clip's window is decoded to 16 kHz mono ([`Step::Decoding`], whose
//! fraction is measured from the samples that came back, not guessed), the
//! two graphs of `vedit-speech` are opened and run over the sound
//! ([`Step::Loading`], one report per model, and [`Step::Transcribing`]),
//! and the candidates are found ([`Step::Finding`], arithmetic over the
//! transcript and an energy envelope measured from the same samples).
//!
//! **A run writes nothing.** The sound, the transcript and the candidates
//! live in the worker's memory until they are handed back, so there is no
//! temporary file to leave behind, and stopping a run leaves nothing but a
//! log line: no half-written list, no thread left polling. A stop is a flag
//! the worker reads between chunks of sound and between stages. The one
//! stretch that cannot be interrupted is a graph's own call - ONNX Runtime
//! runs it to the end - so a stop asked for during [`Step::Transcribing`]
//! is honoured when that call returns, and its answer is dropped here.
//!
//! A failure is reported in the words of what failed: a model that is not
//! installed arrives as [`vedit_speech::Fail::Missing`]'s own text, naming
//! the model, the folder and the files that are not there, and the panel
//! keeps it above the button that runs it again - so putting the models
//! back and pressing Retry is the whole repair. Nothing about a run is
//! remembered across a restart: the panel's state is what the last run in
//! this project left.
//!
//! The models are looked for where the downloader of this fork puts them -
//! `<app data>/chinese-speech-models/` - unless `CONCAT_SPEECH_MODELS`
//! names a folder, which is how a machine that keeps them elsewhere (a
//! mirror on another volume) says so without a copy.
//!
//! # The cut
//!
//! A candidate that is ticked is one to cut; the button beside the list
//! reads those ticks as a [`vedit_editorial::Selection::Candidates`] and hands
//! the plan to the document as **one** [`Command::Batch`] - the same road the
//! captions sheet's own edits take, so a cut is one step of undo and one
//! undo puts the timeline back as it was, byte for byte.
//!
//! The plan needs the **transcript** the candidates were counted against and
//! the candidates themselves, and the panel keeps both beside the list it
//! shows: they are left by a run that finished and dropped when the next run
//! starts, by the same rule as the list, so the three can never be of
//! different runs. A transcript of a long take is a few thousand characters
//! and a run finds a handful of candidates - nothing next to the sound the
//! run had in memory while it ran - and holding them is what makes the tick
//! and the button mean the same candidate the list says.
//!
//! A cut writes nothing on a refusal. A linked timeline, or a stretch the
//! lanes do not cover, is [`vedit_editorial::plan`]'s own refusal, said in its
//! own sentence behind a line of the interface's words: the panel does not
//! turn the linkage off for the person, because that would be a second edit
//! and the point of this button is one. Nothing is applied until the plan is
//! whole, so the document never holds half a cut.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use concat_doc::commands::Command;
use concat_doc::model::{ItemId, LaneId, SequenceId};
use concat_media::samples::{AudioDecoder, AudioOptions, SampleFormat};
use vedit_editorial::Snapshot;
use vedit_speech::candidates as gaps;
use vedit_speech::{Bundle, Kind, Limits, Span, Transcript};

use crate::doc_view;
use crate::host::{on_ui_in_project, spawn_long_in_project};
use crate::i18n::{t, tf};
use crate::panes::Msg;
use crate::studio::Studio;
use crate::ui::{AnalysisData, AnalysisRowData};

/// The rate the transcription's two models were trained at, and so the rate
/// their sound is decoded to. The envelope is measured at the same rate:
/// its windows are times, not samples, so where the sound came from does
/// not change what it finds.
const RATE: u32 = 16_000;

/// The folder the two models are installed under when the environment says
/// nothing: `<app data>/chinese-speech-models/`, with a folder per model,
/// which is the layout [`Bundle::open`] expects.
const MODELS_FOLDER: &str = "chinese-speech-models";

/// The variable that names the folder the models are in instead.
const MODELS_VAR: &str = "CONCAT_SPEECH_MODELS";

/// Everything that can happen to the panel and its run.
#[derive(Debug)]
pub enum AnalysisMsg {
    /// The tray's button: open the panel, or put it away when it is up.
    Toggle,
    /// The card's close button. A run under way goes on, as a sheet's does.
    Close,
    /// A clip from the panel's list, by its place in it.
    Source(i32),
    /// Run the analysis, or run it again after it failed.
    Run,
    /// Stop the run under way.
    Cancel,
    /// The worker's own progress, and the run it belongs to.
    Step(u32, Step),
    /// The worker is done: what it found, or why there is nothing.
    Finished(Box<Ended>),
    /// A candidate clicked: the playhead goes to its suggested in-point.
    Row(usize),
    /// A candidate ticked, or unticked: one to cut, or no longer one.
    Pick(i32),
    /// Cut the ticked candidates, as one step.
    Cut,
}

/// One thing a run is doing, as it reports.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// The clip's window is being decoded; `done` of it, 0 to 1.
    Decoding { done: f32 },
    /// The `which`th of `of` graphs is being opened.
    Loading { which: u32, of: u32 },
    /// The graphs are running over the sound.
    Transcribing,
    /// The gaps are being found: arithmetic, over in a moment.
    Finding,
}

/// Why a run ended without candidates.
#[derive(Debug)]
pub enum Stop {
    /// It was stopped, and everything it had made is dropped.
    Cancelled,
    /// It failed: what failed, in that failure's own words.
    Failed(String),
}

/// What a finished run found.
#[derive(Debug)]
pub struct Outcome {
    candidates: Vec<gaps::Candidate>,
    /// The words the candidates were found in: what a cut counts its picks
    /// into, and what says where on the clip's clock each one is.
    transcript: Transcript,
    chars: usize,
    sentences: usize,
}

/// A finished run on its way back to the window.
#[derive(Debug)]
pub struct Ended {
    /// The run this answers; one the panel has moved on from is dropped.
    token: u32,
    /// What it found, or why it did not.
    result: Result<Outcome, Stop>,
}

/// One candidate, as the panel lists it.
struct Row {
    /// What it is, in the words of the interface.
    kind: String,
    /// Its stretch of the clip, from the window's start.
    source: String,
    /// Where to cut for it.
    suggested: String,
    /// Its sentence, and the level of a breath.
    detail: String,
    /// Where on the timeline the suggested in-point is, in seconds.
    at: f64,
}

/// What a finished run leaves for the cut: the transcript the candidates were
/// counted against, and the candidates the list's ticks index into.
struct Heard {
    transcript: Transcript,
    candidates: Vec<gaps::Candidate>,
}

/// A clip the panel can analyse: one with sound, on the timeline.
struct Source {
    /// The item's id, as the panel holds it.
    id: String,
    /// Its file and where it starts, for the list.
    label: String,
}

/// How far the bar surely is, and where the step under way will leave it.
///
/// The numbers are the shape `Progress` in `primitives/modal.slint` draws
/// from: the fill moves from `floor` toward `ceiling` over `step` seconds
/// and never reaches the ceiling before the run says it has. The decoding
/// stage's fraction is the one number here that is measured rather than
/// estimated, which is why it is the one that moves `floor` directly.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Bar {
    floor: f32,
    ceiling: f32,
    step: f32,
}

/// Where each stage sits on the bar, from and to: the decode takes the
/// first third, opening the two graphs a fifth, the run itself most of the
/// rest, and finding the gaps the tail. The shares are the panel's own
/// guess at how a run divides its time; every one of them is replaced by
/// what the run actually reports as soon as it reports.
const DECODE: (f32, f32) = (0.0, 0.34);
const LOADING: (f32, f32) = (0.34, 0.54);
const TRANSCRIBING: (f32, f32) = (0.54, 0.98);
const FINDING: (f32, f32) = (0.98, 1.0);

/// How long a stage that cannot report its own progress is expected to
/// take, in seconds: the first is what `seconds` of sound costs to decode
/// (a few dozen milliseconds, with room), the second what opening the two
/// graphs cost on the A/B machine (2.1 s), and the third is a guess at
/// SenseVoice plus Fa-zh over the window, which the bar's own creep makes
/// slow down rather than overshoot.
fn expected(stage: Step, seconds: f64) -> f32 {
    match stage {
        Step::Decoding { .. } => (seconds / 20.0) as f32 + 0.2,
        Step::Loading { .. } => 2.5,
        Step::Transcribing => (seconds * 0.5) as f32 + 1.0,
        Step::Finding => 0.2,
    }
}

impl Bar {
    /// The bar enters `stage`, whose sound is `seconds` long.
    fn enter(&mut self, stage: Step, seconds: f64) {
        let (from, to) = match stage {
            Step::Decoding { .. } => DECODE,
            Step::Loading { .. } => LOADING,
            Step::Transcribing => TRANSCRIBING,
            Step::Finding => FINDING,
        };
        self.floor = self.floor.max(from);
        self.ceiling = to.max(self.floor);
        self.step = expected(stage, seconds);
    }

    /// The decoding stage's own fraction: the only report here that is a
    /// measurement rather than an estimate.
    fn decoded(&mut self, done: f32) {
        let (from, to) = DECODE;
        let done = done.clamp(0.0, 1.0);
        self.floor = self.floor.max(from + done * (to - from));
        self.ceiling = self.ceiling.max(to);
    }

    /// The run is over: the bar is full and stays there.
    fn done(&mut self) {
        self.floor = 1.0;
        self.ceiling = 1.0;
        self.step = 0.0;
    }
}

/// The run under way.
struct Running {
    token: u32,
    /// The stop flag the worker polls.
    cancel: Arc<AtomicBool>,
    /// How long the clip's window is: what the bar's estimates are sized by.
    seconds: f64,
    /// Where the run is.
    step: Step,
}

/// The panel, the clip it is on and the run it has.
#[derive(Default)]
pub struct AnalysisPane {
    open: bool,
    /// The clip the panel analyses: one with sound, chosen from the list.
    /// Kept while the panel is closed, so reopening returns to it.
    clip: Option<String>,
    running: Option<Running>,
    /// Counts runs, so an answer to one the panel has moved on from - a
    /// stopped run, another clip chosen, another project opened - is
    /// dropped rather than shown.
    token: u32,
    bar: Bar,
    /// Why the last run failed, in the words of what failed.
    message: String,
    /// What the last run did, in the panel's own words: what it found,
    /// that it found nothing, or that it was stopped.
    note: String,
    /// The candidates of the last finished run. Emptied when a run starts,
    /// so a list on screen always belongs to the run being shown.
    found: Vec<Row>,
    /// The transcript and the candidates the list was made from, kept by the
    /// same rule and emptied with it: a cut counts its picks into these, and
    /// they have to be the run the list is showing.
    heard: Option<Heard>,
    /// The rows of the list that are ticked for the cut, by their place in
    /// it. Emptied with the list, since a tick is about a candidate.
    picked: Vec<usize>,
}

impl AnalysisPane {
    /// Whether the panel is up, for the tray button that opens and closes it.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Applies one message.
    pub fn update(&mut self, msg: AnalysisMsg, studio: &mut Studio) {
        match msg {
            AnalysisMsg::Toggle => {
                if self.open {
                    self.close();
                } else {
                    self.open(studio);
                }
            }
            AnalysisMsg::Close => self.close(),
            AnalysisMsg::Source(index) => {
                let Some(source) = usize::try_from(index)
                    .ok()
                    .and_then(|index| self.sources(studio).into_iter().nth(index))
                else {
                    return;
                };
                // A run of another clip's is stopped: its candidates would
                // land under this clip's name.
                let of_another = self
                    .clip
                    .as_deref()
                    .is_some_and(|clip| clip != source.id && self.running.is_some());
                if of_another {
                    self.stop();
                }
                self.clip = Some(source.id);
                self.forget();
                self.message.clear();
                self.note.clear();
                self.bar = Bar::default();
                log::info!("analysis: {}", source.label);
            }
            AnalysisMsg::Run => self.run(studio),
            AnalysisMsg::Cancel => self.stop(),
            AnalysisMsg::Step(token, step) => {
                if !self.arrived(token, step) {
                    return;
                }
                if let Some(run) = self.running.as_mut() {
                    run.step = step;
                }
            }
            AnalysisMsg::Finished(ended) => {
                let ended = *ended;
                if !self.accept(ended.token) {
                    // A run that was stopped, or one whose project closed:
                    // whatever it made is dropped here and nowhere else.
                    log::debug!(
                        "analysis: dropped the answer of run {}; the panel has moved on",
                        ended.token
                    );
                    return;
                }
                self.running = None;
                self.bar.done();
                match ended.result {
                    Ok(outcome) => {
                        let sentences = outcome.sentences;
                        let count = outcome.candidates.len();
                        self.found = self.rows_of(studio, &outcome.candidates);
                        // The transcript and the candidates are kept with the
                        // list, and go with it: a cut counts its ticks into
                        // the run the list on screen came from.
                        self.picked.clear();
                        self.heard = Some(Heard {
                            transcript: outcome.transcript,
                            candidates: outcome.candidates,
                        });
                        if count == 0 {
                            log::info!(
                                "analysis: found no gaps · {} characters, {sentences} sentence(s)",
                                outcome.chars
                            );
                            self.note = t("analysis.nothing");
                        } else {
                            log::info!(
                                "analysis: found {count} candidate(s) · {} characters, {sentences} sentence(s)",
                                outcome.chars
                            );
                            self.note = tf("analysis.found", &[&count, &sentences]);
                        }
                        self.message.clear();
                    }
                    Err(Stop::Cancelled) => {
                        log::info!("analysis: stopped; nothing was written");
                        self.note = t("analysis.stopped");
                    }
                    Err(Stop::Failed(why)) => {
                        log::error!("analysis: failed: {why}; nothing was written");
                        self.message = why;
                        self.note.clear();
                        self.forget();
                    }
                }
            }
            AnalysisMsg::Row(index) => {
                if let Some(row) = self.found.get(index) {
                    studio.seek(row.at as f32);
                    log::info!(
                        "analysis: playhead to {:.3} s · {} {} · {}",
                        row.at,
                        row.kind,
                        row.suggested,
                        row.detail
                    );
                }
            }
            AnalysisMsg::Pick(index) => {
                let Some(index) = usize::try_from(index)
                    .ok()
                    .filter(|index| *index < self.found.len())
                else {
                    return;
                };
                match self.picked.iter().position(|held| *held == index) {
                    Some(at) => {
                        self.picked.remove(at);
                    }
                    None => self.picked.push(index),
                }
                log::debug!(
                    "analysis: {} candidate(s) ticked for the cut",
                    self.picked.len()
                );
            }
            AnalysisMsg::Cut => self.cut(studio),
        }
    }

    /// What the panel shows.
    pub fn data(&self, studio: &Studio) -> AnalysisData {
        let sources = self.sources(studio);
        let labels: Vec<slint::SharedString> = sources
            .iter()
            .map(|source| source.label.as_str().into())
            .collect();
        let source = self.chosen(&sources);
        let running = self.running.as_ref();
        AnalysisData {
            open: self.open,
            sources: std::rc::Rc::new(slint::VecModel::from(labels)).into(),
            source: source.map_or(-1, |index| index as i32),
            running: running.is_some(),
            progress: self.bar.floor,
            ceiling: self.bar.ceiling,
            step: self.bar.step,
            stage: self.stage(running).into(),
            note: self.note.as_str().into(),
            message: self.message.as_str().into(),
            ready: source.is_some() && running.is_none(),
            picked: self.picked.len() as i32,
            cut_label: self.cut_label().into(),
        }
    }

    /// The words on the button that cuts the ticks: how many of them there
    /// are, once there are any.
    fn cut_label(&self) -> String {
        if self.picked.is_empty() {
            t("analysis.cut")
        } else {
            tf("analysis.cutPicked", &[&self.picked.len()])
        }
    }

    /// The candidates as the panel lists them.
    pub fn rows(&self) -> Vec<AnalysisRowData> {
        self.found
            .iter()
            .enumerate()
            .map(|(index, row)| AnalysisRowData {
                kind: row.kind.as_str().into(),
                source: row.source.as_str().into(),
                suggested: row.suggested.as_str().into(),
                detail: row.detail.as_str().into(),
                picked: self.picked.contains(&index),
            })
            .collect()
    }

    /// The clips the panel lists: the timeline's, in the order they play,
    /// with the ones that have no sound left out - a silent clip is not
    /// something to transcribe.
    fn sources(&self, studio: &Studio) -> Vec<Source> {
        let doc = studio.doc();
        let mut clips: Vec<(f64, String, Source)> = doc_view::items(doc)
            .into_iter()
            .filter(|(_, clip)| studio.clip_has_sound(clip))
            .map(|(id, clip)| {
                let name = doc_view::media_of(doc, clip)
                    .map_or(clip.name.as_str(), |media| media.name.as_str());
                let start = doc_view::secs(clip.start);
                let id = id.to_string();
                (
                    start,
                    id.clone(),
                    Source {
                        id,
                        label: label(name, start),
                    },
                )
            })
            .collect();
        clips.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        clips.into_iter().map(|(_, _, source)| source).collect()
    }

    /// The row of `sources` the panel is on: the clip it holds, or with
    /// none held yet the first one, so opening the panel is already one
    /// press from a run.
    fn chosen(&self, sources: &[Source]) -> Option<usize> {
        if let Some(clip) = self.clip.as_deref() {
            return sources.iter().position(|source| source.id == clip);
        }
        (!sources.is_empty()).then_some(0)
    }

    /// Puts down everything a run left: the list, the words it was found in
    /// and the ticks. The three go together, so a tick can never count a
    /// candidate the list is not showing.
    fn forget(&mut self) {
        self.found.clear();
        self.heard = None;
        self.picked.clear();
    }

    /// Whether an answer for `token` is the one the panel is waiting for.
    /// A stopped run leaves no run behind, so its answer has no claim.
    fn accept(&self, token: u32) -> bool {
        self.running.as_ref().map(|run| run.token) == Some(token)
    }

    /// The words for what the run is doing.
    fn stage(&self, running: Option<&Running>) -> String {
        let Some(step) = running.map(|run| run.step) else {
            return String::new();
        };
        match step {
            Step::Decoding { .. } => t("analysis.decoding"),
            Step::Loading { .. } => t("analysis.loading"),
            Step::Transcribing => t("analysis.transcribing"),
            Step::Finding => t("analysis.finding"),
        }
    }

    /// Takes one report from the run: where the bar goes, and what is said
    /// while the decode reports its own fraction. A report for a run the
    /// panel no longer has - stopped, another clip chosen - changes
    /// nothing, and false says so.
    fn arrived(&mut self, token: u32, step: Step) -> bool {
        let Some(seconds) = self
            .running
            .as_ref()
            .filter(|run| run.token == token)
            .map(|run| run.seconds)
        else {
            return false;
        };
        match step {
            Step::Decoding { done } => {
                self.bar.enter(Step::Decoding { done: 0.0 }, seconds);
                self.bar.decoded(done);
            }
            other => self.bar.enter(other, seconds),
        }
        true
    }

    /// Shows the panel, on the clip it held or the first one with sound.
    fn open(&mut self, studio: &Studio) {
        if studio.session.is_none() {
            return;
        }
        self.open = true;
        if self.clip.is_none() {
            self.clip = self.sources(studio).first().map(|source| source.id.clone());
        }
        log::info!("analysis: the panel is up");
    }

    /// Puts the panel away. A run under way goes on: its answer is kept for
    /// the next time the panel is up, as the captions sheet keeps one.
    fn close(&mut self) {
        self.open = false;
    }

    /// Stops the run under way: the worker reads the flag at its next
    /// checkpoint, and its answer - if the graph call it is inside returns
    /// one - is dropped because the panel has no run for that token.
    fn stop(&mut self) {
        let Some(run) = self.running.take() else {
            return;
        };
        run.cancel.store(true, Ordering::Relaxed);
        self.bar = Bar::default();
        self.forget();
        self.message.clear();
        self.note = t("analysis.stopped");
        log::info!(
            "analysis: stopped by hand; the worker stops at its next step and nothing is kept"
        );
    }

    /// Starts a run on the clip the panel is on.
    fn run(&mut self, studio: &mut Studio) {
        if self.running.is_some() {
            return;
        }
        let sources = self.sources(studio);
        if sources.is_empty() {
            self.message = t("analysis.noSources");
            return;
        }
        let Some(index) = self.chosen(&sources) else {
            self.message = t("analysis.clipGone");
            return;
        };
        let source = &sources[index];
        let Some(clip) = studio.clip(&source.id).cloned() else {
            self.message = t("analysis.clipGone");
            return;
        };
        let Some(media) = doc_view::media_of(studio.committed(), &clip).cloned() else {
            self.message = t("analysis.clipNoFile");
            return;
        };
        let stream = match &clip.content {
            concat_doc::model::Content::Media(cut) => cut.stream.map(|stream| stream as usize),
            _ => None,
        };
        let speed = doc_view::speed(&clip);
        let window = doc_view::covered(&clip).map_or_else(
            || doc_view::len_s(&clip) * speed.abs(),
            |(_, span)| doc_view::dur_secs(span).abs(),
        );
        if window <= 0.0 {
            self.message = t("analysis.clipTooShort");
            return;
        }
        let source_start = doc_view::in_point_s(&clip);
        let name = media.name.clone();
        self.clip = Some(source.id.clone());
        self.token = self.token.wrapping_add(1);
        let token = self.token;
        let cancel = Arc::new(AtomicBool::new(false));
        // A list from the last run belongs to that run: it goes before the
        // new one starts, so nothing half-true is ever on screen.
        self.forget();
        self.message.clear();
        self.note.clear();
        self.bar = Bar::default();
        self.bar.enter(Step::Decoding { done: 0.0 }, window);
        self.running = Some(Running {
            token,
            cancel: Arc::clone(&cancel),
            seconds: window,
            step: Step::Decoding { done: 0.0 },
        });
        log::info!("analysis: started · {name} · {window:.2} s from {source_start:.2} s");
        let job = Job {
            token,
            path: media.path.clone(),
            stream,
            source_start,
            window,
            models: models_root(&studio.host.dirs),
        };
        let epoch = crate::host::project_epoch();
        spawn_long_in_project(
            move || {
                let token = job.token;
                let report = move |step: Step| {
                    on_ui_in_project(epoch, move |studio, _, _| {
                        studio.handle(Msg::Analysis(AnalysisMsg::Step(token, step)));
                    });
                };
                analyse(&job, &cancel, &report)
            },
            move |studio, _, _, result| {
                studio.handle(Msg::Analysis(AnalysisMsg::Finished(Box::new(result))));
            },
        );
    }

    /// A run's candidates as the panel lists them: each with its stretch of
    /// the clip, where to cut for it, and where on the timeline that is.
    fn rows_of(&self, studio: &Studio, candidates: &[gaps::Candidate]) -> Vec<Row> {
        let clip = self.clip.as_deref().and_then(|id| studio.clip(id));
        let start = clip.map_or(0.0, doc_view::start_s);
        let speed = clip.map_or(1.0, doc_view::speed);
        let speed = if speed.abs() < 1e-6 { 1.0 } else { speed };
        candidates
            .iter()
            .map(|candidate| {
                let kind = match candidate.kind {
                    Kind::Pause => t("analysis.kindPause"),
                    Kind::Silence => t("analysis.kindSilence"),
                    Kind::Breath => t("analysis.kindBreath"),
                };
                let mut detail = tf("analysis.sentence", &[&(candidate.sentence + 1)]);
                if let Some(db) = candidate.energy_db {
                    detail = format!("{detail} · {db:.0} dBFS");
                }
                Row {
                    kind,
                    source: span(candidate.source),
                    suggested: span(candidate.suggested),
                    detail,
                    // The candidate's times are from the window's start,
                    // which is the clip's in-point: a clip at another speed
                    // has the same sound laid down faster or slower.
                    at: start + candidate.suggested.start_ms / 1000.0 / speed,
                }
            })
            .collect()
    }

    /// Cuts the ticked candidates as one step of the edit.
    ///
    /// The plan is made first, whole: a refusal writes nothing and the panel
    /// says why in the words of what refused - a linked timeline is its own
    /// sentence behind a line of the interface's words, and the panel does not
    /// turn the linkage off for the person, because a cut is one step and that
    /// would be two. The document is touched once, with the plan's commands as
    /// one batch, so one undo puts the timeline back where it was.
    fn cut(&mut self, studio: &mut Studio) {
        let plan = match self.planned(studio) {
            Ok(plan) => plan,
            Err(why) => {
                log::warn!("analysis: no cut was made: {why}; the timeline is unchanged");
                self.message = why;
                self.note.clear();
                return;
            }
        };
        let summary = &plan.summary;
        let (count, lanes, captions) = (
            self.picked.len(),
            summary.lanes.len(),
            summary.captions.len(),
        );
        let removed = summary.removed.display_seconds();
        let (before, after) = (
            summary.before.display_seconds(),
            summary.after.display_seconds(),
        );
        studio.apply(Command::Batch {
            commands: plan.commands,
        });
        // What was ticked was ticked about the candidates of the run the list
        // shows, and the sound has moved under them: the list goes with the
        // cut rather than staying up against a timeline it no longer matches.
        self.forget();
        // The plan's own arithmetic says where the timeline ends after it. The
        // document is read back against that before the panel says the cut was
        // made: a panel that said "cut" over an unchanged timeline would be the
        // one lie this button could tell.
        let now = timeline_end(studio.committed());
        let taken = (now - after).abs() <= 0.05;
        log::info!(
            "analysis: cut {count} candidate(s) · removed {removed:.3} s · {before:.3} s → \
             {after:.3} s · the timeline ends at {now:.3} s · {lanes} lane(s), {captions} \
             caption(s) · one step of undo"
        );
        if taken {
            self.message.clear();
            self.note = tf("analysis.cutDone", &[&count, &format!("{removed:.3}")]);
        } else {
            log::error!(
                "analysis: the timeline did not take the cut: it ends at {now:.3} s, and the plan \
                 said {after:.3} s; nothing was said to have been cut"
            );
            self.message = t("analysis.cutNotTaken");
            self.note.clear();
        }
    }

    /// The cut the ticks ask for, against the timeline as it is, or the
    /// sentence saying why there is none. It changes nothing: this is the
    /// plan the button takes whole or does not take at all.
    fn planned(&self, studio: &Studio) -> Result<vedit_editorial::Plan, String> {
        let Some(heard) = self.heard.as_ref() else {
            return Err(t("analysis.cutNothing"));
        };
        let mut indices = self.picked.clone();
        indices.sort_unstable();
        indices.dedup();
        if indices.is_empty() {
            return Err(t("analysis.cutNothing"));
        }
        let Some(anchor) = self.clip.as_deref().and_then(doc_view::parse::<ItemId>) else {
            return Err(t("analysis.clipGone"));
        };
        let document = studio.committed();
        let Some(item) = document.items.get(anchor) else {
            return Err(t("analysis.clipGone"));
        };
        let Some(sequence) = doc_view::sequence_of(document, item) else {
            return Err(t("analysis.clipGone"));
        };
        let linked = voice_lanes(studio, sequence, item.lane);
        let snapshot = Snapshot::of(document, sequence, anchor, &linked)
            .map_err(|fail| refused(&fail.to_string()))?;
        let selection = vedit_editorial::Selection::Candidates { indices };
        vedit_editorial::plan(&vedit_editorial::Request {
            snapshot: &snapshot,
            transcript: &heard.transcript,
            selection: &selection,
            candidates: &heard.candidates,
        })
        .map_err(|fail| refused(&fail.to_string()))
    }
}

/// A refusal of the crate's, behind a line of the interface's own words: what
/// went wrong is said in the words of what refused, and that it is a refusal
/// in ours.
fn refused(why: &str) -> String {
    tf("analysis.cutRefused", &[&why])
}

/// Where the timeline showing ends: the last end of any clip on it.
fn timeline_end(doc: &concat_doc::model::Model) -> f64 {
    doc_view::items(doc)
        .iter()
        .map(|(_, clip)| doc_view::end_s(clip))
        .fold(0.0, f64::max)
}

/// The lanes a cut moves beside the picture: every lane of the sequence but
/// the anchor's own and the caption lanes - a caption lane is cut by the plan
/// itself, word by word - and only those that hold a clip with sound. A title
/// or a silent overlay is not the voice and stays where it is; a music bed or
/// a second microphone is, and moves with the speech it was placed against.
fn voice_lanes(studio: &Studio, sequence: SequenceId, anchor_lane: LaneId) -> Vec<LaneId> {
    let doc = studio.committed();
    doc_view::lanes_of(doc, sequence)
        .into_iter()
        .filter(|lane| *lane != anchor_lane)
        .filter(|lane| doc_view::lane(doc, *lane).is_some_and(|lane| lane.captions.is_none()))
        .filter(|lane| {
            doc_view::on_lane(doc, *lane).any(|(_, clip)| doc_view::has_sound(doc, clip))
        })
        .collect()
}

/// What a run is given: the clip's file, the window of it to read, and the
/// folder its two models are installed in.
struct Job {
    token: u32,
    /// The file to read the sound from.
    path: String,
    /// Which sound stream of it, by its index in the file; none is the first.
    stream: Option<usize>,
    /// Where the window begins in the file, in seconds.
    source_start: f64,
    /// How long the window is, in seconds.
    window: f64,
    /// Where the two models are installed.
    models: PathBuf,
}

/// The whole run, on a worker of its own. A panic inside it - a graph that
/// the runtime refuses to open, say - is caught here and comes back as a
/// failure, so the panel says what happened instead of staying busy for
/// ever: the answer to a run always arrives.
fn analyse(job: &Job, cancel: &AtomicBool, report: &dyn Fn(Step)) -> Ended {
    Ended {
        token: job.token,
        result: guarded(|| run(job, cancel, report)),
    }
}

/// `body`, with a panic turned into the failure it is.
fn guarded(body: impl FnOnce() -> Result<Outcome, Stop>) -> Result<Outcome, Stop> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(result) => result,
        Err(panic) => {
            let why = panic_text(panic.as_ref());
            log::error!("analysis: the run stopped at a panic: {why}; nothing was written");
            Err(Stop::Failed(format!("the run stopped at a panic: {why}")))
        }
    }
}

/// What a caught panic said, as a line of text.
fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = panic.downcast_ref::<&str>() {
        (*text).to_owned()
    } else if let Some(text) = panic.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic with no message".to_owned()
    }
}

/// Decodes the window, opens the two models, transcribes it and finds the
/// gaps; stopping whenever the flag says so.
fn run(job: &Job, cancel: &AtomicBool, report: &dyn Fn(Step)) -> Result<Outcome, Stop> {
    // The run's trail, said where each stage really begins: a machine that
    // ran this panel can be read back from the log afterwards, stage by
    // stage, without the screen.
    log::info!(
        "analysis: decoding {:.2} s of sound from {:.2} s",
        job.window,
        job.source_start
    );
    let pcm = decode(job, cancel, report)?;
    log::info!(
        "analysis: decoded {} samples · {:.2} s at 16 kHz",
        pcm.len(),
        pcm.len() as f64 / f64::from(RATE)
    );
    if cancel.load(Ordering::Relaxed) {
        // Nothing was made that anyone would miss; the stop is the answer.
        return Err(Stop::Cancelled);
    }
    log::info!("analysis: opening the models · {}", job.models.display());
    let bundle = Bundle::open(&job.models).map_err(|fail| Stop::Failed(fail.to_string()))?;
    let models = open_models(&bundle, cancel, report)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(Stop::Cancelled);
    }
    report(Step::Transcribing);
    log::info!("analysis: transcribing");
    let transcript = models
        .transcript(&pcm)
        .map_err(|fail| Stop::Failed(fail.to_string()))?;
    log::info!(
        "analysis: heard {} characters in {} sentence(s)",
        transcript.chars.len(),
        transcript.sentences.len()
    );
    if cancel.load(Ordering::Relaxed) {
        return Err(Stop::Cancelled);
    }
    report(Step::Finding);
    log::info!("analysis: finding the gaps");
    let envelope = envelope_of(&pcm);
    let limits = Limits::default();
    gaps::check(&transcript, envelope.as_deref(), limits)
        .map_err(|fail| Stop::Failed(fail.to_string()))?;
    let candidates = gaps::candidates(&transcript, envelope.as_deref(), limits);
    let chars = transcript.chars.len();
    let sentences = transcript.sentences.len();
    Ok(Outcome {
        candidates,
        transcript,
        chars,
        sentences,
    })
}

/// The clip's window as 16 kHz mono samples, reporting how much of it has
/// come back. The flag is read once a frame - a few hundred samples - so a
/// stop lands in milliseconds.
fn decode(job: &Job, cancel: &AtomicBool, report: &dyn Fn(Step)) -> Result<Vec<f32>, Stop> {
    let wanted = (job.window * f64::from(RATE)).max(1.0);
    let options = AudioOptions {
        start: Some(job.source_start),
        duration: Some(job.window),
        rate: RATE,
        channels: 1,
        format: SampleFormat::F32,
        stream: job.stream,
        ..AudioOptions::default()
    };
    let mut decoder = AudioDecoder::open(&job.path, &options)
        .map_err(|error| Stop::Failed(format!("{}: {error}", job.path)))?;
    report(Step::Decoding { done: 0.0 });
    let mut samples: Vec<f32> = Vec::with_capacity(wanted as usize);
    let mut said = 0.0f32;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Stop::Cancelled);
        }
        let Some(chunk) = decoder
            .next_f32()
            .map_err(|error| Stop::Failed(format!("{}: {error}", job.path)))?
        else {
            break;
        };
        samples.extend_from_slice(&chunk);
        // A report a point: a hundred a clip says where the decode is
        // without filling the window's message queue.
        let done = (samples.len() as f64 / wanted).min(1.0) as f32;
        if done - said >= 0.01 {
            said = done;
            report(Step::Decoding { done });
        }
    }
    if samples.is_empty() {
        return Err(Stop::Failed(format!(
            "{}: no sound in the {:.2} s from {:.2} s",
            job.path, job.window, job.source_start
        )));
    }
    report(Step::Decoding { done: 1.0 });
    Ok(samples)
}

/// Opens the two graphs, reporting - and logging - one step per model as it
/// opens them.
fn open_models(
    bundle: &Bundle,
    cancel: &AtomicBool,
    report: &dyn Fn(Step),
) -> Result<vedit_speech::Models, Stop> {
    let models = vedit_speech::bundle::MODELS;
    let of = models.len() as u32;
    let mut opened = 0u32;
    let mut loading = || {
        opened += 1;
        report(Step::Loading { which: opened, of });
        let name = models
            .get(opened.saturating_sub(1) as usize)
            .copied()
            .unwrap_or("the model");
        log::info!("analysis: opening the {name} model ({opened} of {of})");
    };
    let models = vedit_speech::Models::open(bundle, &mut loading)
        .map_err(|fail| Stop::Failed(fail.to_string()))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(Stop::Cancelled);
    }
    Ok(models)
}

/// The sound's own level over time, at the rate it was decoded at, as the
/// analysis reads it: one point per frame, timed from where the frame
/// begins. None when the sound was too short for a single frame, which the
/// analysis reads as "nothing was measured" and reports no breath for -
/// an empty list would be refused as a malformed measurement.
fn envelope_of(pcm: &[f32]) -> Option<Vec<vedit_speech::EnvelopePoint>> {
    let envelope = vedit_audio::envelope::analyze(pcm, RATE);
    if envelope.db.is_empty() {
        return None;
    }
    let rate = f64::from(envelope.rate);
    let hop = envelope.hop as f64;
    Some(
        envelope
            .db
            .iter()
            .enumerate()
            .map(|(index, db)| vedit_speech::EnvelopePoint {
                at_ms: index as f64 * hop / rate * 1000.0,
                db: f64::from(*db),
            })
            .collect(),
    )
}

/// Where the two models are installed: what `CONCAT_SPEECH_MODELS` names,
/// or the folder this fork's downloader fills under the app's data.
fn models_root(dirs: &concat_host::AppDirs) -> PathBuf {
    if let Some(named) = std::env::var_os(MODELS_VAR)
        && !named.is_empty()
    {
        return PathBuf::from(named);
    }
    dirs.data.join(MODELS_FOLDER)
}

/// A clip as the list names it: where it starts on the timeline and its
/// file, so two clips of one file are told apart.
fn label(name: &str, start: f64) -> String {
    format!("{} · {name}", crate::format::running_time(start))
}

/// A stretch of the clip as the list says it: "0:01.240 – 0:01.560", on the
/// clip's own clock, to the millisecond - a cut point is placed to one.
fn span(stretch: Span) -> String {
    format!(
        "{} – {}",
        instant(stretch.start_ms),
        instant(stretch.end_ms)
    )
}

/// One instant, in milliseconds from the clip's window: "0:01.240".
fn instant(ms: f64) -> String {
    let ms = if ms.is_finite() { ms.max(0.0) } else { 0.0 };
    let whole = ms.round() as u64;
    let (hours, minutes, seconds) = (whole / 3_600_000, whole / 60_000 % 60, whole / 1000 % 60);
    let millis = whole % 1000;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}.{millis:03}")
    } else {
        format!("{minutes}:{seconds:02}.{millis:03}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A run's stages are ordered on the bar: each one starts where the
    /// one before it ended, and nothing sends it backwards.
    #[test]
    fn the_bar_only_ever_moves_forward() {
        let mut bar = Bar::default();
        bar.enter(Step::Decoding { done: 0.0 }, 20.0);
        assert_eq!(bar.floor, 0.0);
        assert!(bar.ceiling > 0.0);
        bar.decoded(0.5);
        let half = bar.floor;
        assert!(half > 0.0 && half <= DECODE.1);
        // A late fraction of zero cannot undo what was reported.
        bar.decoded(0.0);
        assert_eq!(bar.floor, half);
        bar.enter(Step::Loading { which: 0, of: 2 }, 20.0);
        assert!(bar.floor >= half);
        assert!((bar.ceiling - LOADING.1).abs() < 1e-6);
        bar.enter(Step::Transcribing, 20.0);
        assert!((bar.ceiling - TRANSCRIBING.1).abs() < 1e-6);
        bar.enter(Step::Finding, 20.0);
        assert!((bar.ceiling - 1.0).abs() < 1e-6);
        bar.done();
        assert_eq!((bar.floor, bar.ceiling, bar.step), (1.0, 1.0, 0.0));
    }

    /// The decoding stage's fraction is the one measured number on the bar:
    /// half the sound read is half of that stage's room.
    #[test]
    fn a_half_decoded_clip_is_halfway_through_its_stage() {
        let mut bar = Bar::default();
        bar.enter(Step::Decoding { done: 0.0 }, 20.0);
        bar.decoded(0.5);
        let (from, to) = DECODE;
        assert!((bar.floor - (from + 0.5 * (to - from))).abs() < 1e-6);
        // A fraction past the end is held in, so the bar cannot pass the
        // room its stage was given.
        bar.decoded(2.0);
        assert!((bar.floor - to).abs() < 1e-6);
    }

    /// A stage that cannot measure itself still says how long it expects to
    /// take, so the fill creeps rather than sits still; and a minute of
    /// sound is given longer than five seconds of it.
    #[test]
    fn a_longer_clip_is_given_longer_to_run() {
        assert!(expected(Step::Transcribing, 60.0) > expected(Step::Transcribing, 5.0));
        assert!(expected(Step::Decoding { done: 0.0 }, 60.0) > 0.0);
        assert!(expected(Step::Loading { which: 0, of: 2 }, 60.0) > 0.0);
        assert!(expected(Step::Finding, 60.0) > 0.0);
    }

    /// A candidate's times are said to the millisecond: a cut is placed to
    /// one, and "0:01" would be a lie by up to a second.
    #[test]
    fn a_stretch_is_spelled_to_the_millisecond() {
        assert_eq!(instant(0.0), "0:00.000");
        assert_eq!(instant(1240.4), "0:01.240");
        assert_eq!(instant(59_999.6), "1:00.000");
        assert_eq!(instant(3_600_000.0), "1:00:00.000");
        assert_eq!(instant(-5.0), "0:00.000");
        assert_eq!(instant(f64::NAN), "0:00.000");
        assert_eq!(
            span(Span {
                start_ms: 1240.0,
                end_ms: 1560.0
            }),
            "0:01.240 – 0:01.560"
        );
    }

    /// A stopped run leaves no candidates and no bar behind, and its answer
    /// - which can still arrive, since the graphs run to their end - has no
    /// claim on the panel.
    #[test]
    fn a_stopped_run_leaves_nothing_on_screen() {
        let _language = crate::i18n::language_lock();
        let mut pane = AnalysisPane {
            open: true,
            clip: Some("clip".to_owned()),
            ..AnalysisPane::default()
        };
        pane.found = vec![Row {
            kind: "Pause".to_owned(),
            source: String::new(),
            suggested: String::new(),
            detail: String::new(),
            at: 0.0,
        }];
        pane.running = Some(Running {
            token: 7,
            cancel: Arc::new(AtomicBool::new(false)),
            seconds: 20.0,
            step: Step::Decoding { done: 0.0 },
        });
        pane.bar.enter(Step::Decoding { done: 0.0 }, 20.0);
        pane.stop();
        assert!(pane.found.is_empty(), "the list goes with the run");
        assert!(pane.running.is_none(), "no thread is claimed any more");
        assert_eq!(pane.bar, Bar::default());
        assert_eq!(pane.note, t("analysis.stopped"));
        assert!(!pane.accept(7), "an answer to a stopped run is dropped");
    }

    /// One report for a token the panel has moved past changes nothing.
    #[test]
    fn a_report_of_another_run_is_ignored() {
        let mut pane = AnalysisPane::default();
        pane.running = Some(Running {
            token: 2,
            cancel: Arc::new(AtomicBool::new(false)),
            seconds: 20.0,
            step: Step::Decoding { done: 0.0 },
        });
        // A report of run 1, when the panel is running 2: nothing moves.
        assert!(!pane.arrived(1, Step::Transcribing));
        assert_eq!(pane.bar, Bar::default());
        assert_eq!(
            pane.running.as_ref().map(|run| run.step),
            Some(Step::Decoding { done: 0.0 })
        );
        // Its own report does move it, and its own answer is the one taken.
        assert!(pane.arrived(2, Step::Transcribing));
        assert!(pane.bar.ceiling > 0.0);
        assert!(pane.accept(2));
    }

    /// The panel is on the clip it holds, and on the first clip with sound
    /// when it holds none - so a panel just opened is one press from a run.
    #[test]
    fn the_panel_opens_on_the_first_clip_it_can() {
        let sources = vec![
            Source {
                id: "a".to_owned(),
                label: "0:00 · a.mov".to_owned(),
            },
            Source {
                id: "b".to_owned(),
                label: "0:04 · b.mov".to_owned(),
            },
        ];
        let mut pane = AnalysisPane::default();
        assert_eq!(pane.chosen(&sources), Some(0));
        pane.clip = Some("b".to_owned());
        assert_eq!(pane.chosen(&sources), Some(1));
        // A clip the timeline no longer has is not the first one either:
        // the panel says so rather than quietly analysing another clip.
        pane.clip = Some("gone".to_owned());
        assert_eq!(pane.chosen(&sources), None);
        assert_eq!(pane.chosen(&[]), None);
    }

    /// A run that panics - an inference runtime that will not open, say -
    /// comes back as a failure with the panic's own words, so the panel can
    /// say what happened instead of staying busy until it is cancelled.
    #[test]
    fn a_panicking_run_ends_as_a_failure() {
        let result = guarded(|| panic!("the graph would not open"));
        match result {
            Err(Stop::Failed(why)) => {
                assert!(why.contains("the graph would not open"), "{why}");
                assert!(why.starts_with("the run stopped at a panic"), "{why}");
            }
            other => panic!("a panic is a failure, got {other:?}"),
        }
        // A run that does not panic is itself: the guard changes nothing.
        assert!(matches!(
            guarded(|| Err(Stop::Cancelled)),
            Err(Stop::Cancelled)
        ));
    }
}
