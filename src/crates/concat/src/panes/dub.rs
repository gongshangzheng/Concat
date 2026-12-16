// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The Dubbing panel: videodub runs from the window, with its stage
//! progress, cancellation and finished outputs one step from the timeline.
//!
//! Nothing here goes through the API's socket. The panel calls the same
//! thin bridge crate the API and MCP call (`concat_dub::Dub`), as the review
//! notes call their sidecar crate directly: the bridge is the one
//! definition of how videodub is supervised, and a second transport would
//! only be a way for the two to disagree.
//!
//! The panel's state is independent of the project's document: closing the
//! panel leaves a run going (the bridge keeps reporting), and the project
//! closing cancels the run and forgets the panel. A finished run keeps its
//! `summary.json` values here so the final media and bilingual subtitles
//! can be imported, or `publish.json` written, without running the pipeline
//! again.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use concat_api::concat_dub::{
    self, DoctorReport, DubOutcome, DubRequest, DubStage, DubSummary, Preflight,
};
use concat_doc::commands::Command;
use concat_doc::model::MediaId;
use concat_host::media::{self, MediaSummary};

use crate::doc_view;
use crate::host::{after_dialog, on_ui, spawn_in_project, spawn_long_in_project};
use crate::i18n::{t, tf};
use crate::panes::Msg;
use crate::panes::captions::CaptionsMsg;
use crate::platform;
use crate::studio::Studio;
use crate::ui::DubData;

/// The cover themes `dub.py run --cover-theme` accepts, in the Select's order.
const COVER_THEMES: [&str; 4] = ["editorial-dark", "clean-light", "tech-grid", "warm-card"];
/// The cover ratios `dub.py run --cover-ratios` accepts.
const COVER_RATIOS: [&str; 4] = ["4:3", "3:4", "16:9", "9:16"];
/// The stages `dub.py run --force-stage` accepts.
const FORCE_STAGES: [&str; 9] = [
    "fetch", "asr", "fix", "translate", "tts", "assemble", "mux", "trim", "materials",
];
/// The IndexTTS target language codes, in the Select's order.
const LANGUAGES: [&str; 5] = ["ZH", "EN", "JA", "ES", "AR"];
/// Burned subtitle layouts, in the Select's order.
const SUBTITLE_LAYOUTS: [&str; 2] = ["overlay", "bar"];
/// How many lines of live log tail the panel keeps.
const LOG_LINES: usize = 6;

/// The stages a run reports, in the order `concat-mcp` uses for its progress
/// table. `burn`, `materials` and `covers` are conditional, so a run may skip
/// them; the fraction is still measured against this whole ladder.
const STAGES: [&str; 11] = [
    "fetch",
    "asr",
    "fix",
    "translate",
    "tts",
    "assemble",
    "subtitles",
    "trim",
    "burn",
    "materials",
    "covers",
];

/// Everything the panel can be told.
#[derive(Debug)]
pub enum DubMsg {
    /// File › Dubbing: open the panel, or put it away when it is already up.
    Toggle,
    /// The card's close button, or Escape while it is in front.
    Close,
    /// The source field's words, as typed.
    SourceEdited(String),
    /// Ask for a local source file through the system picker.
    Browse,
    /// A file picked for the source.
    SourcePicked(PathBuf),
    /// Row in [`COVER_THEMES`].
    CoverThemeChanged(i32),
    /// Burn the Chinese subtitles into the final video.
    BurnSubChanged(bool),
    /// Row in [`SUBTITLE_LAYOUTS`].
    SubtitleLayoutChanged(i32),
    /// Keep the separated background music in the mix.
    KeepBgmChanged(bool),
    /// Ignore all cached stage outputs.
    ForceChanged(bool),
    /// The work root field, as typed.
    WorkRootEdited(String),
    /// Pick the work root folder.
    PickWorkRoot,
    /// The resume directory field, as typed.
    ResumeWorkdirEdited(String),
    /// Pick an existing work directory to resume.
    PickResume,
    /// Row in [`LANGUAGES`].
    LangChanged(i32),
    SrcLangEdited(String),
    AsrModelEdited(String),
    CookiesEdited(String),
    CoverRatiosEdited(String),
    ForceStagesEdited(String),
    MaxSegmentsEdited(String),
    BgmGainEdited(String),
    EmoAlphaEdited(String),
    NoMaterialsChanged(bool),
    NoSegmentFixChanged(bool),
    TrimSilenceChanged(bool),
    SilenceDbEdited(String),
    SilenceMinEdited(String),
    SilenceMarginEdited(String),
    /// Start a run on the form as it stands.
    Run,
    /// Ask the bridge to stop the run under way.
    Cancel,
    /// A stage report from the bridge for `job`.
    Progress {
        job: String,
        stage: String,
        fraction: f32,
    },
    /// One stdout/stderr line from the bridge for `job`.
    Log { job: String, line: String },
    /// The bridge's terminal outcome for `job`.
    Finished { job: String, outcome: DubOutcome },
    /// The environment doctor finished for `token`.
    DoctorFinished(u64, Result<DoctorReport, String>),
    /// Import the finished media into the project.
    ImportFinal,
    /// The media probe for [`DubMsg::ImportFinal`] came back.
    ImportFinished(Result<MediaSummary, String>),
    /// Place the bilingual subtitle file on the timeline.
    ImportSubtitles,
    /// Write `publish.json` for the finished run.
    Bundle,
    /// The bundle worker came back.
    BundleFinished(Result<PathBuf, String>),
    /// Show the finished run's working directory in the file manager.
    RevealWorkdir,
    /// Show `publish.json` in the file manager.
    RevealBundle,
}

