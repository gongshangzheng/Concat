// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Compares [`vedit_speech::FrontEnd`] against a dump of the reference front
//! end, column by column.
//!
//! The numbers this chain is judged by come from FunASR's own front end, so the
//! only honest way to port it is to compare the two on the same samples. Dump
//! the reference with Python:
//!
//! ```text
//! funasr.frontends.wav_frontend.WavFrontend(
//!     cmvn_file='am.mvn', fs=16000, window='hamming', n_mels=80,
//!     frame_length=25, frame_shift=10, lfr_m=7, lfr_n=6, dither=0.0)
//!.frontend.forward_fbank(...)  -> fbank-<name>.f32
//!frontend(...)                 -> features-<name>.f32
//! ```
//!
//! then run this over the same clip:
//!
//! ```text
//! cargo run --profile quick -p vedit-speech --example front-compare -- \
//!     --wav sample.wav --am-mvn D:\models\vedit\speech-bundle\sensevoice-small\am.mvn \
//!     --fbank fbank-sample.f32 --features features-sample.f32 \
//!     --frames 1998 --rows 333 --columns 560
//! ```
//!
//! It prints the worst absolute difference in each, and where it is. The splice
//! is compared after the shift and scale, so a `features` match is the whole
//! front end agreeing, not just the mel banks.

use std::path::{Path, PathBuf};

use vedit_speech::frontend::{FrontEnd, Mvn};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut wav = None;
    let mut mvn = None;
    let mut fbank = None;
    let mut features = None;
    let mut frames = None;
    let mut rows = None;
    let mut columns = 560usize;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--wav" => wav = args.next().map(PathBuf::from),
            "--am-mvn" => mvn = args.next().map(PathBuf::from),
            "--fbank" => fbank = args.next().map(PathBuf::from),
            "--features" => features = args.next().map(PathBuf::from),
            "--frames" => frames = args.next().and_then(|v| v.parse::<usize>().ok()),
            "--rows" => rows = args.next().and_then(|v| v.parse::<usize>().ok()),
            "--columns" => {
                if let Some(value) = args.next() {
                    columns = value.parse()?;
                }
            }
            other => return Err(format!("unknown argument `{other}`").into()),
        }
    }
    let (Some(wav), Some(mvn)) = (wav, mvn) else {
        return Err("--wav and --am-mvn are required".into());
    };
    let pcm = read_wav(&wav);
    let front = FrontEnd::new(Some(Mvn::read(&mvn)?));
    let (ours, our_rows) = front.features(&pcm);
    let (our_fbank, our_frames) = front.fbank(&pcm);
    println!(
        "ours: {our_frames} frames, {our_rows} rows of {}",
        front.columns()
    );
    if let (Some(frames), Some(rows)) = (frames, rows) {
        println!("reference: {frames} frames, {rows} rows of {columns}");
        assert_eq!(our_frames, frames, "frame count");
        assert_eq!(our_rows, rows, "row count");
    }
    if let Some(path) = fbank {
        compare(&our_fbank, &read_f32(&path)?, 80, "fbank");
    }
    if let Some(path) = features {
        compare(&ours, &read_f32(&path)?, columns, "features");
    }
    Ok(())
}

/// The worst difference between two runs, and where it is.
fn compare(ours: &[f32], theirs: &[f32], columns: usize, what: &str) {
    if ours.len() != theirs.len() {
        println!("{what}: {} values against {}", ours.len(), theirs.len());
        return;
    }
    let mut worst = 0.0f32;
    let mut at = 0;
    let mut total = 0.0f64;
    for (index, (a, b)) in ours.iter().zip(theirs).enumerate() {
        let difference = (a - b).abs();
        total += f64::from(difference);
        if difference > worst {
            worst = difference;
            at = index;
        }
    }
    println!(
        "{what}: worst |difference| {worst:.6} at row {} column {} ({:.4} against {:.4}), mean {:.7}",
        at / columns,
        at % columns,
        ours[at],
        theirs[at],
        total / ours.len() as f64
    );
}

fn read_f32(path: &Path) -> Result<Vec<f32>, Box<dyn std::error::Error>> {
    let bytes = std::fs::read(path)?;
    Ok(bytes
        .chunks_exact(4)
        .map(|word| f32::from_le_bytes([word[0], word[1], word[2], word[3]]))
        .collect())
}

fn read_wav(path: &Path) -> Vec<f32> {
    let bytes = std::fs::read(path).expect("a WAV file");
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes([bytes[at + 4], bytes[at + 5], bytes[at + 6], bytes[at + 7]])
            as usize;
        if id == b"data" {
            let body = &bytes[at + 8..(at + 8 + size).min(bytes.len())];
            return body
                .chunks_exact(2)
                .map(|pair| f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0)
                .collect();
        }
        at += 8 + size + (size & 1);
    }
    panic!("{} has no data chunk", path.display());
}
