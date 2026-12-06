// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Runs the whole Chinese chain over one WAV file and prints what it heard.
//!
//! This is the harness the acceptance runs use: it opens the bundle under
//! `--root`, proves the twelve files, opens both graphs, and prints
//!
//! - the tagged line before the tags are read, and the transcript after;
//! - every token's span as the decoder's forced alignment gave it, which is
//!   the "bare SenseVoice" timing the A/B record compares against;
//! - every character's fused time when Fa-zh is open, else the coarse times
//!   and a line saying the deviation criterion does not apply;
//! - the cold open and the hot run, so a slow first start is not read as a
//!   slow model.
//!
//! ```text
//! cargo run --profile quick -p vedit-speech --example zh-transcribe -- \
//!     --root D:\models\vedit\speech-bundle --wav <clip.wav> [--reference <json>]
//! ```
//!
//! `--reference` is `experiments/model-ab/results.json` (or any file with the
//! same `reference_alignment.chars`), and the deviation it prints is measured
//! against the aligner's recorded times exactly as
//! [`vedit_speech::transcript::Deviation`] defines it.
//!
//! `--json` writes what the API's `speech.candidates` takes as its `transcript`:
//! `{"timing", "source", "chars": [{"ch", "startMs", "endMs"}]}`, with the
//! characters the chain produced and the word for how they were timed (`fuse`
//! when Fa-zh aligned them, `coarse` when it did not). It is written here rather
//! than in the library because it is a handover format for a command-line run:
//! the API's own types spell the request, and this example must not become a
//! second definition of them.

use std::path::{Path, PathBuf};
use std::time::Instant;

use vedit_speech::Models;
use vedit_speech::bundle::Bundle;
use vedit_speech::transcript::{Aligned, Transcript};