/// The bridge job the panel is waiting for, by its id.
struct Running {
    job: String,
}

/// The panel's state.
pub struct DubPane {
    open: bool,
    source: String,
    /// Row in [`COVER_THEMES`].
    cover_theme: usize,
    burn_sub: bool,
    /// Burned subtitle layout row.
    subtitle_layout: usize,
    /// Inverse of the request's `no_bgm`.
    keep_bgm: bool,
    force: bool,
    /// Editable working root; empty means `<AppDirs::data>/dubbing`.
    work_root: String,
    /// Existing work directory to resume; empty starts a fresh one.
    resume_workdir: String,
    /// Row in [`LANGUAGES`].
    lang: usize,
    src_lang: String,
    asr_model: String,
    cookies: String,
    cover_ratios: String,
    force_stages: String,
    max_segments: String,
    bgm_gain: String,
    emo_alpha: String,
    no_materials: bool,
    no_segment_fix: bool,
    trim_silence: bool,
    silence_db: String,
    silence_min: String,
    silence_margin: String,
    /// The latest preflight result, repaired on opening and before starting.
    preflight: Option<Result<Preflight, String>>,
    running: Option<Running>,
    /// A cancellation has been asked for and the terminal message has not
    /// arrived yet.
    cancelling: bool,
    /// Stage name as the bridge reports it; the label is translated when
    /// the data is published.
    stage: String,
    /// Overall progress 0..1, folded from the stage table.
    fraction: f32,
    /// The last few stdout/stderr lines of the current run.
    log: VecDeque<String>,
    /// The latest doctor report, or its failure, for the diagnostics area.
    doctor: Option<Result<DoctorReport, String>>,
    /// Which doctor request the panel is waiting for.
    doctor_token: u64,
    diagnosing: bool,
    /// Why the last action failed, in the bridge's or the form's words.
    message: String,
    /// What the last run did when it is not an error.
    note: String,
    /// The finished run's validated summary.
    summary: Option<DubSummary>,
    importing: bool,
    imported: bool,
    bundling: bool,
    /// Path to `publish.json` once the bundle has been written.
    bundle: String,
}

impl Default for DubPane {
    fn default() -> Self {
        Self {
            open: false,
            source: String::new(),
            // `tech-grid` is videodub's own default theme.
            cover_theme: 2,
            burn_sub: false,
            subtitle_layout: 0,
            keep_bgm: true,
            force: false,
            work_root: String::new(),
            resume_workdir: String::new(),
            lang: 0,
            src_lang: String::new(),
            asr_model: String::new(),
            cookies: String::new(),
            cover_ratios: "4:3,3:4".to_owned(),
            force_stages: String::new(),
            max_segments: String::new(),
            bgm_gain: String::new(),
            emo_alpha: String::new(),
            no_materials: false,
            no_segment_fix: false,
            trim_silence: false,
            silence_db: String::new(),
            silence_min: String::new(),
            silence_margin: String::new(),
            preflight: None,
            running: None,
            cancelling: false,
            stage: String::new(),
            fraction: 0.0,
            log: VecDeque::new(),
            doctor: None,
            doctor_token: 0,
            diagnosing: false,
            message: String::new(),
            note: String::new(),
            summary: None,
            importing: false,
            imported: false,
            bundling: false,
            bundle: String::new(),
        }
    }
}

