// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Thin bridge crate supervising the videodub external subprocess.
//!
//! videodub is an external Python toolchain powered by `uv` and IndexTTS-2.5.
//! This crate manages:
//! - Preflight detection of `uv` and the `tools/videodub` project directory.
//! - Mapping strongly typed requests to `dub.py run` command line arguments.
//! - Child process execution with `CREATE_NO_WINDOW` on Windows and process group on Unix.
//! - Streaming JSONL progress events and stderr ring buffering.
//! - Cancellation by killing the process tree (`taskkill /T /F` on Windows, process group kill on Unix).
//! - Reading `summary.json` on successful exit (exit code 0).
//! - Synchronous execution of `dub.py export-bundle`.

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf, absolute};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use concat_host::jobs::SingleFlight;
use serde::{Deserialize, Serialize};

/// Preflight information discovered before launching videodub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preflight {
    /// Path or command name to invoke uv.
    pub uv_exe: PathBuf,
    /// Absolute path to the tools/videodub directory containing dub.py.
    pub project_dir: PathBuf,
}

/// Request parameters for running videodub.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DubRequest {
    /// Source media path or supported URL (e.g. YouTube, Bilibili).
    pub source: String,
    /// Trusted working root. Concurrent hostile modification is not protected against.
    pub work_root: PathBuf,
    /// Existing run directory to resume, confined to work_root and free of links.
    #[serde(default)]
    pub resume_workdir: Option<PathBuf>,
    /// Target language code (e.g. "ZH", "EN", "JA").
    #[serde(default)]
    pub lang: Option<String>,
    /// Source language code for ASR (e.g. "en").
    #[serde(default)]
    pub src_lang: Option<String>,
    /// faster-whisper ASR model name.
    #[serde(default)]
    pub asr_model: Option<String>,
    /// Emotion prompt strength between 0.0 and 1.0.
    #[serde(default)]
    pub emo_alpha: Option<f64>,
    /// Background music gain between 0.0 and 1.0.
    #[serde(default)]
    pub bgm_gain: Option<f64>,
    /// Skip background music separation and use voice only.
    #[serde(default)]
    pub no_bgm: Option<bool>,
    /// Burn Chinese subtitles into the final video.
    #[serde(default)]
    pub burn_sub: Option<bool>,
    /// Layout for burned subtitles: `overlay` (default) or `bar` (bottom black bar).
    #[serde(default)]
    pub subtitle_layout: Option<String>,
    /// Browser name to load cookies from for yt-dlp (e.g. "chrome", "edge").
    #[serde(default)]
    pub cookies_from_browser: Option<String>,
    /// Timestamp (in seconds) of the video frame used for cover generation.
    #[serde(default)]
    pub cover_time: Option<f64>,
    /// Cover visual theme choice.
    #[serde(default)]
    pub cover_theme: Option<String>,
    /// List of aspect ratios for cover generation (e.g. ["4:3", "3:4"]).
    #[serde(default)]
    pub cover_ratios: Option<Vec<String>>,
    /// Skip title, description, and cover generation.
    #[serde(default)]
    pub no_materials: Option<bool>,
    /// Skip LLM segment repair stage.
    #[serde(default)]
    pub no_segment_fix: Option<bool>,
    /// Stages to force re-running (e.g. ["fix", "tts"]).
    #[serde(default)]
    pub force_stage: Option<Vec<String>>,
    /// Ignore all caches and force a complete rerun.
    #[serde(default)]
    pub force: Option<bool>,
    /// Cut long internal silences from the voice track after assembly.
    #[serde(default)]
    pub trim_silence: Option<bool>,
    /// Voice-track silence threshold in dBFS.
    #[serde(default)]
    pub silence_db: Option<f64>,
    /// Minimum silence length in seconds to cut.
    #[serde(default)]
    pub silence_min: Option<f64>,
    /// Seconds of speech kept around each cut.
    #[serde(default)]
    pub silence_margin: Option<f64>,
    /// Only synthesize the first N speech segments.
    #[serde(default)]
    pub max_segments: Option<u32>,
    /// Maximum video download height.
    #[serde(default)]
    pub max_height: Option<u32>,
}

/// A parsed stage event emitted by the videodub pipeline.
#[derive(Debug, Clone, PartialEq)]
pub struct DubStage {
    /// Stage name (e.g. "fetch", "asr", "fix", "translate", "tts", "assemble", "subtitles", "burn", "materials", "covers").
    pub name: String,
    /// Estimated progress fraction from 0.0 to 1.0.
    pub fraction: f32,
    /// Absolute working directory reported for this run.
    pub workdir: PathBuf,
}

/// Structured summary information read from `<workdir>/summary.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DubSummary {
    /// Absolute path to the output media (final.mp4 or final.mp3).
    pub output: String,
    /// Path to the Chinese subtitle file (subs/zh.srt).
    pub subtitles_zh: String,
    /// Path to the bilingual subtitle file (subs/bilingual.srt).
    pub subtitles_bilingual: String,
    /// Extracted or generated video title.
    pub title: String,
    /// Path to the working directory.
    pub workdir: String,
    /// Path to summary.json itself.
    pub summary: String,
    /// Raw JSON object representation of summary.json.
    pub raw: serde_json::Value,
}

/// Terminal outcome of a dubbing job.
#[derive(Debug, Clone)]
pub enum DubOutcome {
    /// The job completed successfully with summary details.
    Done(DubSummary),
    /// The job failed with an explanatory error message.
    Failed(String),
    /// The job was cancelled.
    Cancelled,
}

/// Machine-readable event lines written by videodub `--events`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "event")]
pub enum PipelineEvent {
    /// Root working directory chosen for this run.
    #[serde(rename = "work")]
    Work {
        /// Absolute working directory reported by videodub.
        path: String,
    },
    /// Stage transition event.
    #[serde(rename = "stage")]
    Stage {
        /// Pipeline stage name.
        name: String,
        /// `start` or `done`.
        state: String,
        /// Elapsed seconds, present on completion.
        #[serde(default)]
        seconds: Option<f64>,
    },
    /// Successful completion event with final output path.
    #[serde(rename = "done")]
    Done {
        /// Absolute path to the final media, reported after writing summary.json.
        path: String,
    },
}

/// Parses a single JSON line from the events JSONL stream.
pub fn parse_event(line: &str) -> Option<PipelineEvent> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    serde_json::from_str::<PipelineEvent>(trimmed).ok()
}

/// Machine-readable environment checks from `dub.py doctor --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorCheck {
    /// Stable check name (e.g. `uv`, `indextts`, `llm`).
    pub name: String,
    /// Whether the check passed.
    pub ok: bool,
    /// Paths, model name or the missing piece in words.
    pub detail: String,
}

/// The whole doctor report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoctorReport {
    /// True when every required dependency passed.
    pub ok: bool,
    /// One entry per check.
    pub checks: Vec<DoctorCheck>,
}

/// Runs `dub.py doctor --json` for the project and parses its report. A
/// direct `.venv` interpreter is used when present; otherwise `uv run
/// --no-sync` is tried so opening the panel never starts a first sync.
pub fn diagnose(uv_exe: &Path, project: &Path) -> Result<DoctorReport, String> {
    let direct = [
        project.join(".venv").join("Scripts").join("python.exe"),
        project.join(".venv").join("bin").join("python"),
    ];
    let mut cmd = if let Some(python) = direct.iter().find(|path| path.is_file()) {
        let mut cmd = quiet_command(argv_path(python));
        cmd.arg("dub.py");
        cmd
    } else {
        let mut cmd = quiet_command(argv_path(uv_exe));
        cmd.args(["run", "--no-sync", "--directory"])
            .arg(argv_path(project))
            .args(["python", "dub.py"]);
        cmd
    };
    let output = cmd
        .args(["doctor", "--json"])
        .current_dir(argv_path(project))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|error| format!("failed to run videodub doctor: {error}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    match serde_json::from_str::<DoctorReport>(stdout.trim()) {
        Ok(report) => Ok(report),
        Err(parse_error) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let detail = stderr
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .unwrap_or_default();
            if output.status.success() {
                Err(format!("invalid videodub doctor report: {parse_error}"))
            } else {
                Err(format!(
                    "videodub doctor exited with {}: {detail}",
                    output.status
                ))
            }
        }
    }
}

/// Converts a pipeline event into a consumer-facing stage progress update.
pub fn stage_from_event(event: &PipelineEvent, workdir: &Path) -> Option<DubStage> {
    match event {
        PipelineEvent::Stage { name, state, .. } => {
            let fraction = match state.as_str() {
                "start" => 0.0,
                "done" => 1.0,
                _ => return None,
            };
            Some(DubStage {
                name: name.clone(),
                fraction,
                workdir: workdir.to_owned(),
            })
        }
        _ => None,
    }
}

/// Preflights the execution environment, finding `uv` and `tools/videodub`.
pub fn preflight(custom_config_dir: Option<&Path>) -> Result<Preflight, String> {
    let uv_exe = find_uv(
        std::env::var_os("CONCAT_UV").as_deref().map(Path::new),
        Path::new("uv"),
    )?;
    let project_dir = find_project(custom_config_dir)?;
    Ok(Preflight {
        uv_exe,
        project_dir,
    })
}

fn find_uv(configured: Option<&Path>, fallback: &Path) -> Result<PathBuf, String> {
    for path in configured.into_iter().chain([fallback]) {
        let path = if path.is_file() || path.components().count() > 1 {
            match absolute(path) {
                Ok(path) => path,
                Err(_) => continue,
            }
        } else {
            path.to_owned()
        };
        if quiet_command(&path)
            .arg("--version")
            .output()
            .is_ok_and(|out| out.status.success())
        {
            return Ok(path);
        }
    }
    Err("uv was not found on PATH; install uv or set CONCAT_UV".to_string())
}

fn quiet_command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

