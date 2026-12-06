// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! `vedit-audio`: measure a voice, write its BGM keys, compare rides.

use std::error::Error;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use vedit_audio::compare::{Comparison, compare};
use vedit_audio::ducking::{DuckPlan, DuckingParams, duck};
use vedit_audio::envelope::{Envelope, analyze_file};
use vedit_audio::keys::{batch_json, request_json};

#[derive(Parser)]
#[command(
    name = "vedit-audio",
    version,
    about = "Voice envelopes and BGM ducking keys"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Measure a voice and write the BGM volume keys it asks for.
    Duck(DuckArgs),
    /// Compare a keyframe BGM stem with an external sidechain one.
    Compare(CompareArgs),
}

#[derive(Args)]
struct DuckArgs {
    /// The voice file.
    #[arg(long)]
    voice: PathBuf,
    /// The BGM clip's id in the project.
    #[arg(long)]
    clip: String,
    /// The project folder, for a JSON-RPC request; without it, only the
    /// edit command is written.
    #[arg(long)]
    project: Option<String>,
    /// How long the BGM clip is, in seconds. The voice's length when none.
    #[arg(long)]
    length: Option<f64>,
    /// Where the JSON request goes. Standard output when none.
    #[arg(long)]
    out: Option<PathBuf>,
    /// Where the analysis report goes.
    #[arg(long)]
    report: Option<PathBuf>,
    #[arg(long, default_value_t = -38.0)]
    threshold_db: f32,
    #[arg(long, default_value_t = 15.0)]
    depth_db: f32,
    #[arg(long, default_value_t = 80.0)]
    attack_ms: f64,
    #[arg(long, default_value_t = 250.0)]
    hold_ms: f64,
    #[arg(long, default_value_t = 450.0)]
    release_ms: f64,
    #[arg(long, default_value_t = 50.0)]
    lookahead_ms: f64,
    #[arg(long, default_value_t = 180.0)]
    min_gap_ms: f64,
    #[arg(long, default_value_t = 80.0)]
    min_speech_ms: f64,
    #[arg(long, default_value_t = 0.2)]
    max_error_db: f64,
}

#[derive(Args)]
struct CompareArgs {
    /// The voice file.
    #[arg(long)]
    voice: PathBuf,
    /// The BGM as recorded.
    #[arg(long)]
    bgm: PathBuf,
    /// The BGM stem exported with Concat's volume keys.
    #[arg(long)]
    keyframe_bgm: PathBuf,
    /// The BGM stem rendered by the external sidechain compressor.
    #[arg(long)]
    external_bgm: PathBuf,
    /// Where the JSON report goes. Standard output when none.
    #[arg(long)]
    out: Option<PathBuf>,
}

#[derive(Serialize)]
struct DuckReport {
    voice: String,
    sample_rate: u32,
    duration_seconds: f64,
    envelope: EnvelopeReport,
    ducking: ParamsReport,
    speech: Vec<SpanReport>,
    speech_seconds: f64,
    keys: KeyReport,
    commands: CommandReport,
    elapsed_ms: f64,
}

#[derive(Serialize)]
struct EnvelopeReport {
    window_ms: f64,
    hop_ms: f64,
    frames: usize,
    peak_db: f32,
}

#[derive(Serialize)]
struct ParamsReport {
    threshold_db: f32,
    depth_db: f32,
    attack_ms: f64,
    hold_ms: f64,
    release_ms: f64,
    lookahead_ms: f64,
    min_gap_ms: f64,
    min_speech_ms: f64,
    max_error_db: f64,
}

#[derive(Serialize)]
struct SpanReport {
    start: f64,
    end: f64,
}

#[derive(Serialize)]
struct KeyReport {
    count: usize,
    min_db: f64,
    max_db: f64,
    first_at: f64,
    last_at: f64,
    command_bytes: usize,
}

#[derive(Serialize)]
struct CommandReport {
    edits: usize,
    rpc_bytes: usize,
}

#[derive(Serialize)]
struct ComparisonReport {
    comparison: Comparison,
}

fn main() -> Result<(), Box<dyn Error>> {
    match Cli::parse().command {
        Command::Duck(args) => run_duck(args),
        Command::Compare(args) => run_compare(args),
    }
}