impl DubPane {
    /// Applies one message. The studio's copy of the pane is a blank it
    /// must not read while this runs.
    pub fn update(&mut self, msg: DubMsg, studio: &mut Studio) {
        match msg {
            DubMsg::Toggle => {
                if self.open {
                    self.open = false;
                } else if studio.session.is_some() {
                    self.open = true;
                    if self.running.is_none()
                        && let Some(preflight) = self.refresh_preflight(studio)
                    {
                        self.start_diagnose(&preflight);
                    }
                    log::info!("dub: the panel is up");
                }
            }
            DubMsg::Close => self.open = false,
            DubMsg::SourceEdited(text) => self.source = text,
            DubMsg::Browse => crate::host::pick_files_then(
                t("dub.browseTitle"),
                None,
                |studio, _, _, paths| {
                    if let Some(path) = paths.into_iter().next() {
                        studio.handle(Msg::Dub(DubMsg::SourcePicked(path)));
                    }
                },
            ),
            DubMsg::SourcePicked(path) => {
                self.source = path.to_string_lossy().into_owned();
            }
            DubMsg::CoverThemeChanged(index) => {
                self.cover_theme = usize::try_from(index)
                    .ok()
                    .filter(|index| *index < COVER_THEMES.len())
                    .unwrap_or(0);
            }
            DubMsg::BurnSubChanged(on) => self.burn_sub = on,
            DubMsg::SubtitleLayoutChanged(index) => {
                self.subtitle_layout = usize::try_from(index)
                    .ok()
                    .filter(|index| *index < SUBTITLE_LAYOUTS.len())
                    .unwrap_or(0);
            }
            DubMsg::KeepBgmChanged(on) => self.keep_bgm = on,
            DubMsg::ForceChanged(on) => self.force = on,
            DubMsg::WorkRootEdited(text) => self.work_root = text,
            DubMsg::PickWorkRoot => pick_folder(false),
            DubMsg::ResumeWorkdirEdited(text) => self.resume_workdir = text,
            DubMsg::PickResume => pick_folder(true),
            DubMsg::LangChanged(index) => {
                self.lang = usize::try_from(index)
                    .ok()
                    .filter(|index| *index < LANGUAGES.len())
                    .unwrap_or(0);
            }
            DubMsg::SrcLangEdited(text) => self.src_lang = text,
            DubMsg::AsrModelEdited(text) => self.asr_model = text,
            DubMsg::CookiesEdited(text) => self.cookies = text,
            DubMsg::CoverRatiosEdited(text) => self.cover_ratios = text,
            DubMsg::ForceStagesEdited(text) => self.force_stages = text,
            DubMsg::MaxSegmentsEdited(text) => self.max_segments = text,
            DubMsg::BgmGainEdited(text) => self.bgm_gain = text,
            DubMsg::EmoAlphaEdited(text) => self.emo_alpha = text,
            DubMsg::NoMaterialsChanged(on) => self.no_materials = on,
            DubMsg::NoSegmentFixChanged(on) => self.no_segment_fix = on,
            DubMsg::TrimSilenceChanged(on) => self.trim_silence = on,
            DubMsg::SilenceDbEdited(text) => self.silence_db = text,
            DubMsg::SilenceMinEdited(text) => self.silence_min = text,
            DubMsg::SilenceMarginEdited(text) => self.silence_margin = text,
            DubMsg::Run => self.run(studio),
            DubMsg::Cancel => self.cancel(studio),
            DubMsg::Progress {
                job,
                stage,
                fraction,
            } => {
                if !self.follows(&job) {
                    return;
                }
                self.stage = stage;
                self.fraction = overall_fraction(&self.stage, fraction);
            }
            DubMsg::Log { job, line } => self.push_log(&job, line),
            DubMsg::Finished { job, outcome } => {
                if !self.follows(&job) {
                    log::debug!("dub: dropped the outcome of {job}; the panel has moved on");
                    return;
                }
                self.running = None;
                self.cancelling = false;
                match outcome {
                    DubOutcome::Done(summary) => {
                        log::info!("dub: finished · {} · {}", summary.title, summary.output);
                        self.stage.clear();
                        self.fraction = 1.0;
                        self.note = tf("dub.finished", &[&summary.title]);
                        self.message.clear();
                        self.summary = Some(summary);
                    }
                    DubOutcome::Cancelled => {
                        log::info!("dub: cancelled; the work directory was kept");
                        self.stage.clear();
                        self.fraction = 0.0;
                        self.note = t("dub.cancelled");
                        self.message.clear();
                    }
                    DubOutcome::Failed(error) => {
                        log::error!("dub: failed: {error}");
                        self.stage.clear();
                        self.fraction = 0.0;
                        self.message = error;
                        self.note.clear();
                    }
                }
            }
            DubMsg::DoctorFinished(token, result) => {
                if token != self.doctor_token {
                    return;
                }
                self.diagnosing = false;
                match result {
                    Ok(report) => {
                        log::info!("dub: doctor ok={} ({} checks)", report.ok, report.checks.len());
                        self.doctor = Some(Ok(report));
                    }
                    Err(error) => {
                        log::warn!("dub: doctor failed: {error}");
                        self.doctor = Some(Err(error));
                    }
                }
            }
            DubMsg::ImportFinal => self.import_final(studio),
            DubMsg::ImportFinished(result) => self.finish_import(studio, result),
            DubMsg::ImportSubtitles => self.import_subtitles(studio),
            DubMsg::Bundle => self.bundle(studio),
            DubMsg::BundleFinished(result) => self.finish_bundle(studio, result),
            DubMsg::RevealWorkdir => {
                let Some(workdir) = self.summary.as_ref().map(|s| s.workdir.clone()) else {
                    return;
                };
                if let Err(error) = reveal(&workdir, "workdir") {
                    self.message = error;
                }
            }
            DubMsg::RevealBundle => {
                let bundle = self.bundle.clone();
                if bundle.is_empty() {
                    return;
                }
                if let Err(error) = reveal(&bundle, "bundle") {
                    self.message = error;
                }
            }
        }
    }