fn find_project(custom_config_dir: Option<&Path>) -> Result<PathBuf, String> {
    let configured = std::env::var_os("CONCAT_DUB_PROJECT").map(PathBuf::from);
    let config_dir = custom_config_dir
        .map(Path::to_owned)
        .or_else(|| std::env::var_os("CONCAT_DUB_CONFIG").map(PathBuf::from));
    let config_tool = config_dir.map(|dir| dir.join("dubbing/tool"));
    let beside_exe = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("tools/videodub")));
    let repo = cfg!(debug_assertions)
        .then(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tools/videodub"));
    project_from_candidates(
        [configured, config_tool, beside_exe, repo]
            .into_iter()
            .flatten(),
    )
}

fn project_from_candidates(
    candidates: impl IntoIterator<Item = PathBuf>,
) -> Result<PathBuf, String> {
    candidates
        .into_iter()
        .filter_map(|path| absolute(path).ok())
        .find(|path| verify_project_dir(path))
        .ok_or_else(|| "tools/videodub was not found; set CONCAT_DUB_PROJECT to its folder".into())
}

fn verify_project_dir(path: &Path) -> bool {
    path.join("dub.py").is_file() && path.join("pyproject.toml").is_file()
}

/// Converts a verified internal path to the ordinary Windows spelling expected by
/// Python, PowerShell and ffmpeg. Boundary checks keep using the canonical path.
fn argv_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        let verbatim: Vec<u16> = "\\\\?\\".encode_utf16().collect();
        if wide.starts_with(&verbatim) {
            let unc: Vec<u16> = "\\\\?\\UNC\\".encode_utf16().collect();
            if wide.starts_with(&unc) {
                let mut normal: Vec<u16> = "\\\\".encode_utf16().collect();
                normal.extend_from_slice(&wide[unc.len()..]);
                return PathBuf::from(OsString::from_wide(&normal));
            }
            return PathBuf::from(OsString::from_wide(&wide[verbatim.len()..]));
        }
    }
    path.to_owned()
}

/// Builds the argument list for `dub.py run` given a request and events file path.
pub fn build_run_args(req: &DubRequest, events_file: &Path) -> Vec<String> {
    let mut args = vec![
        "run".to_string(),
        req.source.clone(),
        "--work-root".to_string(),
        argv_path(&req.work_root).to_string_lossy().to_string(),
        "--events".to_string(),
        argv_path(events_file).to_string_lossy().to_string(),
    ];

    if let Some(ref lang) = req.lang {
        args.push("--lang".to_string());
        args.push(lang.clone());
    }
    if let Some(ref src_lang) = req.src_lang {
        args.push("--src-lang".to_string());
        args.push(src_lang.clone());
    }
    if let Some(ref asr_model) = req.asr_model {
        args.push("--asr-model".to_string());
        args.push(asr_model.clone());
    }
    if let Some(emo_alpha) = req.emo_alpha {
        args.push("--emo-alpha".to_string());
        args.push(format!("{emo_alpha}"));
    }
    if let Some(bgm_gain) = req.bgm_gain {
        args.push("--bgm-gain".to_string());
        args.push(format!("{bgm_gain}"));
    }
    if req.no_bgm == Some(true) {
        args.push("--no-bgm".to_string());
    }
    if req.burn_sub == Some(true) {
        args.push("--burn-sub".to_string());
    }
    if let Some(ref layout) = req.subtitle_layout {
        args.push("--subtitle-layout".to_string());
        args.push(layout.clone());
    }
    if let Some(ref cookies) = req.cookies_from_browser {
        args.push("--cookies-from-browser".to_string());
        args.push(cookies.clone());
    }
    if let Some(cover_time) = req.cover_time {
        args.push("--cover-time".to_string());
        args.push(format!("{cover_time}"));
    }
    if let Some(ref cover_theme) = req.cover_theme {
        args.push("--cover-theme".to_string());
        args.push(cover_theme.clone());
    }
    if let Some(ref ratios) = req.cover_ratios {
        if !ratios.is_empty() {
            args.push("--cover-ratios".to_string());
            args.push(ratios.join(","));
        }
    }
    if req.no_materials == Some(true) {
        args.push("--no-materials".to_string());
    }
    if req.no_segment_fix == Some(true) {
        args.push("--no-segment-fix".to_string());
    }
    if let Some(ref stages) = req.force_stage {
        if !stages.is_empty() {
            args.push("--force-stage".to_string());
            args.push(stages.join(","));
        }
    }
    if req.force == Some(true) {
        args.push("--force".to_string());
    }
    if req.trim_silence == Some(true) {
        args.push("--trim-silence".to_string());
    }
    if let Some(silence_db) = req.silence_db {
        args.push("--silence-db".to_string());
        args.push(format!("{silence_db}"));
    }
    if let Some(silence_min) = req.silence_min {
        args.push("--silence-min".to_string());
        args.push(format!("{silence_min}"));
    }
    if let Some(silence_margin) = req.silence_margin {
        args.push("--silence-margin".to_string());
        args.push(format!("{silence_margin}"));
    }
    if let Some(max_segments) = req.max_segments {
        args.push("--max-segments".to_string());
        args.push(format!("{max_segments}"));
    }
    if let Some(max_height) = req.max_height {
        args.push("--max-height".to_string());
        args.push(format!("{max_height}"));
    }

    args
}

/// Builds the argument list for `dub.py export-bundle`.
pub fn build_bundle_args(workdir: &Path) -> Vec<String> {
    vec![
        "export-bundle".to_string(),
        argv_path(workdir).to_string_lossy().to_string(),
    ]
}

#[derive(Deserialize)]
struct SummaryFields {
    workdir: String,
    title: String,
    #[serde(rename = "final")]
    output: String,
    subtitles: SubtitleFiles,
    tts_failed: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct SubtitleFiles {
    zh: String,
    bilingual: String,
}

fn read_summary(work_root: &Path, expected_workdir: &Path, events: &Events) -> Result<DubSummary, String> {
    let (Some(workdir), Some(done)) = (&events.workdir, &events.done) else {
        return Err("process exited successfully without work and done events".into());
    };
    let root = fs::canonicalize(work_root).map_err(|e| format!("invalid work root: {e}"))?;
    let work = fs::canonicalize(workdir).map_err(|e| format!("invalid work event path: {e}"))?;
    if !workdir.is_absolute() || !work.is_dir() || !work.starts_with(&root) || work != expected_workdir {
        return Err("work event path is not an absolute directory under the work root".into());
    }
    let summary_path = workdir.join("summary.json");
    let mut file = File::open(&summary_path)
        .map_err(|e| format!("failed to open {}: {e}", summary_path.display()))?;
    let raw: serde_json::Value = serde_json::from_reader(&mut file)
        .map_err(|e| format!("failed to parse {}: {e}", summary_path.display()))?;
    let summary: SummaryFields = SummaryFields::deserialize(&raw)
        .map_err(|e| format!("invalid {}: {e}", summary_path.display()))?;
    if !summary.tts_failed.is_empty() {
        return Err(format!(
            "summary reports failed TTS segments: {:?}",
            summary.tts_failed
        ));
    }
    if !Path::new(&summary.workdir).is_absolute()
        || fs::canonicalize(&summary.workdir).ok().as_ref() != Some(&work)
    {
        return Err("summary workdir does not match the work event".into());
    }
    let artifact = |path: &str| -> Result<PathBuf, String> {
        let file = fs::canonicalize(path).ok().filter(|file| {
            Path::new(path).is_absolute() && file.starts_with(&work) && file.is_file()
        });
        file.ok_or_else(|| {
            format!("summary artifact is not a file under the work directory: {path}")
        })
    };
    if !done.is_absolute()
        || fs::canonicalize(done).ok().as_ref() != Some(&artifact(&summary.output)?)
    {
        return Err("summary output does not match the done event".into());
    }
    artifact(&summary.subtitles.zh)?;
    artifact(&summary.subtitles.bilingual)?;

    Ok(DubSummary {
        output: summary.output,
        subtitles_zh: summary.subtitles.zh,
        subtitles_bilingual: summary.subtitles.bilingual,
        title: summary.title,
        workdir: summary.workdir,
        summary: summary_path.to_string_lossy().into_owned(),
        raw,
    })
}

fn dub_command(uv_exe: &Path, project: &Path) -> Command {
    let mut cmd = quiet_command(argv_path(uv_exe));
    cmd.args(["run", "--directory"])
        .arg(argv_path(project))
        .args(["python", "dub.py"])
        .current_dir(argv_path(project))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("PYTHONUNBUFFERED", "1")
        .env("PYTHONIOENCODING", "utf-8");
    cmd
}

// Windows 8+ supports nested jobs, so assigning a suspended child works even
// when Concat itself runs inside a job. If binding is refused, the child is
// terminated instead of being left running outside our cancellation control.
#[cfg(windows)]
mod windows_job {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;
    type Handle = *mut c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(a: Handle, name: *const u16) -> Handle;
        fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
        fn TerminateJobObject(job: Handle, code: u32) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
        fn QueryInformationJobObject(job: Handle, class: u32, info: *mut c_void, len: u32, ret: *mut u32) -> i32;
    }
    #[link(name = "ntdll")]
    unsafe extern "system" { fn NtResumeProcess(process: Handle) -> i32; }
    pub struct Job(Handle);
    unsafe impl Send for Job {}
    impl Job {
        pub fn bind(child: &mut Child) -> Result<Self, String> {
            unsafe {
                let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
                if job.is_null() { let _ = child.kill(); let _ = child.wait(); return Err(format!("create Job Object: {}", io::Error::last_os_error())); }
                let result = Self(job);
                if AssignProcessToJobObject(job, child.as_raw_handle() as Handle) == 0 {
                    let error = io::Error::last_os_error(); let _ = child.kill(); let _ = child.wait();
                    return Err(format!("cannot bind process to Job Object (nested job refused?): {error}"));
                }
                if NtResumeProcess(child.as_raw_handle() as Handle) < 0 {
                    let _ = TerminateJobObject(job, 1); let _ = child.wait();
                    return Err("cannot resume Job Object process".into());
                }
                Ok(result)
            }
        }
        pub fn terminate(&self) -> Result<(), String> {
            if unsafe { TerminateJobObject(self.0, 1) } == 0 { return Err(format!("terminate Job Object: {}", io::Error::last_os_error())); }
            self.wait_empty()
        }
        pub fn is_empty(&self) -> Result<bool, String> {
            #[repr(C)] struct Accounting { total_user: i64, total_kernel: i64, period_user: i64, period_kernel: i64, faults: u32, total: u32, active: u32, terminated: u32 }
            let mut info: Accounting = unsafe { std::mem::zeroed() };
            if unsafe { QueryInformationJobObject(self.0, 1, &mut info as *mut _ as Handle, std::mem::size_of::<Accounting>() as u32, std::ptr::null_mut()) } == 0 { return Err(format!("query Job Object: {}", io::Error::last_os_error())); }
            Ok(info.active == 0)
        }
        pub fn wait_empty(&self) -> Result<(), String> {
            while !self.is_empty()? { thread::sleep(Duration::from_millis(50)); }
            Ok(())
        }
    }
    impl Drop for Job { fn drop(&mut self) { unsafe { TerminateJobObject(self.0, 1); CloseHandle(self.0); } } }
}