fn main() {
    // `Display` rather than `Debug`: what a run fails with is a sentence that
    // names the model and the file, and that sentence is the useful thing to
    // print.
    if let Err(error) = run() {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut root = None;
    let mut wav = None;
    let mut reference = None;
    let mut timed = None;
    let mut verify = false;
    let mut slice = None;
    let mut hear_only = false;
    let mut json = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" => root = args.next().map(PathBuf::from),
            "--wav" => wav = args.next().map(PathBuf::from),
            "--reference" => reference = args.next().map(PathBuf::from),
            "--timed" => timed = args.next().map(PathBuf::from),
            "--json" => json = args.next().map(PathBuf::from),
            "--slice" => slice = args.next().and_then(|value| value.parse::<f64>().ok()),
            "--verify" => verify = true,
            "--hear-only" => hear_only = true,
            other => return Err(format!("unknown argument `{other}`").into()),
        }
    }
    let (Some(root), Some(wav)) = (root, wav) else {
        return Err("--root and --wav are both required".into());
    };

    let (mut pcm, rate) = read_wav(&wav)?;
    if rate != 16_000 {
        return Err(format!("{} is {rate} Hz, the models hear 16 kHz", wav.display()).into());
    }
    if let Some(seconds) = slice {
        let keep = (seconds * 16_000.0) as usize;
        pcm.truncate(keep.min(pcm.len()));
    }
    println!(
        "# clip {} · {:.3} s · {} samples",
        wav.display(),
        pcm.len() as f64 / 16_000.0,
        pcm.len()
    );

    let opened = Instant::now();
    let bundle = Bundle::open(&root)?;
    println!("# bundle open: {:.3} s", opened.elapsed().as_secs_f64());
    if verify {
        let started = Instant::now();
        bundle.verify()?;
        println!(
            "# twelve files hashed against the table: {:.3} s",
            started.elapsed().as_secs_f64()
        );
    }

    let cold = Instant::now();
    // SenseVoice alone is what a machine with one model can offer: the
    // transcript is then coarse, and the 50 ms criterion does not apply.
    let models = if hear_only {
        Models::hear_only(&bundle, &mut || {})?
    } else {
        Models::open(&bundle, &mut || {})?
    };
    let cold_seconds = cold.elapsed().as_secs_f64();
    println!("# cold open (both graphs): {cold_seconds:.3} s");
    for (model, inputs, outputs) in models.describe()? {
        println!("# {model}: inputs {inputs:?} outputs {outputs:?}");
    }

    let raw_started = Instant::now();
    let raw = models.raw(&pcm)?;
    let raw_seconds = raw_started.elapsed().as_secs_f64();
    println!("# bare SenseVoice run: {raw_seconds:.3} s");
    println!("# aligner open: {}", models.aligns());

    println!("raw_text: {}", raw.text);
    let heard = raw.decode()?;
    let spoken: Vec<char> = heard.spoken().collect();
    let punctuation = heard
        .text
        .chars()
        .filter(|ch| !ch.is_alphanumeric() && !ch.is_whitespace())
        .count();
    println!(
        "text: {} · {} spoken chars · {punctuation} punctuation · 呃 {} · 那个 {}",
        heard.text,
        spoken.len(),
        heard.text.matches('呃').count(),
        heard.text.matches("那个").count()
    );

    // The decoder's own reading of its tokens, before any fusion: the same
    // per-token spans `experiments/model-ab` records as `timed_chars`.
    let coarse = Transcript::coarse(&heard);
    let mut coarse_chars = Vec::new();
    println!("tokens: {}", heard.tokens.len());
    for token in &heard.tokens {
        println!("  {:>6} {:>6} {}", token.start_ms, token.end_ms, token.text);
        let width =
            (token.end_ms - token.start_ms) as f64 / token.text.chars().count().max(1) as f64;
        for (index, ch) in token.text.chars().enumerate() {
            if ch.is_alphanumeric() {
                coarse_chars.push(Aligned {
                    ch,
                    start_ms: token.start_ms as f64 + width * index as f64,
                    end_ms: token.start_ms as f64 + width * (index + 1) as f64,
                });
            }
        }
    }

    let fused_started = Instant::now();
    let fused = models.transcript(&pcm)?;
    let fused_seconds = fused_started.elapsed().as_secs_f64();
    println!("# whole chain (both graphs): {fused_seconds:.3} s");
    println!(
        "fused: {} chars · {} sentences",
        fused.chars.len(),
        fused.sentences.len()
    );
    let fused_chars: Vec<&char> = fused.chars.iter().map(|c| &c.ch).collect();
    println!(
        "  chars: {}",
        fused_chars
            .iter()
            .map(|ch| ch.to_string())
            .collect::<String>()
    );
    for sentence in &fused.sentences {
        println!(
            "  sentence {:>7.0} {:>7.0} {}",
            sentence.start_ms, sentence.end_ms, sentence.text
        );
    }
    for char in &fused.chars {
        println!("  {:>7.0} {:>7.0} {}", char.start_ms, char.end_ms, char.ch);
    }

    if let Some(path) = timed {
        // `pipelines[0].timed_chars` from the A/B record: what that run's
        // SenseVoice heard, per character, before any fusion. Ours is the
        // same reading of `Raw::timestamp` (carried into `Heard::tokens`),
        // one span per token split evenly across its characters.
        let recorded = read_timed(&path)?;
        let mut worst = 0.0f64;
        let mut at = 0;
        let mut compared = 0;
        let mut different = Vec::new();
        let mut rows = Vec::new();
        for (index, (ours, theirs)) in coarse_chars.iter().zip(&recorded).enumerate() {
            if ours.ch != theirs.ch {
                // One character differs where the reference was read with
                // dither and this front end reads without it; the times are
                // still comparable position by position.
                different.push(format!("{index}: {} here, {} there", ours.ch, theirs.ch));
            }
            let difference = (ours.start_ms - theirs.start_ms)
                .abs()
                .max((ours.end_ms - theirs.end_ms).abs());
            if difference > worst {
                worst = difference;
                at = index;
            }
            rows.push((
                difference,
                ours.ch,
                theirs.start_ms,
                ours.start_ms,
                theirs.end_ms,
                ours.end_ms,
            ));
            compared += 1;
        }
        rows.sort_by(|a, b| b.0.total_cmp(&a.0));
        println!(
            "bare_vs_ab: {compared} of {} characters compared by position, worst {worst:.1} ms at character {at}",
            recorded.len()
        );
        for row in &different {
            println!("bare_vs_ab: the text differs at {row}");
        }
        for row in rows.iter().take(6) {
            println!(
                "  {:.1} ms  {}  ab start {:.0} ours {:.0} · ab end {:.0} ours {:.0}",
                row.0, row.1, row.2, row.3, row.4, row.5
            );
        }
    }

    if let Some(path) = reference {
        let reference = read_reference(&path)?;
        match coarse.deviation(&reference) {
            Ok(deviation) => println!(
                "deviation_bare: chars {} mae {:.1} p95 {:.1} max {:.1}",
                deviation.chars, deviation.mae_ms, deviation.p95_ms, deviation.max_ms
            ),
            Err(fail) => println!("deviation_bare: refused: {fail}"),
        }
        if models.aligns() {
            match fused.deviation(&reference) {
                Ok(deviation) => println!(
                    "deviation_fused: chars {} mae {:.1} p95 {:.1} max {:.1} within150 {}",
                    deviation.chars,
                    deviation.mae_ms,
                    deviation.p95_ms,
                    deviation.max_ms,
                    deviation.within(50.0)
                ),
                Err(fail) => println!("deviation_fused: refused: {fail}"),
            }
        } else {
            println!(
                "deviation_fused: not measured - the coarse path was used, so the 50 ms criterion does not apply"
            );
        }
        // Per character, so the worst one can be read off rather than
        // guessed. Only the spoken characters: the reference has one row per
        // spoken character, and the transcript's punctuation sits between
        // them. Compared by position, which is what the criterion asks for and
        // is unaffected by the one character whose reading differs.
        let spoken_fused: Vec<&vedit_speech::Char> = fused
            .chars
            .iter()
            .filter(|char| char.ch.is_alphanumeric())
            .collect();
        let mut worst: Vec<(f64, char, f64, f64, f64, f64)> = Vec::new();
        for (position, (char, reference)) in spoken_fused.iter().zip(&reference).enumerate() {
            let error = (char.start_ms - reference.start_ms)
                .abs()
                .max((char.end_ms - reference.end_ms).abs());
            worst.push((
                error,
                char.ch,
                reference.start_ms,
                reference.end_ms,
                char.start_ms,
                char.end_ms,
            ));
            if char.ch != reference.ch {
                println!(
                    "fused_vs_reference: character {position} is {} here and {} there; its times are still compared",
                    char.ch, reference.ch
                );
            }
        }
        let count = worst.len();
        let inside = worst.iter().filter(|row| row.0 <= 50.0).count();
        let mut sorted = worst.clone();
        sorted.sort_by(|a, b| b.0.total_cmp(&a.0));
        println!(
            "fused_vs_reference: {count} characters compared by position, {inside} within 50 ms, worst {:.1} ms",
            sorted.first().map(|row| row.0).unwrap_or(0.0)
        );
        println!("fused_vs_reference worst:");
        for row in sorted.iter().take(6) {
            println!(
                "  {:.1} ms  {}  reference {:.0}-{:.0}  ours {:.0}-{:.0}",
                row.0, row.1, row.2, row.3, row.4, row.5
            );
        }
    }

    // A second run in the same process: the sessions are already open, so
    // this is what a person waiting on a second clip actually pays.
    let hot = Instant::now();
    let again = models.transcript(&pcm)?;
    let hot_seconds = hot.elapsed().as_secs_f64();
    println!(
        "# hot run (sessions kept): {hot_seconds:.3} s · same transcript {}",
        again.text == fused.text
    );
    println!(
        "# timings: cold open {cold_seconds:.3} s · bare SenseVoice {raw_seconds:.3} s · whole chain {fused_seconds:.3} s · hot run {hot_seconds:.3} s"
    );

    if let Some(path) = json {
        // What `speech.candidates` takes as its `transcript`, and nothing else:
        // the characters with their times, and the word for how those times
        // were measured. The sentences are not written because the API derives
        // them from the characters and their punctuation, which is the only way
        // two runs can be sure they divided the text the same way.
        let timing = if models.aligns() { "fuse" } else { "coarse" };
        let document = serde_json::json!({
            "timing": timing,
            "source": format!("zh-transcribe:{}:{timing}", wav.display()),
            "chars": fused
                .chars
                .iter()
                .map(|char| serde_json::json!({
                    "ch": char.ch.to_string(),
                    "startMs": char.start_ms,
                    "endMs": char.end_ms,
                }))
                .collect::<Vec<_>>(),
        });
        std::fs::write(&path, format!("{}\n", serde_json::to_string(&document)?))?;
        println!(
            "# json: {} · timing {timing} · {} characters",
            path.display(),
            fused.chars.len()
        );
    }
    Ok(())
}