    /// What the panel shows.
    pub fn data(&self) -> DubData {
        let preflight_note = match &self.preflight {
            Some(Ok(preflight)) => format!(
                "uv: {}  ·  tools/videodub: {}",
                preflight.uv_exe.display(),
                preflight.project_dir.display()
            ),
            _ => String::new(),
        };
        let preflight_ok = matches!(self.preflight, Some(Ok(_)));
        let running = self.running.is_some();
        let stage = if self.cancelling {
            t("dub.cancelling")
        } else if running {
            if self.stage.is_empty() {
                t("dub.stageStarting")
            } else {
                stage_label(&self.stage)
            }
        } else {
            String::new()
        };
        let summary = self.summary.as_ref();
        let has_result = summary.is_some();
        let theme_labels: Vec<slint::SharedString> = (0..COVER_THEMES.len())
            .map(|index| cover_theme_label(index).into())
            .collect();
        let languages: Vec<slint::SharedString> = LANGUAGES
            .iter()
            .map(|code| (*code).into())
            .collect();
        let subtitle_layouts: Vec<slint::SharedString> = (0..SUBTITLE_LAYOUTS.len())
            .map(|index| subtitle_layout_label(index).into())
            .collect();
        DubData {
            open: self.open,
            source: self.source.as_str().into(),
            cover_theme: self.cover_theme.min(COVER_THEMES.len() - 1) as i32,
            cover_themes: Rc::new(slint::VecModel::from(theme_labels)).into(),
            burn_sub: self.burn_sub,
            subtitle_layout: self.subtitle_layout.min(SUBTITLE_LAYOUTS.len() - 1) as i32,
            subtitle_layouts: Rc::new(slint::VecModel::from(subtitle_layouts)).into(),
            keep_bgm: self.keep_bgm,
            force: self.force,
            work_root: self.work_root.as_str().into(),
            resume_workdir: self.resume_workdir.as_str().into(),
            lang: self.lang.min(LANGUAGES.len() - 1) as i32,
            languages: Rc::new(slint::VecModel::from(languages)).into(),
            src_lang: self.src_lang.as_str().into(),
            asr_model: self.asr_model.as_str().into(),
            cookies: self.cookies.as_str().into(),
            cover_ratios: self.cover_ratios.as_str().into(),
            force_stages: self.force_stages.as_str().into(),
            max_segments: self.max_segments.as_str().into(),
            bgm_gain: self.bgm_gain.as_str().into(),
            emo_alpha: self.emo_alpha.as_str().into(),
            no_materials: self.no_materials,
            no_segment_fix: self.no_segment_fix,
            trim_silence: self.trim_silence,
            silence_db: self.silence_db.as_str().into(),
            silence_min: self.silence_min.as_str().into(),
            silence_margin: self.silence_margin.as_str().into(),
            running,
            cancelling: self.cancelling,
            progress: self.fraction.clamp(0.0, 1.0),
            stage: stage.into(),
            preflight: preflight_note.into(),
            doctor: self.doctor_text().into(),
            diagnosing: self.diagnosing,
            log: self
                .log
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
                .into(),
            message: self.message.as_str().into(),
            note: self.note.as_str().into(),
            ready: preflight_ok && !running,
            has_result,
            title: summary
                .map(|summary| summary.title.as_str())
                .unwrap_or_default()
                .into(),
            output: summary
                .map(|summary| summary.output.as_str())
                .unwrap_or_default()
                .into(),
            workdir: summary
                .map(|summary| summary.workdir.as_str())
                .unwrap_or_default()
                .into(),
            subtitles: summary
                .is_some_and(|summary| Path::new(&summary.subtitles_bilingual).is_file()),
            importing: self.importing,
            imported: self.imported,
            bundling: self.bundling,
            bundle: self.bundle.as_str().into(),
            can_bundle: has_result && !self.bundling,
        }
    }

    /// Whether `job` is the run the panel is showing. A report from a run
    /// that was cancelled, reset by a project change, or finished is dropped.
    fn follows(&self, job: &str) -> bool {
        self.running
            .as_ref()
            .is_some_and(|running| running.job == job)
    }

    /// Keeps the last [`LOG_LINES`] lines of the current job's output.
    fn push_log(&mut self, job: &str, line: String) {
        if !self.follows(job) || line.trim().is_empty() {
            return;
        }
        if self.log.len() == LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(line);
    }