#[cfg_attr(windows, allow(dead_code))]
fn kill_process_tree(pid: u32) -> Result<(), String> {
    #[cfg(windows)]
    {
        let output = quiet_command("taskkill.exe")
            .args(["/T", "/F", "/PID", &pid.to_string()])
            .output()
            .map_err(|e| format!("could not run taskkill: {e}"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(format!(
                "taskkill {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ))
        }
    }
    #[cfg(unix)]
    {
        let group = format!("-{pid}");
        let signal = |name| {
            Command::new("/bin/kill")
                .args(["-s", name, "--", &group])
                .output()
                .is_ok_and(|out| out.status.success())
        };
        let term_sent = signal("TERM");
        thread::sleep(Duration::from_secs(2));
        // The leader has not been reaped yet, so its group id cannot be reused.
        if signal("KILL") || term_sent {
            Ok(())
        } else {
            Err(format!("could not signal process group {pid}"))
        }
    }
    #[cfg(not(any(windows, unix)))]
    {
        Err(format!(
            "process tree termination is not supported for PID {pid}"
        ))
    }
}

fn stop_child(
    child: &mut Child,
    pid: u32,
    kill_tree: impl FnOnce(u32) -> Result<(), String>,
) -> Result<(), String> {
    let killed = kill_tree(pid);
    if killed.is_err() {
        // Reap the root even if tree termination failed, but don't report a successful cancel.
        if child
            .try_wait()
            .map_err(|e| format!("failed to poll uv child after tree kill failure: {e}"))?
            .is_none()
        {
            child.kill().map_err(|e| {
                format!(
                    "{}; failed to kill uv child: {e}",
                    killed.as_ref().unwrap_err()
                )
            })?;
        }
    }
    child
        .wait()
        .map_err(|e| format!("failed to reap uv child: {e}"))?;
    killed
}

/// Synchronously runs `dub.py export-bundle <workdir>`.
pub fn bundle(uv_exe: &Path, project: &Path, workdir: &Path) -> Result<PathBuf, String> {
    let workdir = absolute(workdir).map_err(|e| format!("invalid bundle work directory: {e}"))?;
    let output = dub_command(uv_exe, project)
        .args(build_bundle_args(&workdir))
        .output()
        .map_err(|e| format!("failed to execute bundle command: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let last_line = stderr
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("bundle export failed");
        return Err(last_line.to_string());
    }

    let publish_path = workdir.join("publish.json");
    if publish_path.is_file() {
        Ok(publish_path)
    } else {
        Err(format!(
            "publish.json was not created at {}",
            publish_path.display()
        ))
    }
}

/// Reserve a new file even if a previous application instance used the same job ID.
fn new_events_file(root: &Path, job_id: &str) -> Result<PathBuf, String> {
    if job_id.is_empty()
        || !job_id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
    {
        return Err("invalid dubbing job ID".into());
    }
    let dir = confined_directory(root, "events")?;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!("{job_id}-{}-{n}.jsonl", std::process::id()));
        match File::create_new(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("failed to create {}: {e}", path.display())),
        }
    }
}

fn prepare_root(root: &Path) -> Result<PathBuf, String> {
    use std::path::Component;
    // Verbatim Windows paths expose `..` as a normal component.
    if root.components().any(|c| matches!(c, Component::ParentDir) || c.as_os_str() == "..") {
        return Err("work root contains a parent component".into());
    }
    let root = absolute(root).map_err(|e| format!("invalid work root: {e}"))?;
    let mut current = PathBuf::new();
    for component in root.components() {
        current.push(component.as_os_str());
        // A Windows prefix alone (including \\?\C:) is not a directory path.
        if matches!(component, Component::Prefix(_)) {
            continue;
        }
        match fs::symlink_metadata(&current) {
            Ok(meta) => {
                #[cfg(windows)]
                let link = {
                    use std::os::windows::fs::MetadataExt;
                    meta.file_attributes() & 0x400 != 0
                };
                #[cfg(not(windows))]
                let link = meta.file_type().is_symlink();
                if link { return Err(format!("work root contains a link: {}", current.display())); }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                match fs::create_dir(&current) {
                    Ok(()) => {},
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        return Err(format!("work root changed during creation: {}", current.display()));
                    }
                    Err(e) => return Err(format!("invalid work root: {e}")),
                }
            }
            Err(e) => return Err(format!("invalid work root: {e}")),
        }
    }
    fs::canonicalize(&root).map_err(|e| format!("invalid work root: {e}"))
}

fn confined_directory(root: &Path, name: &str) -> Result<PathBuf, String> {
    let root = fs::canonicalize(root).map_err(|e| format!("invalid work root: {e}"))?;
    let path = root.join(name);
    match fs::create_dir(&path) {
        Ok(()) => {},
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {},
        Err(e) => return Err(format!("failed to create {}: {e}", path.display())),
    }
    let resolved = fs::canonicalize(&path).map_err(|e| format!("invalid directory: {e}"))?;
    if !resolved.is_dir() || !resolved.starts_with(&root) || resolved == root {
        return Err("directory escapes work root".into());
    }
    Ok(resolved)
}

fn resume_directory(root: &Path, requested: &Path) -> Result<(PathBuf, File), String> {
    let path = absolute(requested).map_err(|e| e.to_string())?;
    if path.components().any(|c| matches!(c, std::path::Component::ParentDir) || c.as_os_str() == "..") {
        return Err("resume path contains parent component".into());
    }
    let work = fs::canonicalize(&path).map_err(|e| format!("invalid resume directory: {e}"))?;
    if !work.is_dir() || !work.starts_with(root) || work == root {
        return Err("resume directory is outside work root".into());
    }
    fn check(path: &Path) -> Result<(), String> {
        let meta = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let linked = { use std::os::windows::fs::MetadataExt; meta.file_attributes() & 0x400 != 0 };
        #[cfg(not(windows))]
        let linked = meta.file_type().is_symlink();
        if linked { return Err(format!("resume contains link: {}", path.display())); }
        if meta.is_dir() {
            for entry in fs::read_dir(path).map_err(|e| e.to_string())? {
                check(&entry.map_err(|e| e.to_string())?.path())?;
            }
        }
        Ok(())
    }
    let mut parent = path.as_path();
    loop {
        let meta = fs::symlink_metadata(parent).map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let linked = { use std::os::windows::fs::MetadataExt; meta.file_attributes() & 0x400 != 0 };
        #[cfg(not(windows))]
        let linked = meta.file_type().is_symlink();
        if linked { return Err("resume path contains link".into()); }
        if fs::canonicalize(parent).map_err(|e| e.to_string())? == root { break; }
        parent = parent.parent().ok_or("resume path must be under work root")?;
    }
    // Lock outside the run: it must not be replaced by the pipeline.
    let locks = confined_directory(root, "locks")?;
    let key = work.to_string_lossy();
    // Stable FNV-1a; collisions only cause a conservative Busy result.
    let hash = key.bytes().fold(14695981039346656037u64, |h, b| (h ^ u64::from(b)).wrapping_mul(1099511628211));
    let lock = File::options().read(true).write(true).create(true).open(locks.join(format!("{hash:016x}.lock"))).map_err(|e| e.to_string())?;
    lock.try_lock().map_err(|e| format!("Busy: resume directory is locked: {e}"))?;
    check(&work)?;
    Ok((work, lock))
}

fn prepare_workdir(root: &Path) -> Result<PathBuf, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = root.join(format!("run-{}-{n}", std::process::id()));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("failed to create {}: {e}", path.display())),
        }
    }
}

#[derive(Default)]
struct Events {
    offset: u64,
    workdir: Option<PathBuf>,
    done: Option<PathBuf>,
}

impl Events {
    fn drain(&mut self, path: &Path, progress: &mut impl FnMut(DubStage)) -> io::Result<()> {
        let mut file = File::open(path)?;
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::new(file);
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line)? != 0 {
            // A write can be split in the middle of a UTF-8 character. Retry it next poll.
            if !line.ends_with(b"\n") {
                break;
            }
            self.offset += line.len() as u64;
            if let Some(event) = std::str::from_utf8(&line).ok().and_then(parse_event) {
                match event {
                    PipelineEvent::Work { path } => {
                        self.workdir = Some(PathBuf::from(path));
                        self.done = None;
                    }
                    PipelineEvent::Done { path } if self.workdir.is_some() => {
                        self.done = Some(PathBuf::from(path));
                    }
                    _ if self.done.is_none() => {
                        if let Some(stage) = self
                            .workdir
                            .as_deref()
                            .and_then(|dir| stage_from_event(&event, dir))
                        {
                            progress(stage);
                        }
                    }
                    _ => {}
                }
            }
            line.clear();
        }
        Ok(())
    }
}

const TAIL_LINES: usize = 20;
const LINE_BYTES: u64 = 1024;

#[derive(Default)]
struct Tail {
    lines: VecDeque<String>,
    error: Option<String>,
}