fn run_duck(args: DuckArgs) -> Result<(), Box<dyn Error>> {
    let started = Instant::now();
    let envelope = analyze_file(&args.voice)?;
    let length = args.length.unwrap_or(envelope.duration);
    let params = DuckingParams {
        threshold_db: args.threshold_db,
        depth_db: args.depth_db,
        attack: args.attack_ms / 1000.0,
        hold: args.hold_ms / 1000.0,
        release: args.release_ms / 1000.0,
        lookahead: args.lookahead_ms / 1000.0,
        min_gap: args.min_gap_ms / 1000.0,
        min_speech: args.min_speech_ms / 1000.0,
        max_error_db: args.max_error_db,
    };
    let plan = duck(&envelope, &params, length);
    let command = batch_json(&args.clip, &plan.keys, length);
    let request = args
        .project
        .as_deref()
        .map(|project| request_json(project, &args.clip, &plan.keys, length))
        .unwrap_or_else(|| command.clone());
    let text = serde_json::to_string_pretty(&request)?;
    match &args.out {
        Some(path) => fs::write(path, format!("{text}\n"))?,
        None => println!("{text}"),
    }
    if let Some(path) = args.report {
        let report = report(
            &args.voice,
            &envelope,
            &plan,
            &params,
            &command,
            &text,
            started,
        );
        fs::write(
            path,
            format!("{}\n", serde_json::to_string_pretty(&report)?),
        )?;
    }
    Ok(())
}

fn run_compare(args: CompareArgs) -> Result<(), Box<dyn Error>> {
    let comparison = compare(
        &args.voice,
        &args.bgm,
        &args.keyframe_bgm,
        &args.external_bgm,
    )?;
    let report = ComparisonReport { comparison };
    let text = serde_json::to_string_pretty(&report)?;
    match &args.out {
        Some(path) => fs::write(path, format!("{text}\n"))?,
        None => println!("{text}"),
    }
    Ok(())
}

fn report(
    voice: &PathBuf,
    envelope: &Envelope,
    plan: &DuckPlan,
    params: &DuckingParams,
    command: &serde_json::Value,
    text: &str,
    started: Instant,
) -> DuckReport {
    let min_db = plan.keys.iter().map(|key| key.db()).fold(0.0_f64, f64::min);
    let max_db = plan
        .keys
        .iter()
        .map(|key| key.db())
        .fold(f64::NEG_INFINITY, f64::max);
    let edits = command
        .get("commands")
        .and_then(|value| value.as_array())
        .map_or(0, Vec::len);
    DuckReport {
        voice: voice.to_string_lossy().into_owned(),
        sample_rate: envelope.rate,
        duration_seconds: envelope.duration,
        envelope: EnvelopeReport {
            window_ms: envelope.frame_seconds() * 1000.0,
            hop_ms: envelope.hop as f64 / f64::from(envelope.rate) * 1000.0,
            frames: envelope.db.len(),
            peak_db: envelope.peak_db(),
        },
        ducking: ParamsReport {
            threshold_db: params.threshold_db,
            depth_db: params.depth_db,
            attack_ms: params.attack * 1000.0,
            hold_ms: params.hold * 1000.0,
            release_ms: params.release * 1000.0,
            lookahead_ms: params.lookahead * 1000.0,
            min_gap_ms: params.min_gap * 1000.0,
            min_speech_ms: params.min_speech * 1000.0,
            max_error_db: params.max_error_db,
        },
        speech: plan
            .speech
            .iter()
            .map(|span| SpanReport {
                start: span.start,
                end: span.end,
            })
            .collect(),
        speech_seconds: plan.speech_seconds,
        keys: KeyReport {
            count: plan.keys.len(),
            min_db,
            max_db,
            first_at: plan.keys.first().map_or(0.0, |key| key.at),
            last_at: plan.keys.last().map_or(0.0, |key| key.at),
            command_bytes: serde_json::to_string(command).map_or(0, |text| text.len()),
        },
        commands: CommandReport {
            edits,
            rpc_bytes: text.len(),
        },
        elapsed_ms: started.elapsed().as_secs_f64() * 1000.0,
    }
}