/// A WAV file as mono 16 kHz samples: RIFF/PCM 16-bit and IEEE float are the
/// two the experiment and the media stack write.
fn read_wav(path: &Path) -> Result<(Vec<f32>, u32), Box<dyn std::error::Error>> {
    let bytes = std::fs::read(path)?;
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(format!("{} is not a WAV file", path.display()).into());
    }
    let mut at = 12;
    let mut format = None;
    let mut channels = 1u16;
    let mut rate = 16_000u32;
    let mut bits = 16u16;
    let mut data: Option<&[u8]> = None;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]])
            as usize;
        let body = &bytes[at + 8..(at + 8 + size).min(bytes.len())];
        match id {
            b"fmt " => {
                format = Some(u16::from_le_bytes([body[0], body[1]]));
                channels = u16::from_le_bytes([body[2], body[3]]);
                rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                bits = u16::from_le_bytes([body[14], body[15]]);
            }
            b"data" => data = Some(body),
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
    let data = data.ok_or("no data chunk")?;
    if channels != 1 {
        return Err(format!(
            "{} has {channels} channels, mono is expected",
            path.display()
        )
        .into());
    }
    let samples: Vec<f32> = match (format, bits) {
        (Some(1), 16) => data
            .chunks_exact(2)
            .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0)
            .collect(),
        (Some(3), 32) => data
            .chunks_exact(4)
            .map(|word| f32::from_le_bytes([word[0], word[1], word[2], word[3]]))
            .collect(),
        other => {
            return Err(format!("{}: unsupported WAV format {other:?}", path.display()).into());
        }
    };
    Ok((samples, rate))
}