impl Tail {
    fn record(&mut self, line: String) {
        if let Some((_, error)) = line.split_once("ERROR:") {
            self.error = Some(format!("ERROR:{error}"));
        }
        if self.lines.len() == TAIL_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }
}

fn drain_log(
    pipe: impl Read + Send + 'static,
    tail: Arc<Mutex<Tail>>,
    send: mpsc::Sender<String>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let mut reader = BufReader::new(pipe);
        let mut line = Vec::new();
        while (&mut reader)
            .take(LINE_BYTES)
            .read_until(b'\n', &mut line)
            .is_ok_and(|n| n != 0)
        {
            let mut text = String::from_utf8_lossy(&line).trim_end().to_owned();
            if line.len() as u64 == LINE_BYTES && !line.ends_with(b"\n") {
                text.push('…');
                // Drop the rest of this line without allocating for it.
                if reader.skip_until(b'\n').is_err() {
                    break;
                }
            }
            line.clear();
            if !text.is_empty() {
                log::info!("[videodub] {text}");
                let _ = send.send(text.clone());
                tail.lock().unwrap().record(text);
            }
        }
    })
}

fn finish_run(
    status: ExitStatus,
    tail: &Tail,
    summary: impl FnOnce() -> Result<DubSummary, String>,
) -> DubOutcome {
    if status.success() {
        return match summary() {
            Ok(summary) => DubOutcome::Done(summary),
            Err(error) => DubOutcome::Failed(error),
        };
    }
    let mut message = format!("videodub exited with {status}");
    if let Some(error) = &tail.error {
        message.push_str(": ");
        message.push_str(error);
    }
    for line in &tail.lines {
        message.push('\n');
        message.push_str(line);
    }
    DubOutcome::Failed(message)
}

#[derive(Debug)]
struct Running {
    job_id: String,
    pid: u32,
    cancel_flag: Arc<AtomicBool>,
}

/// The Dub service supervisor managing single-flight execution of videodub.
pub struct Dub {
    flight: Arc<SingleFlight>,
    running: Mutex<Option<Running>>,
}

impl Default for Dub {
    fn default() -> Self {
        Self {
            flight: Arc::new(SingleFlight::new()),
            running: Mutex::new(None),
        }
    }
}