    /// The environment line list under the preflight line: each check's
    /// pass/missing word, its translated name and the detail from doctor.
    fn doctor_text(&self) -> String {
        if self.diagnosing {
            return t("dub.diagnosing");
        }
        match &self.doctor {
            None => String::new(),
            Some(Err(error)) => tf("dub.doctorFailed", &[error]),
            Some(Ok(report)) => report
                .checks
                .iter()
                .map(|check| {
                    let status = if check.ok {
                        t("dub.checkOk")
                    } else {
                        t("dub.checkMissing")
                    };
                    format!(
                        "{status} {}: {}",
                        doctor_check_label(&check.name),
                        check.detail
                    )
                })
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    /// Finds `uv` and `tools/videodub`, recording the result for the panel.
    /// On failure the message is set and `None` returned so no job starts.
    fn refresh_preflight(&mut self, studio: &Studio) -> Option<Preflight> {
        let previous = match &self.preflight {
            Some(Err(error)) => Some(error.clone()),
            _ => None,
        };
        match concat_dub::preflight(Some(&studio.host.dirs.config)) {
            Ok(preflight) => {
                if previous.as_deref() == Some(self.message.as_str()) {
                    self.message.clear();
                }
                self.preflight = Some(Ok(preflight.clone()));
                Some(preflight)
            }
            Err(error) => {
                log::warn!("dub: preflight failed: {error}");
                self.preflight = Some(Err(error.clone()));
                self.message = error;
                None
            }
        }
    }

    /// Starts the environment doctor on the long lane; its result updates
    /// the diagnostics area and never blocks a run.
    fn start_diagnose(&mut self, preflight: &Preflight) {
        self.doctor_token = self.doctor_token.wrapping_add(1);
        let token = self.doctor_token;
        self.diagnosing = true;
        self.doctor = None;
        let uv = preflight.uv_exe.clone();
        let project = preflight.project_dir.clone();
        spawn_long_in_project(
            move || concat_dub::diagnose(&uv, &project),
            move |studio, _, _, result| {
                studio.handle(Msg::Dub(DubMsg::DoctorFinished(token, result)));
            },
        );
    }

    /// Starts a run on the form as it stands.
    fn run(&mut self, studio: &mut Studio) {
        if self.running.is_some() {
            return;
        }
        self.message.clear();
        self.note.clear();
        self.summary = None;
        self.importing = false;
        self.imported = false;
        self.bundling = false;
        self.bundle.clear();
        self.cancelling = false;
        self.fraction = 0.0;
        self.stage.clear();
        self.log.clear();

        let source = self.source.trim().to_owned();
        if let Err(error) = validate_source(&source) {
            self.message = error;
            return;
        }
        let cover_ratios = match parse_cover_ratios(&self.cover_ratios) {
            Ok(value) => value,
            Err(error) => {
                self.message = error;
                return;
            }
        };
        let force_stage = match parse_force_stages(&self.force_stages) {
            Ok(value) => value,
            Err(error) => {
                self.message = error;
                return;
            }
        };
        let max_segments = match parse_max_segments(&self.max_segments) {
            Ok(value) => value,
            Err(error) => {
                self.message = error;
                return;
            }
        };
        let bgm_gain = match parse_bgm_gain(&self.bgm_gain) {
            Ok(value) => value,
            Err(error) => {
                self.message = error;
                return;
            }
        };
        let emo_alpha = match parse_emo_alpha(&self.emo_alpha) {
            Ok(value) => value,
            Err(error) => {
                self.message = error;
                return;
            }
        };
        let silence_db = match parse_silence_db(&self.silence_db) {
            Ok(value) => value,
            Err(error) => {
                self.message = error;
                return;
            }
        };
        let silence_min = match parse_silence_min(&self.silence_min) {
            Ok(value) => value,
            Err(error) => {
                self.message = error;
                return;
            }
        };
        let silence_margin = match parse_silence_margin(&self.silence_margin) {
            Ok(value) => value,
            Err(error) => {
                self.message = error;
                return;
            }
        };
        let Some(preflight) = self.refresh_preflight(studio) else {
            return;
        };
        let job = next_job_id();
        let theme = COVER_THEMES
            .get(self.cover_theme.min(COVER_THEMES.len() - 1))
            .copied()
            .unwrap_or(COVER_THEMES[2]);
        let subtitle_layout = SUBTITLE_LAYOUTS
            .get(self.subtitle_layout.min(SUBTITLE_LAYOUTS.len() - 1))
            .copied()
            .unwrap_or(SUBTITLE_LAYOUTS[0]);
        let lang = LANGUAGES
            .get(self.lang.min(LANGUAGES.len() - 1))
            .copied()
            .unwrap_or("ZH");
        let optional = |text: &str| {
            let trimmed = text.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_owned())
        };
        let work_root = optional(&self.work_root)
            .map(PathBuf::from)
            .unwrap_or_else(|| studio.host.dirs.data.join("dubbing"));
        let resume_workdir = optional(&self.resume_workdir).map(PathBuf::from);
        let request = DubRequest {
            source: source.clone(),
            work_root,
            resume_workdir,
            lang: Some(lang.to_owned()),
            src_lang: optional(&self.src_lang),
            asr_model: optional(&self.asr_model),
            emo_alpha,
            bgm_gain,
            no_bgm: (!self.keep_bgm).then_some(true),
            burn_sub: self.burn_sub.then_some(true),
            subtitle_layout: Some(subtitle_layout.to_owned()),
            cookies_from_browser: optional(&self.cookies),
            cover_time: None,
            cover_theme: Some(theme.to_owned()),
            cover_ratios,
            no_materials: self.no_materials.then_some(true),
            no_segment_fix: self.no_segment_fix.then_some(true),
            force_stage,
            force: self.force.then_some(true),
            trim_silence: self.trim_silence.then_some(true),
            silence_db,
            silence_min,
            silence_margin,
            max_segments,
            max_height: None,
        };

        let progress = {
            let job = job.clone();
            move |stage: DubStage| {
                let job = job.clone();
                on_ui(move |studio, _, _| {
                    studio.handle(Msg::Dub(DubMsg::Progress {
                        job,
                        stage: stage.name,
                        fraction: stage.fraction,
                    }));
                });
            }
        };
        let on_log = {
            let job = job.clone();
            move |line: String| {
                let job = job.clone();
                on_ui(move |studio, _, _| {
                    studio.handle(Msg::Dub(DubMsg::Log { job, line }));
                });
            }
        };
        let done = {
            let job = job.clone();
            move |outcome: DubOutcome| {
                let job = job.clone();
                on_ui(move |studio, _, _| {
                    studio.handle(Msg::Dub(DubMsg::Finished { job, outcome }));
                });
            }
        };
        match studio.host.dub.spawn_with_log(
            job.clone(),
            preflight,
            request,
            progress,
            on_log,
            done,
        ) {
            Ok(()) => {
                self.running = Some(Running { job: job.clone() });
                self.stage.clear();
                self.fraction = 0.0;
                self.log.clear();
                log::info!("dub: started · {job} · {source}");
            }
            Err(error) => {
                log::warn!("dub: could not start {job}: {error}");
                self.message = error;
            }
        }
    }

    /// Asks the bridge to stop the run under way.
    fn cancel(&mut self, studio: &Studio) {
        let Some(job) = self.running.as_ref().map(|running| running.job.clone()) else {
            return;
        };
        if self.cancelling {
            return;
        }
        if studio.host.dub.cancel(&job) {
            self.cancelling = true;
            log::info!("dub: asked to cancel {job}");
        } else {
            log::warn!("dub: no running bridge job named {job}");
        }
    }

    /// Probes the finished file off the event loop; the result comes back
    /// as [`DubMsg::ImportFinished`].
    fn import_final(&mut self, _studio: &mut Studio) {
        if self.importing || self.imported {
            return;
        }
        let Some(output) = self.summary.as_ref().map(|s| s.output.clone()) else {
            return;
        };
        if !Path::new(&output).is_file() {
            self.message = tf("dub.outputMissing", &[&output]);
            return;
        }
        self.importing = true;
        self.message.clear();
        let path = PathBuf::from(output);
        spawn_in_project(
            move || media::probe(&path.to_string_lossy()),
            |studio, _, _, result| studio.handle(Msg::Dub(DubMsg::ImportFinished(result))),
        );
    }

    /// Adds the probed media to the bin (reusing an existing entry for the
    /// same path) and places a clip at the playhead.
    fn finish_import(&mut self, studio: &mut Studio, result: Result<MediaSummary, String>) {
        self.importing = false;
        match result {
            Ok(summary) => {
                let path = summary.path.clone();
                let existing =
                    doc_view::media_at_path(studio.committed(), &path).map(|(id, _)| id);
                let media = match existing {
                    Some(id) => Some(id),
                    None => studio
                        .apply(Command::AddMedia {
                            media: summary.to_new_media(),
                        })
                        .and_then(|id| id.typed::<MediaId>()),
                };
                let Some(media) = media else {
                    self.message = t("dub.importFailed");
                    return;
                };
                let start = doc_view::tick(f64::from(studio.playhead.max(0.0)));
                studio.apply(Command::AddClipAtFirstFree { media, start });
                self.imported = true;
                studio.notify(&t("dub.importedFinal"), false);
                log::info!(
                    "dub: imported final {path} at {:.3} s",
                    studio.playhead.max(0.0)
                );
            }
            Err(error) => {
                log::warn!("dub: probing the final media failed: {error}");
                self.message = error;
            }
        }
    }

    /// Places the bilingual subtitle file on the timeline through the
    /// captions sheet's own import path: one batch, one undo step.
    fn import_subtitles(&mut self, studio: &mut Studio) {
        let Some(path) = self
            .summary
            .as_ref()
            .map(|s| s.subtitles_bilingual.clone())
        else {
            return;
        };
        if !Path::new(&path).is_file() {
            self.message = tf("dub.subtitlesMissing", &[&path]);
            return;
        }
        self.message.clear();
        log::info!("dub: importing bilingual subtitles from {path}");
        studio.handle(Msg::Captions(CaptionsMsg::ImportSrtFrom(PathBuf::from(
            path,
        ))));
    }

    /// Writes `publish.json` on the long lane so the window stays live.
    fn bundle(&mut self, studio: &mut Studio) {
        if self.bundling {
            return;
        }
        let Some(workdir) = self.summary.as_ref().map(|s| s.workdir.clone()) else {
            return;
        };
        let Some(preflight) = self.refresh_preflight(studio) else {
            return;
        };
        self.bundling = true;
        self.message.clear();
        let workdir = PathBuf::from(workdir);
        spawn_long_in_project(
            move || concat_dub::bundle(&preflight.uv_exe, &preflight.project_dir, &workdir),
            |studio, _, _, result| studio.handle(Msg::Dub(DubMsg::BundleFinished(result))),
        );
    }

    /// A bundle worker finished.
    fn finish_bundle(&mut self, studio: &mut Studio, result: Result<PathBuf, String>) {
        self.bundling = false;
        match result {
            Ok(path) => {
                let shown = path.to_string_lossy().into_owned();
                log::info!("dub: publish bundle written to {shown}");
                self.bundle = shown;
                self.note = t("dub.bundleDone");
                self.message.clear();
                studio.notify(&t("dub.bundleDone"), false);
            }
            Err(error) => {
                log::warn!("dub: bundle export failed: {error}");
                self.message = error;
            }
        }
    }
}

/// Asks the system folder picker on its own turn and posts the answer back.
fn pick_folder(resume: bool) {
    let title = if resume {
        t("dub.pickResume")
    } else {
        t("dub.pickWorkRoot")
    };
    after_dialog(
        move || platform::pick_folder(&title, ""),
        move |studio, _, _, folder| {
            let path = folder.to_string_lossy().into_owned();
            let msg = if resume {
                DubMsg::ResumeWorkdirEdited(path)
            } else {
                DubMsg::WorkRootEdited(path)
            };
            studio.handle(Msg::Dub(msg));
        },
    );
}

/// The job id form the bridge accepts: ASCII letters, digits, `_` and `-`,
/// unique for the process even after a project change resets the panel.
fn next_job_id() -> String {
    static NEXT_JOB: AtomicU64 = AtomicU64::new(0);
    let n = NEXT_JOB.fetch_add(1, Ordering::Relaxed);
    format!("dub-{}-{n}", std::process::id())
}

/// `source`, trimmed, must name an existing local file or an http(s) URL.
fn validate_source(source: &str) -> Result<(), String> {
    let source = source.trim();
    if source.is_empty() {
        return Err(t("dub.sourceEmpty"));
    }
    let lower = source.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        return Ok(());
    }
    if Path::new(source).is_file() {
        return Ok(());
    }
    Err(tf("dub.sourceMissing", &[&source]))
}