/// `pipelines[0].timed_chars` from a recorded results file.
fn read_timed(path: &Path) -> Result<Vec<Aligned>, Box<dyn std::error::Error>> {
    #[derive(serde::Deserialize)]
    struct Results {
        pipelines: Vec<Pipeline>,
    }
    #[derive(serde::Deserialize)]
    struct Pipeline {
        timed_chars: Vec<Row>,
    }
    #[derive(serde::Deserialize)]
    struct Row {
        #[serde(rename = "char")]
        ch: String,
        start_ms: f64,
        end_ms: f64,
    }
    let text = std::fs::read_to_string(path)?;
    let results: Results = serde_json::from_str(&text)?;
    let pipeline = results.pipelines.into_iter().next().ok_or("no pipeline")?;
    pipeline
        .timed_chars
        .into_iter()
        .map(|row| {
            let ch = row.ch.chars().next().ok_or("an empty character")?;
            Ok(Aligned {
                ch,
                start_ms: row.start_ms,
                end_ms: row.end_ms,
            })
        })
        .collect()
}

/// `reference_alignment.chars` from a recorded results file.
fn read_reference(path: &Path) -> Result<Vec<Aligned>, Box<dyn std::error::Error>> {
    #[derive(serde::Deserialize)]
    struct Results {
        reference_alignment: Alignment,
    }
    #[derive(serde::Deserialize)]
    struct Alignment {
        chars: Vec<Row>,
    }
    #[derive(serde::Deserialize)]
    struct Row {
        #[serde(rename = "char")]
        ch: String,
        start_ms: f64,
        end_ms: f64,
    }
    let text = std::fs::read_to_string(path)?;
    let results: Results = serde_json::from_str(&text)?;
    results
        .reference_alignment
        .chars
        .into_iter()
        .map(|row| {
            let mut chars = row.ch.chars();
            let ch = chars.next().ok_or("an empty reference character")?;
            Ok(Aligned {
                ch,
                start_ms: row.start_ms,
                end_ms: row.end_ms,
            })
        })
        .collect()
}