impl Dub {
    /// Creates a new Dub service handle.
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Requests cancellation of the current job. The supervisor kills and reaps
    /// the process tree before reporting the outcome. Returns false if the job is not running.
    pub fn cancel(&self, job_id: &str) -> bool {
        let state = self.running.lock().unwrap();
        if let Some(running) = state.as_ref().filter(|running| running.job_id == job_id) {
            running.cancel_flag.store(true, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    /// Starts videodub and supervises it in a background thread. A second job
    /// is refused until this job has reaped the child and prepared its outcome.
    ///
    /// - `job_id`: Identifier using ASCII letters, digits, `_` or `-`.
    /// - `preflight`: Pre-discovered paths to uv and tools/videodub.
    /// - `req`: Dubbing request parameters.
    /// - `on_progress`: Callback invoked when pipeline stage events occur.
    /// - `on_done`: Callback invoked with the terminal outcome when the process exits.
    pub fn spawn<F, G>(
        self: &Arc<Self>,
        job_id: String,
        preflight: Preflight,
        req: DubRequest,
        on_progress: F,
        on_done: G,
    ) -> Result<(), String>
    where
        F: FnMut(DubStage) + Send + 'static,
        G: FnOnce(DubOutcome) + Send + 'static,
    {
        self.spawn_with_log(job_id, preflight, req, on_progress, |_| {}, on_done)
    }

    /// [`Dub::spawn`] with a callback for every non-empty stdout/stderr line
    /// as it is read. The lines are forwarded from the supervisor loop (about
    /// every 200 ms) and never replace the stderr tail kept for failures.
    pub fn spawn_with_log<F, G, L>(
        self: &Arc<Self>,
        job_id: String,
        preflight: Preflight,
        mut req: DubRequest,
        on_progress: F,
        on_log: L,
        on_done: G,
    ) -> Result<(), String>
    where
        F: FnMut(DubStage) + Send + 'static,
        G: FnOnce(DubOutcome) + Send + 'static,
        L: FnMut(String) + Send + 'static,
    {
        let mut running = self.running.lock().unwrap();
        let job_claim = self.flight.begin("dubbing")?;
        if Path::new(&req.source).is_file() {
            req.source = argv_path(
                &absolute(&req.source).map_err(|e| format!("invalid media path: {e}"))?,
            )
            .to_string_lossy()
            .into_owned();
        }
        req.work_root = prepare_root(&req.work_root)?;
        let requested = match &req.resume_workdir {
            Some(path) => path.clone(),
            None => prepare_workdir(&req.work_root)?,
        };
        let (workdir, resume_lock) = resume_directory(&req.work_root, &requested)?;
        let events_file = new_events_file(&req.work_root, &job_id)?;
        let mut cmd = dub_command(&preflight.uv_exe, &preflight.project_dir);
        cmd.args(build_run_args(&req, &events_file))
            .arg("--work-dir")
            .arg(argv_path(&workdir));
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000 | 0x0000_0004); // CREATE_NO_WINDOW | CREATE_SUSPENDED
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to spawn uv child process: {e}"))?;
        #[cfg(windows)]
        let job = windows_job::Job::bind(&mut child)?;
        *running = Some(Running {
            job_id,
            pid: child.id(),
            cancel_flag: job_claim.cancel_handle(),
        });
        drop(running);

        let this = Arc::clone(self);
        thread::spawn(move || {
            let _resume_lock = resume_lock;
            let outcome = this.supervise(
                child,
                &req.work_root,
                &events_file,
                &workdir,
                on_progress,
                on_log,
                #[cfg(windows)]
                |_| job.terminate(),
                #[cfg(not(windows))]
                kill_process_tree,
                #[cfg(windows)]
                || job.is_empty(),
                #[cfg(not(windows))]
                || Ok(true),
            );
            if let DubOutcome::Failed(error) = &outcome {
                log::warn!("[videodub] {error}");
            }
            drop(job_claim);
            on_done(outcome);
        });

        Ok(())
    }

    fn supervise(
        &self,
        mut child: Child,
        work_root: &Path,
        events_file: &Path,
        workdir: &Path,
        mut on_progress: impl FnMut(DubStage),
        mut on_log: impl FnMut(String),
        kill_tree: impl FnOnce(u32) -> Result<(), String>,
        tree_empty: impl Fn() -> Result<bool, String>,
    ) -> DubOutcome {
        let tail = Arc::new(Mutex::new(Tail::default()));
        let (log_tx, log_rx) = mpsc::channel::<String>();
        let mut logs = Vec::new();
        if let Some(pipe) = child.stdout.take() {
            logs.push(drain_log(pipe, Arc::clone(&tail), log_tx.clone()));
        }
        if let Some(pipe) = child.stderr.take() {
            logs.push(drain_log(pipe, Arc::clone(&tail), log_tx.clone()));
        }
        drop(log_tx);
        let mut events = Events::default();
        let mut events_error = None;
        let mut exited = None;
        let result = loop {
            let mut state = self.running.lock().unwrap();
            let running = state.as_ref().expect("child registered before supervision");
            // Check the flag and reap under one lock so an accepted cancel cannot race
            // `try_wait` and attempt to kill a PID that has already been reaped.
            if running.cancel_flag.load(Ordering::Relaxed) {
                let pid = state.take().unwrap().pid;
                drop(state);
                break Err(match stop_child(&mut child, pid, kill_tree) {
                    Ok(()) => DubOutcome::Cancelled,
                    Err(error) => DubOutcome::Failed(format!("failed to cancel dubbing: {error}")),
                });
            }
            match if let Some(status) = exited { Ok(Some(status)) } else { child.try_wait() } {
                Ok(None) => drop(state),
                Ok(Some(status)) => {
                    exited = Some(status);
                    match tree_empty() {
                        Ok(true) => { *state = None; break Ok(status); }
                        Ok(false) => drop(state),
                        Err(error) => {
                            let pid = state.take().unwrap().pid;
                            drop(state);
                            let stopped = stop_child(&mut child, pid, kill_tree);
                            break Err(DubOutcome::Failed(format!("failed to query process tree: {error}; cleanup: {stopped:?}")));
                        }
                    }
                }
                Err(error) => {
                    let pid = state.take().unwrap().pid;
                    drop(state);
                    let stopped = stop_child(&mut child, pid, kill_tree);
                    break Err(DubOutcome::Failed(match stopped {
                        Ok(()) => format!("failed to wait on uv child: {error}"),
                        Err(stop_error) => {
                            format!("failed to wait on uv child: {error}; {stop_error}")
                        }
                    }));
                }
            }
            if events_error.is_none() {
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| events.drain(events_file, &mut on_progress))) {
                    Ok(result) => events_error = result.err(),
                    Err(_) => {
                        let pid = self.running.lock().unwrap().take().unwrap().pid;
                        let stopped = stop_child(&mut child, pid, kill_tree);
                        return DubOutcome::Failed(format!("progress callback panicked; cleanup: {stopped:?}"));
                    }
                }
            }
            let logs_drained = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                while let Ok(line) = log_rx.try_recv() {
                    on_log(line);
                }
            }));
            if logs_drained.is_err() {
                let pid = self.running.lock().unwrap().take().unwrap().pid;
                let stopped = stop_child(&mut child, pid, kill_tree);
                return DubOutcome::Failed(format!("log callback panicked; cleanup: {stopped:?}"));
            }
            thread::sleep(Duration::from_millis(200));
        };

        // A descendant can still hold a pipe after uv exits. Don't wait indefinitely for EOF.
        let deadline = Instant::now() + Duration::from_millis(500);
        while logs.iter().any(|log| !log.is_finished()) && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
        for log in logs.into_iter().filter(JoinHandle::is_finished) {
            let _ = log.join();
        }
        let logs_drained = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            while let Ok(line) = log_rx.try_recv() {
                on_log(line);
            }
        }));
        if logs_drained.is_err() {
            return DubOutcome::Failed("log callback panicked".into());
        }
        let final_error = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| events.drain(events_file, &mut on_progress))) {
            Ok(result) => result.err(),
            Err(_) => return DubOutcome::Failed("progress callback panicked".into()),
        };
        let status = match result {
            Ok(status) => status,
            Err(outcome) => return outcome,
        };
        finish_run(status, &tail.lock().unwrap(), || {
            if let Some(error) = events_error.or(final_error) {
                return Err(format!("failed to read {}: {error}", events_file.display()));
            }
            read_summary(work_root, workdir, &events)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    #[test]
    fn test_parse_pipeline_events() {
        let work_line = r#"{"event":"work","path":"/tmp/work/demo"}"#;
        assert_eq!(
            parse_event(work_line),
            Some(PipelineEvent::Work {
                path: "/tmp/work/demo".to_string()
            })
        );

        let stage_start = r#"{"event":"stage","name":"fetch","state":"start"}"#;
        assert_eq!(
            parse_event(stage_start),
            Some(PipelineEvent::Stage {
                name: "fetch".to_string(),
                state: "start".to_string(),
                seconds: None
            })
        );
        let workdir = Path::new("/tmp/work/demo");
        let s1 = stage_from_event(&parse_event(stage_start).unwrap(), workdir).unwrap();
        assert_eq!(s1.name, "fetch");
        assert_eq!(s1.fraction, 0.0);

        let stage_done = r#"{"event":"stage","name":"fetch","state":"done","seconds":4.2}"#;
        let s2 = stage_from_event(&parse_event(stage_done).unwrap(), workdir).unwrap();
        assert_eq!(s2.name, "fetch");
        assert_eq!(s2.fraction, 1.0);
        assert_eq!(s2.workdir, workdir);

        let done_line = r#"{"event":"done","path":"/tmp/work/demo/final.mp4"}"#;
        assert_eq!(
            parse_event(done_line),
            Some(PipelineEvent::Done {
                path: "/tmp/work/demo/final.mp4".to_string()
            })
        );

        assert_eq!(parse_event("   \n"), None);
        assert_eq!(parse_event("not a json"), None);
    }

    #[test]
    fn test_build_run_args() {
        let req = DubRequest {
            source: "https://example.com/video".to_string(),
            work_root: PathBuf::from("/data/dubbing"),
            resume_workdir: None,
            lang: Some("ZH".to_string()),
            src_lang: Some("en".to_string()),
            asr_model: Some("large-v3".to_string()),
            emo_alpha: Some(0.6),
            bgm_gain: Some(0.5),
            no_bgm: Some(true),
            burn_sub: Some(true),
            subtitle_layout: Some("bar".to_string()),
            cookies_from_browser: Some("chrome".to_string()),
            cover_time: Some(12.5),
            cover_theme: Some("tech-grid".to_string()),
            cover_ratios: Some(vec!["4:3".to_string(), "3:4".to_string()]),
            no_materials: Some(false),
            no_segment_fix: Some(true),
            force_stage: Some(vec!["fix".to_string(), "tts".to_string()]),
            force: Some(true),
            trim_silence: Some(true),
            silence_db: Some(-38.0),
            silence_min: Some(1.2),
            silence_margin: Some(0.2),
            max_segments: Some(5),
            max_height: Some(720),
        };
        let events_path = PathBuf::from("/data/dubbing/events/job1.jsonl");
        let args = build_run_args(&req, &events_path);

        assert_eq!(args[0], "run");
        assert_eq!(args[1], "https://example.com/video");
        assert_eq!(args[2], "--work-root");
        assert_eq!(args[3], "/data/dubbing");
        assert_eq!(args[4], "--events");
        assert_eq!(args[5], "/data/dubbing/events/job1.jsonl");

        assert!(args.contains(&"--lang".to_string()));
        assert!(args.contains(&"ZH".to_string()));
        assert!(args.contains(&"--src-lang".to_string()));
        assert!(args.contains(&"en".to_string()));
        assert!(args.contains(&"--asr-model".to_string()));
        assert!(args.contains(&"large-v3".to_string()));
        assert!(args.contains(&"--no-bgm".to_string()));
        assert!(args.contains(&"--burn-sub".to_string()));
        assert!(args.windows(2).any(|args| args == ["--subtitle-layout", "bar"]));
        assert!(args.contains(&"--cookies-from-browser".to_string()));
        assert!(args.contains(&"chrome".to_string()));
        assert!(args.contains(&"--cover-theme".to_string()));
        assert!(args.contains(&"tech-grid".to_string()));
        assert!(args.contains(&"--cover-ratios".to_string()));
        assert!(args.contains(&"4:3,3:4".to_string()));
        assert!(args.contains(&"--no-segment-fix".to_string()));
        assert!(args.contains(&"--force-stage".to_string()));
        assert!(args.contains(&"fix,tts".to_string()));
        assert!(args.contains(&"--force".to_string()));
        assert!(args.contains(&"--trim-silence".to_string()));
        for pair in [
            ["--silence-db", "-38"],
            ["--silence-min", "1.2"],
            ["--silence-margin", "0.2"],
        ] {
            assert!(args.windows(2).any(|args| args == pair), "missing {pair:?}");
        }
        assert!(args.contains(&"--max-segments".to_string()));
        assert!(args.contains(&"5".to_string()));
        assert!(args.contains(&"--max-height".to_string()));
        assert!(args.contains(&"720".to_string()));
        for pair in [
            ["--emo-alpha", "0.6"],
            ["--bgm-gain", "0.5"],
            ["--cover-time", "12.5"],
        ] {
            assert!(args.windows(2).any(|args| args == pair));
        }
        assert!(args.contains(&"--force".into()));
        assert!(!args.contains(&"--no-materials".into()));
        assert!(!args.contains(&"--work-dir".into()));

        let default: DubRequest = serde_json::from_value(serde_json::json!({
            "source": req.source, "workRoot": req.work_root,
        }))
        .unwrap();
        assert_eq!(build_run_args(&default, &events_path), args[..6]);
    }

    #[test]
    fn test_build_bundle_args() {
        let workdir = PathBuf::from("/tmp/work/demo");
        let args = build_bundle_args(&workdir);
        assert_eq!(args, vec!["export-bundle", "/tmp/work/demo"]);
    }

    #[cfg(windows)]
    #[test]
    fn test_argv_paths_strip_verbatim_prefix() {
        assert_eq!(
            argv_path(Path::new(r"\\?\C:\data\dubbing")),
            PathBuf::from(r"C:\data\dubbing")
        );
        assert_eq!(
            argv_path(Path::new(r"\\?\UNC\server\share\dub")),
            PathBuf::from(r"\\server\share\dub")
        );
        let req: DubRequest = serde_json::from_value(serde_json::json!({
            "source": "https://example.com/video",
            "workRoot": r"\\?\C:\data\dubbing"
        }))
        .unwrap();
        let events = Path::new(r"\\?\C:\data\dubbing\events\j.jsonl");
        let args = build_run_args(&req, events);
        assert_eq!(args[3], r"C:\data\dubbing");
        assert_eq!(args[5], r"C:\data\dubbing\events\j.jsonl");
        assert!(args.iter().all(|arg| !arg.starts_with(r"\\?\")));
        assert_eq!(
            build_bundle_args(Path::new(r"\\?\C:\data\run")),
            vec!["export-bundle", r"C:\data\run"]
        );
        let cmd = dub_command(
            Path::new(r"\\?\C:\bin\uv.exe"),
            Path::new(r"\\?\C:\project"),
        );
        assert_eq!(
            cmd.get_program().to_string_lossy(),
            r"C:\bin\uv.exe"
        );
        let command_args: Vec<_> = cmd
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            command_args,
            ["run", "--directory", r"C:\project", "python", "dub.py"]
        );
        assert_eq!(
            cmd.get_current_dir().map(Path::to_path_buf),
            Some(PathBuf::from(r"C:\project"))
        );
    }

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let root = std::env::temp_dir();
            let stamp = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = root.join(format!("concat-dub-{}-{stamp}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn test_events_resume_split_utf8_and_never_reuse_job_log() {
        use std::io::Write;

        let dir = TestDir::new();
        let path = new_events_file(&dir.0, "j1").unwrap();
        let mut writer = fs::OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(writer, r#"{{"event":"work","path":"/work/demo"}}"#).unwrap();
        let stage = "{\"event\":\"stage\",\"name\":\"配音\",\"state\":\"start\"}\n";
        let split = stage.find('配').unwrap() + 1;
        writer.write_all(&stage.as_bytes()[..split]).unwrap();
        let mut events = Events::default();
        events
            .drain(&path, &mut |_| panic!("partial line parsed"))
            .unwrap();
        let second = new_events_file(&dir.0, "j1").unwrap();
        assert_ne!(path, second);
        assert_eq!(fs::metadata(second).unwrap().len(), 0);
        assert!(new_events_file(&dir.0, "../bad").is_err());

        writer.write_all(&stage.as_bytes()[split..]).unwrap();
        writeln!(
            writer,
            r#"{{"event":"done","path":"/work/demo/final.mp4"}}"#
        )
        .unwrap();
        let mut stages = Vec::new();
        for _ in 0..2 {
            events
                .drain(&path, &mut |stage| stages.push(stage))
                .unwrap();
        }
        assert_eq!(stages.len(), 1);
        assert_eq!(stages[0].name, "配音");
        assert_eq!(events.done, Some(PathBuf::from("/work/demo/final.mp4")));
    }

    fn summary_fixture(root: &Path) -> (Events, serde_json::Value) {
        let work = root.join("demo");
        fs::create_dir_all(work.join("subs")).unwrap();
        let output = work.join("final.mp4");
        let zh = work.join("subs/zh.srt");
        let bilingual = work.join("subs/bilingual.srt");
        for file in [&output, &zh, &bilingual] {
            fs::write(file, "fixture").unwrap();
        }
        let fields = serde_json::json!({
            "workdir": work, "final": output, "title": "Test Title",
            "subtitles": {"zh": zh, "bilingual": bilingual}, "tts_failed": [],
        });
        (
            Events {
                workdir: Some(work),
                done: Some(output),
                ..Events::default()
            },
            fields,
        )
    }

    #[test]
    fn test_summary_requires_fresh_matching_completion() {
        let dir = TestDir::new();
        let started = SystemTime::now();
        let (mut events, mut fields) = summary_fixture(&dir.0);
        let summary = events.workdir.as_ref().unwrap().join("summary.json");
        fs::write(&summary, fields.to_string()).unwrap();
        File::options()
            .write(true)
            .open(&summary)
            .unwrap()
            .set_modified(started - Duration::from_secs(60))
            .unwrap();
        let work = fs::canonicalize(events.workdir.as_ref().unwrap()).unwrap();
        assert!(read_summary(&dir.0, &work, &events).is_ok());

        let output = events.done.take().unwrap();
        assert!(
            read_summary(&dir.0, &work, &events)
                .unwrap_err()
                .contains("without work and done")
        );
        fs::write(&summary, fields.to_string()).unwrap();
        let other = output.with_file_name("other.mp4");
        fs::write(&other, "other").unwrap();
        events.done = Some(other);
        assert!(
            read_summary(&dir.0, &work, &events)
                .unwrap_err()
                .contains("does not match the done event")
        );

        events.done = Some(output);
        fields["tts_failed"] = serde_json::json!([3]);
        fs::write(&summary, fields.to_string()).unwrap();
        assert!(
            read_summary(&dir.0, &work, &events)
                .unwrap_err()
                .contains("failed TTS segments")
        );
    }

    #[test]
    fn fake_process() {
        let Ok(mode) = std::env::var("CONCAT_DUB_TEST_CHILD") else {
            return;
        };
        if mode == "success" {
            println!(r#"{{"event":"stage","name":"stdout-spoof","state":"start"}}"#);
            // More than a pipe buffer: not draining stdout would block the child.
            println!("{}", "x".repeat(256 * 1024));
        } else if mode == "failure" {
            eprintln!("ERROR: TTS failed for segments: 1,2");
            for i in 0..25 {
                eprintln!("detail {i}");
            }
            std::process::exit(7);
        } else if mode == "logs" {
            println!("log stdout line");
            eprintln!("log stderr line");
        } else if mode == "cancel" {
            thread::sleep(Duration::from_millis(200));
        }
    }

    fn fake_child(dub: &Dub, mode: &str, claim: &concat_host::jobs::Job) -> Child {
        let child = quiet_command(std::env::current_exe().unwrap())
            .args(["--exact", "tests::fake_process", "--nocapture"])
            .env("CONCAT_DUB_TEST_CHILD", mode)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        *dub.running.lock().unwrap() = Some(Running {
            job_id: "j1".into(),
            pid: child.id(),
            cancel_flag: claim.cancel_handle(),
        });
        child
    }

    #[test]
    fn test_supervisor_requires_zero_exit_and_uses_only_file_events() {
        let dub = Dub::new();
        let dir = TestDir::new();
        let claim = dub.flight.begin("dubbing").unwrap();
        let (events, fields) = summary_fixture(&dir.0);
        let work = events.workdir.unwrap();
        let summary = work.join("summary.json");
        fs::write(&summary, fields.to_string()).unwrap();
        let event_file = new_events_file(&dir.0, "j1").unwrap();
        fs::write(
            &event_file,
            format!(
                "{}\n{}\n{}\n",
                serde_json::json!({"event":"work", "path": work}),
                serde_json::json!({"event":"stage", "name":"fetch", "state":"start"}),
                serde_json::json!({"event":"done", "path": events.done}),
            ),
        )
        .unwrap();
        let mut stages = Vec::new();
        let outcome = dub.supervise(
            fake_child(&dub, "success", &claim),
            &dir.0,
            &event_file,
            &fs::canonicalize(&work).unwrap(),
            |stage| stages.push(stage),
            |_| {},
            |_| panic!("unexpected process kill"),
            || Ok(true),
        );
        let DubOutcome::Done(result) = outcome else {
            panic!("expected Done, got {outcome:?}")
        };
        assert_eq!(result.title, "Test Title");
        assert_eq!(result.raw, fields);
        assert_eq!(Path::new(&result.summary), summary);
        assert_eq!(stages.len(), 1);
        assert_eq!(stages[0].name, "fetch");
        assert_eq!(stages[0].workdir, work);
        assert!(!dub.cancel("j1"));

        // The same valid summary and events cannot override a failing exit status.
        let outcome = dub.supervise(
            fake_child(&dub, "failure", &claim),
            &dir.0,
            &event_file,
            &fs::canonicalize(&work).unwrap(),
            |stage| stages.push(stage),
            |_| {},
            |_| panic!("unexpected process kill"),
            || Ok(true),
        );
        let DubOutcome::Failed(message) = outcome else {
            panic!("expected Failed, got {outcome:?}")
        };
        assert!(message.contains("7"));
        assert!(message.contains("ERROR: TTS failed for segments: 1,2"));
        assert!(message.contains("detail 24"));
        assert!(!message.contains("detail 0\n"));
        assert!(message.lines().count() <= TAIL_LINES + 1);
        assert_eq!(stages.len(), 2, "failure must drain the final events");
    }

    #[cfg(windows)]
    #[test]
    fn rejects_existing_junction_outside_root() {
        let dir = TestDir::new();
        let outside = TestDir::new();
        let root = fs::canonicalize(&dir.0).unwrap();
        let old = prepare_workdir(&root).unwrap();
        let link = old.join("subs");
        let status = Command::new("cmd.exe").args(["/C", "mklink", "/J"])
            .arg(&link).arg(&outside.0).output().unwrap();
        assert!(status.status.success());
        let fresh = prepare_workdir(&root).unwrap();
        assert_ne!(old, fresh);
        assert!(!fresh.join("subs").exists());
        let nested_root = root.join("linked");
        let status = Command::new("cmd.exe").args(["/C", "mklink", "/J"])
            .arg(&nested_root).arg(&outside.0).output().unwrap();
        assert!(status.status.success());
        assert!(prepare_root(&nested_root.join("new")).is_err());
        // Construct the traversal before canonicalizing: joining `..` to a
        // verbatim Windows path can normalize it before prepare_root sees it.
        assert!(prepare_root(&dir.0.join("linked").join("..").join("new")).is_err());
        assert!(!outside.0.join("new").exists());
        fs::remove_dir(&nested_root).unwrap();
        fs::remove_dir(&link).unwrap();

        let events = root.join("events");
        let status = Command::new("cmd.exe").args(["/C", "mklink", "/J"])
            .arg(&events).arg(&outside.0).output().unwrap();
        assert!(status.status.success());
        assert!(new_events_file(&dir.0, "j1").is_err());
        assert_eq!(fs::read_dir(&outside.0).unwrap().count(), 0);
        fs::remove_dir(&events).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn spawn_passes_confined_workdir_and_rejects_stale_summary() {
        use std::sync::mpsc;
        let dir = TestDir::new();
        let root = fs::canonicalize(&dir.0).unwrap();
        let source = "https://example.com/..";
        let work = prepare_workdir(&root).unwrap();
        fs::write(work.join("summary.json"), "stale").unwrap();
        let normal = argv_path(&root);
        let script = normal.join("fake.ps1");
        fs::write(&script, format!(r#"
$arglist = $args
$work = $arglist[[array]::IndexOf($arglist, '--work-dir') + 1]
$events = $arglist[[array]::IndexOf($arglist, '--events') + 1]
foreach ($opt in @('--work-root','--work-dir','--events')) {{
    $value = $arglist[[array]::IndexOf($arglist, $opt) + 1]
    if ($value.StartsWith('\\?\')) {{
        [IO.File]::WriteAllText('{}', $value)
        exit 9
    }}
}}
$lines = @(
    (@{{event='work';path=$work}} | ConvertTo-Json -Compress)
    (@{{event='stage';name='tts';state='done'}} | ConvertTo-Json -Compress)
)
[System.IO.File]::WriteAllText($events, ($lines -join "`n") + "`n", [System.Text.UTF8Encoding]::new($false))
exit 7
"#, normal.join("verbatim-argv").display())).unwrap();
        let launcher = normal.join("fake.cmd");
        fs::write(&launcher, format!("@pwsh -NoProfile -File \"{}\" %*\r\n", script.display())).unwrap();
        let req: DubRequest = serde_json::from_value(serde_json::json!({"source":source,"workRoot":root})).unwrap();
        let (tx, rx) = mpsc::channel();
        let (progress_tx, progress_rx) = mpsc::channel();
        let dub = Dub::new();
        dub.spawn("j1".into(), Preflight { uv_exe: launcher, project_dir: normal.clone() }, req,
            move |s| { progress_tx.send(s).unwrap(); }, move |o| { tx.send(o).unwrap(); }).unwrap();
        let outcome = rx.recv_timeout(Duration::from_secs(15)).unwrap();
        assert!(matches!(outcome, DubOutcome::Failed(_)));
        assert!(!normal.join("verbatim-argv").exists());
        let stage = progress_rx.try_recv().unwrap_or_else(|e| panic!("missing progress: {e}; outcome: {outcome:?}"));
        assert_ne!(stage.workdir, work);
        assert_eq!(stage.name, "tts");
        assert_eq!(fs::read_to_string(work.join("summary.json")).unwrap(), "stale");
    }

    #[cfg(windows)]
    #[test]
    fn independent_instances_cannot_consume_each_others_summary() {
        use std::sync::mpsc;
        let dir = TestDir::new();
        let root = fs::canonicalize(&dir.0).unwrap();
        let script = root.join("concurrent.ps1");
        fs::write(&script, r#"
$work = $args[[array]::IndexOf($args, '--work-dir') + 1]
$events = $args[[array]::IndexOf($args, '--events') + 1]
$root = $args[[array]::IndexOf($args, '--work-root') + 1]
[Console]::Error.WriteLine("argv: $($args | ConvertTo-Json -Compress); events: $events; filename: $([IO.Path]::GetFileName($events))")
$id = if ([IO.Path]::GetFileName($events).StartsWith('a-')) { 'a' } else { 'b' }
[Console]::Error.WriteLine("selected id: $id")
[IO.File]::WriteAllText((Join-Path $root $id), $work)
$other = if ($id -eq 'a') { 'b' } else { 'a' }
$deadline = [DateTime]::UtcNow.AddSeconds(10)
while (!([IO.File]::Exists([IO.Path]::Combine($root, $other)))) { if ([DateTime]::UtcNow -gt $deadline) { exit 9 }; Start-Sleep -Milliseconds 20 }
if ($id -eq 'a') {
  New-Item -ItemType Directory (Join-Path $work 'subs') | Out-Null
  foreach ($f in @('final.mp4','subs/zh.srt','subs/bilingual.srt')) { [IO.File]::WriteAllText((Join-Path $work $f),'x') }
  $summary = @{workdir=$work;final=(Join-Path $work 'final.mp4');title='A';subtitles=@{zh=(Join-Path $work 'subs/zh.srt');bilingual=(Join-Path $work 'subs/bilingual.srt')};tts_failed=@()}
  [IO.File]::WriteAllText((Join-Path $work 'summary.json'), ($summary | ConvertTo-Json -Compress))
  [IO.File]::WriteAllText((Join-Path $root 'ready'), 'yes')
} else {
  while (!([IO.File]::Exists([IO.Path]::Combine($root, 'ready')))) { if ([DateTime]::UtcNow -gt $deadline) { exit 9 }; Start-Sleep -Milliseconds 20 }
}
$lines = @((@{event='work';path=$work}|ConvertTo-Json -Compress),(@{event='done';path=(Join-Path $work 'final.mp4')}|ConvertTo-Json -Compress))
[IO.File]::WriteAllText($events, ($lines -join "`n") + "`n", [Text.UTF8Encoding]::new($false))
"#).unwrap();
        let launcher = root.join("fake.cmd");
        fs::write(&launcher, format!("@pwsh -NoProfile -File \"{}\" %*\r\n", script.display())).unwrap();
        let req: DubRequest = serde_json::from_value(serde_json::json!({"source":"same", "workRoot":root})).unwrap();
        let preflight = Preflight { uv_exe: launcher, project_dir: root.clone() };
        let (tx, rx) = mpsc::channel();
        let a = Dub::new();
        let b = Dub::new();
        for (dub, id) in [(&a, "a"), (&b, "b")] {
            let tx = tx.clone();
            dub.spawn(id.into(), preflight.clone(), req.clone(), |_| {}, move |out| { tx.send((id, out)).unwrap(); }).unwrap();
        }
        let results: std::collections::HashMap<_, _> = (0..2).map(|_| rx.recv_timeout(Duration::from_secs(20)).unwrap()).collect();
        assert!(matches!(results["a"], DubOutcome::Done(_)), "a: {:?}; b: {:?}", results["a"], results["b"]);
        assert!(matches!(results["b"], DubOutcome::Failed(_)), "{:?}", results["b"]);
        assert_ne!(fs::read_to_string(root.join("a")).unwrap(), fs::read_to_string(root.join("b")).unwrap());
    }

    #[test]
    fn test_preflight_errors_without_mutating_environment() {
        let dir = TestDir::new();
        let missing = dir.0.join("missing-uv.exe");
        assert!(
            find_uv(Some(&dir.0), &missing)
                .unwrap_err()
                .contains("CONCAT_UV")
        );
        fs::write(dir.0.join("dub.py"), "").unwrap();
        assert!(
            project_from_candidates([dir.0.clone()])
                .unwrap_err()
                .contains("CONCAT_DUB_PROJECT")
        );
        fs::write(dir.0.join("pyproject.toml"), "").unwrap();
        assert_eq!(project_from_candidates([dir.0.clone()]).unwrap(), dir.0);
    }

    #[test]
    fn resume_lock_helper() {
        let Ok(path) = std::env::var("DUB_LOCK_TEST") else { return };
        let root = fs::canonicalize(&path).unwrap();
        assert!(resume_directory(&root, &root.join("run")).unwrap_err().contains("Busy"));
    }

    #[test]
    fn resume_is_cross_process_locked_and_rejects_links() {
        let dir = TestDir::new();
        let root = fs::canonicalize(&dir.0).unwrap();
        let work = root.join("run");
        fs::create_dir(&work).unwrap();
        fs::write(work.join("cache"), "keep").unwrap();
        let (_, lock) = resume_directory(&root, &work).unwrap();
        let status = quiet_command(std::env::current_exe().unwrap())
            .args(["--exact", "tests::resume_lock_helper"]).env("DUB_LOCK_TEST", &root).status().unwrap();
        assert!(status.success());
        drop(lock);
        assert!(resume_directory(&root, &work).is_ok());
        assert_eq!(fs::read_to_string(work.join("cache")).unwrap(), "keep");
        #[cfg(windows)] {
            let outside = TestDir::new();
            let link = work.join("linked");
            assert!(Command::new("cmd.exe").args(["/C", "mklink", "/J"]).arg(&link).arg(&outside.0).output().unwrap().status.success());
            assert!(resume_directory(&root, &work).is_err());
            fs::remove_dir(link).unwrap();
        }
    }

    #[cfg(windows)]
    fn process_running(pid: u32) -> bool {
        let Ok(output) = quiet_command("tasklist.exe")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
        else {
            return false;
        };
        let needle = format!("\"{pid}\"");
        String::from_utf8_lossy(&output.stdout)
            .split(',')
            .any(|field| field.trim() == needle)
    }

    #[cfg(windows)]
    struct TestProcessCleanup {
        dub: Arc<Dub>,
        job_id: String,
        child_pid_file: PathBuf,
        armed: bool,
    }

    #[cfg(windows)]
    impl TestProcessCleanup {
        fn disarm(&mut self) {
            self.armed = false;
        }
    }

    #[cfg(windows)]
    impl Drop for TestProcessCleanup {
        fn drop(&mut self) {
            if !self.armed {
                return;
            }
            let _ = self.dub.cancel(&self.job_id);
            let mut pids = Vec::new();
            if let Some(running) = self.dub.running.lock().unwrap().as_ref() {
                pids.push(running.pid);
            }
            if let Ok(text) = fs::read_to_string(&self.child_pid_file) {
                if let Ok(pid) = text.trim().parse::<u32>() {
                    pids.push(pid);
                }
            }
            for pid in pids {
                let _ = quiet_command("taskkill.exe")
                    .args(["/T", "/F", "/PID", &pid.to_string()])
                    .output();
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn real_tree_cancel_and_callback_panic() {
        use std::sync::mpsc;
        for panic_callback in [false, true] {
            let dir = TestDir::new();
            let root = fs::canonicalize(&dir.0).unwrap();
            let normal = argv_path(&root);
            let script = normal.join("parent.ps1");
            let descendant = normal.join("child.ps1");
            let ready = normal.join("ready");
            let marker = normal.join("survived");
            let child_pid = normal.join("child.pid");
            let child_stderr = normal.join("child.stderr");
            fs::write(&descendant, format!(
                "[IO.File]::WriteAllText('{}','ready'); Start-Sleep -Milliseconds 1200; [IO.File]::WriteAllText('{}','bad')",
                ready.display(),
                marker.display()
            )).unwrap();
            fs::write(&script, format!(r#"
$events = $args[[array]::IndexOf($args, '--events') + 1]
$work = $args[[array]::IndexOf($args, '--work-dir') + 1]
foreach ($opt in @('--work-root','--work-dir','--events')) {{
    $value = $args[[array]::IndexOf($args, $opt) + 1]
    if ($value.StartsWith('\\?\')) {{ exit 10 }}
}}
try {{
    $child = Start-Process pwsh -ArgumentList '-NoProfile','-File','"{}"' -PassThru -RedirectStandardError '{}' -ErrorAction Stop
}} catch {{
    [Console]::Error.WriteLine("start-process failed: $_")
    exit 11
}}
[IO.File]::WriteAllText('{}', [string]$child.Id)
$deadline = [DateTime]::UtcNow.AddSeconds(10)
while (!([IO.File]::Exists('{}'))) {{
    if ($child.HasExited) {{ [Console]::Error.WriteLine("child exited: $($child.ExitCode)"); exit 8 }}
    if ([DateTime]::UtcNow -gt $deadline) {{ [Console]::Error.WriteLine('timeout waiting for descendant'); exit 9 }}
    Start-Sleep -Milliseconds 20
}}
$lines = @((@{{event='work';path=$work}} | ConvertTo-Json -Compress),(@{{event='stage';name='tts';state='start'}} | ConvertTo-Json -Compress))
[IO.File]::WriteAllText($events, ($lines -join "`n") + "`n", [Text.UTF8Encoding]::new($false))
exit 0
"#, descendant.display(), child_stderr.display(), child_pid.display(), ready.display())).unwrap();
            let launcher = normal.join("fake.cmd");
            fs::write(&launcher, format!("@pwsh -NoProfile -File \"{}\" %*\r\n", script.display())).unwrap();
            let req: DubRequest = serde_json::from_value(serde_json::json!({"source":"https://example.com","workRoot":root})).unwrap();
            let (tx, rx) = mpsc::channel();
            let (progress_tx, progress_rx) = mpsc::channel();
            let dub = Dub::new();
            let mut cleanup = TestProcessCleanup {
                dub: Arc::clone(&dub),
                job_id: "tree".into(),
                child_pid_file: child_pid.clone(),
                armed: true,
            };
            dub.spawn("tree".into(), Preflight { uv_exe: launcher, project_dir: normal.clone() }, req,
                move |_| { progress_tx.send(()).unwrap(); if panic_callback { panic!("intentional"); } },
                move |outcome| { tx.send(outcome).unwrap(); }).unwrap();
            progress_rx.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|e| {
                let pid = dub.running.lock().unwrap().as_ref().map(|r| r.pid);
                let stderr = fs::read_to_string(&child_stderr);
                panic!("progress {e}; outcome {:?}; root pid {pid:?}; ready {}; child stderr {stderr:?}", rx.try_recv(), ready.exists());
            });
            assert!(ready.exists(), "descendant never became ready");
            if panic_callback {
                let outcome = rx.recv_timeout(Duration::from_secs(10)).unwrap();
                cleanup.disarm();
                assert!(matches!(outcome, DubOutcome::Failed(_)), "{outcome:?}");
            } else {
                let root_pid = dub.running.lock().unwrap().as_ref().unwrap().pid;
                let deadline = Instant::now() + Duration::from_secs(5);
                while process_running(root_pid) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(50));
                }
                assert!(!process_running(root_pid), "root process did not exit first");
                assert!(dub.cancel("tree"));
                let outcome = rx.recv_timeout(Duration::from_secs(10)).unwrap();
                cleanup.disarm();
                assert!(matches!(outcome, DubOutcome::Cancelled), "{outcome:?}");
            }
            assert!(!dub.cancel("tree"));
            thread::sleep(Duration::from_millis(1600));
            assert!(!marker.exists(), "descendant survived cleanup");
        }
    }

    #[cfg(windows)]
    #[test]
    fn real_tree_waits_for_descendant_before_normal_done() {
        use std::sync::mpsc;
        let dir = TestDir::new();
        let root = fs::canonicalize(&dir.0).unwrap();
        let normal = argv_path(&root);
        let script = normal.join("normal-parent.ps1");
        let descendant = normal.join("normal-child.ps1");
        let ready = normal.join("normal-ready");
        let marker = normal.join("normal-survived");
        let child_pid = normal.join("normal-child.pid");
        let child_stderr = normal.join("normal-child.stderr");
        fs::write(&descendant, format!(
            "[IO.File]::WriteAllText('{}','ready'); Start-Sleep -Milliseconds 1200; [IO.File]::WriteAllText('{}','done')",
            ready.display(),
            marker.display()
        )).unwrap();
        fs::write(&script, format!(r#"
$events = $args[[array]::IndexOf($args, '--events') + 1]
$work = $args[[array]::IndexOf($args, '--work-dir') + 1]
try {{
    $child = Start-Process pwsh -ArgumentList '-NoProfile','-File','"{}"' -PassThru -RedirectStandardError '{}' -ErrorAction Stop
}} catch {{
    [Console]::Error.WriteLine("start-process failed: $_")
    exit 11
}}
[IO.File]::WriteAllText('{}', [string]$child.Id)
$deadline = [DateTime]::UtcNow.AddSeconds(10)
while (!([IO.File]::Exists('{}'))) {{
    if ($child.HasExited) {{ exit 8 }}
    if ([DateTime]::UtcNow -gt $deadline) {{ [Console]::Error.WriteLine('timeout waiting for descendant'); exit 9 }}
    Start-Sleep -Milliseconds 20
}}
New-Item -ItemType Directory (Join-Path $work 'subs') -Force | Out-Null
foreach ($f in @('final.mp4','subs/zh.srt','subs/bilingual.srt')) {{ [IO.File]::WriteAllText((Join-Path $work $f),'x') }}
$final = Join-Path $work 'final.mp4'
$summary = @{{workdir=$work;final=$final;title='Tree';subtitles=@{{zh=(Join-Path $work 'subs/zh.srt');bilingual=(Join-Path $work 'subs/bilingual.srt')}};tts_failed=@()}}
[IO.File]::WriteAllText((Join-Path $work 'summary.json'), ($summary | ConvertTo-Json -Compress))
$lines = @((@{{event='work';path=$work}} | ConvertTo-Json -Compress),(@{{event='stage';name='tts';state='start'}} | ConvertTo-Json -Compress),(@{{event='done';path=$final}} | ConvertTo-Json -Compress))
[IO.File]::WriteAllText($events, ($lines -join "`n") + "`n", [Text.UTF8Encoding]::new($false))
exit 0
"#, descendant.display(), child_stderr.display(), child_pid.display(), ready.display())).unwrap();
        let launcher = normal.join("fake.cmd");
        fs::write(&launcher, format!("@pwsh -NoProfile -File \"{}\" %*\r\n", script.display())).unwrap();
        let req: DubRequest = serde_json::from_value(serde_json::json!({"source":"https://example.com","workRoot":root})).unwrap();
        let (tx, rx) = mpsc::channel();
        let (progress_tx, progress_rx) = mpsc::channel();
        let dub = Dub::new();
        let mut cleanup = TestProcessCleanup {
            dub: Arc::clone(&dub),
            job_id: "normal".into(),
            child_pid_file: child_pid.clone(),
            armed: true,
        };
        dub.spawn("normal".into(), Preflight { uv_exe: launcher, project_dir: normal.clone() }, req,
            move |_| { let _ = progress_tx.send(()); },
            move |outcome| { tx.send(outcome).unwrap(); }).unwrap();
        progress_rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let started = Instant::now();
        let outcome = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        cleanup.disarm();
        assert!(matches!(outcome, DubOutcome::Done(_)), "{outcome:?}");
        assert!(marker.exists(), "normal exit released before descendant finished");
        assert!(started.elapsed() >= Duration::from_millis(500), "returned before descendant finished");
        assert!(!dub.cancel("normal"));
    }

    #[test]
    fn test_single_flight_cancellation_dispatches_kill_for_the_current_child() {
        let dub = Dub::new();
        let dir = TestDir::new();
        let claim = dub.flight.begin("dubbing").unwrap();
        let child = fake_child(&dub, "cancel", &claim);
        let pid = child.id();
        assert!(!dub.cancel("old-job"));
        assert!(dub.cancel("j1"));
        assert!(dub.flight.begin("dubbing").is_err());
        let event_file = new_events_file(&dir.0, "j1").unwrap();
        fs::write(&event_file, format!("{}\n{}\n", serde_json::json!({"event":"work","path":dir.0}), serde_json::json!({"event":"stage","name":"last","state":"done"}))).unwrap();
        let mut stages = Vec::new();
        let mut killed = Vec::new();
        let outcome = dub.supervise(
            child,
            &dir.0,
            &event_file,
            &dir.0,
            |stage| stages.push(stage),
            |_| {},
            |pid| {
                killed.push(pid);
                Ok(())
            },
            || Ok(true),
        );
        assert_eq!(killed, [pid]);
        assert_eq!(stages.len(), 1);
        assert!(matches!(outcome, DubOutcome::Cancelled));
        assert!(!dub.cancel("j1"));
        drop(claim);
        assert!(!dub.flight.is_busy());
    }

    #[test]
    fn test_supervisor_forwards_stdout_and_stderr_lines() {
        let dub = Dub::new();
        let dir = TestDir::new();
        let claim = dub.flight.begin("dubbing").unwrap();
        let (events, fields) = summary_fixture(&dir.0);
        let work = events.workdir.unwrap();
        fs::write(work.join("summary.json"), fields.to_string()).unwrap();
        let event_file = new_events_file(&dir.0, "j1").unwrap();
        fs::write(
            &event_file,
            format!(
                "{}\n{}\n{}\n",
                serde_json::json!({"event":"work", "path": work}),
                serde_json::json!({"event":"stage", "name":"fetch", "state":"start"}),
                serde_json::json!({"event":"done", "path": events.done}),
            ),
        )
        .unwrap();
        let mut lines = Vec::new();
        let outcome = dub.supervise(
            fake_child(&dub, "logs", &claim),
            &dir.0,
            &event_file,
            &fs::canonicalize(&work).unwrap(),
            |_| {},
            |line| lines.push(line),
            |_| panic!("unexpected process kill"),
            || Ok(true),
        );
        assert!(matches!(outcome, DubOutcome::Done(_)), "{outcome:?}");
        assert!(lines.iter().any(|line| line == "log stdout line"), "{lines:?}");
        assert!(lines.iter().any(|line| line == "log stderr line"), "{lines:?}");
        drop(claim);
    }

    #[test]
    fn test_diagnose_parses_doctor_json() {
        let dir = TestDir::new();
        let root = fs::canonicalize(&dir.0).unwrap();
        let project = root.join("project");
        fs::create_dir(&project).unwrap();
        let report = r#"{"ok":true,"checks":[{"name":"uv","ok":true,"detail":"uv 1"}]}"#;
        #[cfg(windows)]
        let (launcher, failure) = {
            let script = root.join("doctor.ps1");
            fs::write(&script, format!("Write-Output '{report}'\n")).unwrap();
            let launcher = root.join("fake_uv.cmd");
            fs::write(
                &launcher,
                format!("@pwsh -NoProfile -File \"{}\"\r\n", script.display()),
            )
            .unwrap();
            let bad_script = root.join("bad.ps1");
            fs::write(&bad_script, "Write-Error 'no doctor'\nexit 3\n").unwrap();
            let bad = root.join("bad_uv.cmd");
            fs::write(
                &bad,
                format!("@pwsh -NoProfile -File \"{}\"\r\n", bad_script.display()),
            )
            .unwrap();
            (launcher, bad)
        };
        #[cfg(unix)]
        let (launcher, failure) = {
            use std::os::unix::fs::PermissionsExt;
            let launcher = root.join("fake_uv.sh");
            fs::write(
                &launcher,
                format!("#!/bin/sh\nprintf '%s\\n' '{report}'\n"),
            )
            .unwrap();
            fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
            let bad = root.join("bad_uv.sh");
            fs::write(&bad, "#!/bin/sh\necho 'no doctor' >&2\nexit 3\n").unwrap();
            fs::set_permissions(&bad, fs::Permissions::from_mode(0o755)).unwrap();
            (launcher, bad)
        };
        #[cfg(not(any(windows, unix)))]
        let (launcher, failure) = return;
        let parsed = diagnose(&launcher, &project).unwrap();
        assert!(parsed.ok);
        assert_eq!(parsed.checks.len(), 1);
        assert_eq!(parsed.checks[0].name, "uv");
        let error = diagnose(&failure, &project).unwrap_err();
        assert!(error.contains("exited with"), "{error}");
    }
}