/// Parses the comma-separated cover ratios. Empty means the tool's default.
fn parse_cover_ratios(text: &str) -> Result<Option<Vec<String>>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let mut values: Vec<String> = Vec::new();
    for part in trimmed.split(',') {
        let value = part.trim();
        if value.is_empty() {
            continue;
        }
        if !COVER_RATIOS.contains(&value) {
            return Err(tf(
                "dub.invalidCoverRatios",
                &[&value, &COVER_RATIOS.join(", ")],
            ));
        }
        if !values.iter().any(|held| held == value) {
            values.push(value.to_owned());
        }
    }
    Ok((!values.is_empty()).then_some(values))
}

/// Parses the comma-separated stage names to force. Empty means none.
fn parse_force_stages(text: &str) -> Result<Option<Vec<String>>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let mut values: Vec<String> = Vec::new();
    for part in trimmed.split(',') {
        let value = part.trim();
        if value.is_empty() {
            continue;
        }
        if !FORCE_STAGES.contains(&value) {
            return Err(tf(
                "dub.invalidForceStage",
                &[&value, &FORCE_STAGES.join(", ")],
            ));
        }
        if !values.iter().any(|held| held == value) {
            values.push(value.to_owned());
        }
    }
    Ok((!values.is_empty()).then_some(values))
}

/// Parses the optional `maxSegments` text; empty means all segments.
fn parse_max_segments(text: &str) -> Result<Option<u32>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.parse::<u32>() {
        Ok(value) if (1..=100_000).contains(&value) => Ok(Some(value)),
        _ => Err(tf("dub.invalidMaxSegments", &[&trimmed])),
    }
}

/// Parses the optional background music gain (`0..1`).
fn parse_bgm_gain(text: &str) -> Result<Option<f64>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.parse::<f64>() {
        Ok(value) if value.is_finite() && (0.0..=1.0).contains(&value) => Ok(Some(value)),
        _ => Err(tf("dub.invalidBgmGain", &[&trimmed])),
    }
}

/// Parses the optional emotion prompt strength (`0..1`).
fn parse_emo_alpha(text: &str) -> Result<Option<f64>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.parse::<f64>() {
        Ok(value) if value.is_finite() && (0.0..=1.0).contains(&value) => Ok(Some(value)),
        _ => Err(tf("dub.invalidEmoAlpha", &[&trimmed])),
    }
}

/// Parses the optional silence threshold (`-80..0` dBFS).
fn parse_silence_db(text: &str) -> Result<Option<f64>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.parse::<f64>() {
        Ok(value) if value.is_finite() && (-80.0..=0.0).contains(&value) => Ok(Some(value)),
        _ => Err(tf("dub.invalidSilenceDb", &[&trimmed])),
    }
}

/// Parses the optional minimum silence length (`0.1..60` seconds).
fn parse_silence_min(text: &str) -> Result<Option<f64>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.parse::<f64>() {
        Ok(value) if value.is_finite() && (0.1..=60.0).contains(&value) => Ok(Some(value)),
        _ => Err(tf("dub.invalidSilenceMin", &[&trimmed])),
    }
}

/// Parses the optional margin kept around each cut (`0..5` seconds).
fn parse_silence_margin(text: &str) -> Result<Option<f64>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    match trimmed.parse::<f64>() {
        Ok(value) if value.is_finite() && (0.0..=5.0).contains(&value) => Ok(Some(value)),
        _ => Err(tf("dub.invalidSilenceMargin", &[&trimmed])),
    }
}

/// Another stage report folded onto the whole pipeline's 0..1 bar.
fn overall_fraction(stage: &str, fraction: f32) -> f32 {
    let place = STAGES
        .iter()
        .position(|name| *name == stage)
        .unwrap_or(0);
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((place as f32 + fraction) / STAGES.len() as f32).clamp(0.0, 1.0)
}

/// What a stage is called in the interface.
fn stage_label(stage: &str) -> String {
    match stage {
        "fetch" => t("dub.stage.fetch"),
        "asr" => t("dub.stage.asr"),
        "fix" => t("dub.stage.fix"),
        "translate" => t("dub.stage.translate"),
        "tts" => t("dub.stage.tts"),
        "assemble" => t("dub.stage.assemble"),
        "subtitles" => t("dub.stage.subtitles"),
        "trim" => t("dub.stage.trim"),
        "burn" => t("dub.stage.burn"),
        "materials" => t("dub.stage.materials"),
        "covers" => t("dub.stage.covers"),
        other => other.to_owned(),
    }
}

/// What a [`COVER_THEMES`] row is called in the interface.
fn cover_theme_label(index: usize) -> String {
    match index {
        0 => t("dub.themeEditorialDark"),
        1 => t("dub.themeCleanLight"),
        2 => t("dub.themeTechGrid"),
        _ => t("dub.themeWarmCard"),
    }
}

/// What a [`SUBTITLE_LAYOUTS`] row is called in the interface.
fn subtitle_layout_label(index: usize) -> String {
    match index {
        0 => t("dub.subtitleLayoutOverlay"),
        _ => t("dub.subtitleLayoutBar"),
    }
}

/// What a doctor check is called in the interface.
fn doctor_check_label(name: &str) -> String {
    match name {
        "uv" => t("dub.check.uv"),
        "venv" => t("dub.check.venv"),
        "indextts" => t("dub.check.indextts"),
        "whisper" => t("dub.check.whisper"),
        "llm" => t("dub.check.llm"),
        "ffmpeg" => t("dub.check.ffmpeg"),
        "ffprobe" => t("dub.check.ffprobe"),
        other => other.to_owned(),
    }
}

/// Reveals a workdir or bundle path, with a panel-worded refusal.
fn reveal(path: &str, what: &str) -> Result<(), String> {
    let missing = match what {
        "bundle" => tf("dub.bundleMissing", &[&path]),
        _ => tf("dub.workdirMissing", &[&path]),
    };
    if !Path::new(path).exists() {
        return Err(missing);
    }
    platform::reveal(path).map_err(|error| tf("dub.revealFailed", &[&error]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stages_fold_monotonically_from_zero_to_one() {
        assert_eq!(overall_fraction("fetch", 0.0), 0.0);
        assert_eq!(overall_fraction("covers", 1.0), 1.0);
        let mut previous = -1.0_f32;
        for (index, stage) in STAGES.iter().enumerate() {
            let start = overall_fraction(stage, 0.0);
            let done = overall_fraction(stage, 1.0);
            assert!(start >= previous, "{stage} start {start} < {previous}");
            assert!(done > start);
            assert!((done - (index + 1) as f32 / STAGES.len() as f32).abs() < 1e-6);
            previous = done;
        }
        assert_eq!(overall_fraction("unknown", f32::NAN), 0.0);
    }

    #[test]
    fn reports_of_another_job_are_ignored() {
        let mut pane = DubPane::default();
        assert!(!pane.follows("dub-1"));
        pane.running = Some(Running {
            job: "dub-1".to_owned(),
        });
        assert!(pane.follows("dub-1"));
        assert!(!pane.follows("dub-2"));
        pane.running = None;
        assert!(!pane.follows("dub-1"));
    }

    #[test]
    fn log_tail_keeps_only_the_current_job_and_a_bounded_tail() {
        let mut pane = DubPane::default();
        pane.running = Some(Running {
            job: "dub-1".to_owned(),
        });
        for index in 0..10 {
            pane.push_log("dub-1", format!("line {index}"));
        }
        assert_eq!(pane.log.len(), LOG_LINES);
        assert_eq!(pane.log.front().map(String::as_str), Some("line 4"));
        assert_eq!(pane.log.back().map(String::as_str), Some("line 9"));
        pane.push_log("dub-2", "other".to_owned());
        assert_eq!(pane.log.back().map(String::as_str), Some("line 9"));
    }

    #[test]
    fn option_texts_validate_against_the_tool_contract() {
        let _language = crate::i18n::language_lock();
        assert_eq!(parse_cover_ratios("").unwrap(), None);
        assert_eq!(
            parse_cover_ratios(" 4:3, 3:4,4:3 ").unwrap(),
            Some(vec!["4:3".to_owned(), "3:4".to_owned()])
        );
        let bad_ratio = parse_cover_ratios("4:3,2:1").unwrap_err();
        assert!(bad_ratio.contains("2:1") && bad_ratio.contains("16:9"), "{bad_ratio}");

        assert_eq!(parse_force_stages("").unwrap(), None);
        assert_eq!(
            parse_force_stages("fix, tts").unwrap(),
            Some(vec!["fix".to_owned(), "tts".to_owned()])
        );
        let bad_stage = parse_force_stages("fix,nope").unwrap_err();
        assert!(bad_stage.contains("nope") && bad_stage.contains("materials"), "{bad_stage}");

        assert_eq!(parse_max_segments("").unwrap(), None);
        assert_eq!(parse_max_segments("3").unwrap(), Some(3));
        assert!(parse_max_segments("0").is_err());
        assert!(parse_max_segments("abc").is_err());

        assert_eq!(parse_bgm_gain("").unwrap(), None);
        assert_eq!(parse_bgm_gain("0.45").unwrap(), Some(0.45));
        assert!(parse_bgm_gain("1.5").is_err());
        assert!(parse_bgm_gain("nan").is_err());

        assert_eq!(parse_emo_alpha("").unwrap(), None);
        assert_eq!(parse_emo_alpha("0").unwrap(), Some(0.0));
        assert!(parse_emo_alpha("-0.1").is_err());

        assert_eq!(parse_silence_db("").unwrap(), None);
        assert_eq!(parse_silence_db("-40").unwrap(), Some(-40.0));
        assert!(parse_silence_db("1").is_err());
        assert!(parse_silence_db("bad").is_err());
        assert_eq!(parse_silence_min("1").unwrap(), Some(1.0));
        assert!(parse_silence_min("0").is_err());
        assert_eq!(parse_silence_margin("0.15").unwrap(), Some(0.15));
        assert!(parse_silence_margin("6").is_err());

        assert_eq!(subtitle_layout_label(0), t("dub.subtitleLayoutOverlay"));
        assert_eq!(subtitle_layout_label(1), t("dub.subtitleLayoutBar"));
    }

    #[test]
    fn doctor_report_is_formatted_with_translated_check_names() {
        let _language = crate::i18n::language_lock();
        let mut pane = DubPane::default();
        assert_eq!(pane.doctor_text(), "");
        pane.doctor = Some(Ok(DoctorReport {
            ok: false,
            checks: vec![
                concat_api::concat_dub::DoctorCheck {
                    name: "indextts".to_owned(),
                    ok: false,
                    detail: "missing D:\\IndexTTS".to_owned(),
                },
                concat_api::concat_dub::DoctorCheck {
                    name: "custom".to_owned(),
                    ok: true,
                    detail: "fine".to_owned(),
                },
            ],
        }));
        let text = pane.doctor_text();
        assert!(text.contains("indextts") || text.contains("IndexTTS"), "{text}");
        assert!(text.contains("missing D:\\IndexTTS"), "{text}");
        assert!(text.contains("custom: fine"), "{text}");
        assert!(text.lines().count() == 2, "{text}");
    }

    #[test]
    fn job_ids_are_unique_and_bridge_safe() {
        let a = next_job_id();
        let b = next_job_id();
        assert_ne!(a, b);
        for id in [a, b] {
            assert!(!id.is_empty());
            assert!(id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte)));
        }
    }

    #[test]
    fn source_must_be_a_file_or_an_http_url() {
        let _language = crate::i18n::language_lock();
        assert!(validate_source("   ").is_err());
        assert!(validate_source("https://example.com/v").is_ok());
        assert!(validate_source("http://example.com/v").is_ok());
        assert!(validate_source("C:\\does\\not\\exist.mp4").is_err());
        assert!(validate_source(env!("CARGO_MANIFEST_DIR")).is_err());
        // `CARGO_MANIFEST_DIR` is a directory, not a media file.
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
        assert!(validate_source(file).is_ok());
    }
}
