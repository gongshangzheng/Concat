// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! A voice's short-window RMS envelope, in dBFS.
//!
//! The window is 20 ms and moves 10 ms at a time. That is short enough to
//! see the attack of a syllable and long enough that a single glottal
//! pulse does not look like a phrase. The level of each frame is the RMS
//! of the window, which is what a person means by how loud that stretch
//! of sound is.

use std::path::Path;

use concat_media::samples::{AudioDecoder, AudioOptions, SampleFormat};

/// The rate every measured file is decoded at.
pub const RATE: u32 = 48_000;

/// How much sound one level covers.
pub const WINDOW_SECONDS: f64 = 0.020;

/// How far the window moves for each level.
pub const HOP_SECONDS: f64 = 0.010;

/// The quietest level reported. Anything below is that.
pub const FLOOR_DB: f32 = -120.0;

/// A voice's level over time.
#[derive(Clone, Debug)]
pub struct Envelope {
    /// The rate the sound was measured at.
    pub rate: u32,
    /// Samples in one window.
    pub window: usize,
    /// Samples between two windows.
    pub hop: usize,
    /// How long the measured sound is, in seconds.
    pub duration: f64,
    /// One RMS level in dBFS for each window.
    pub db: Vec<f32>,
}

impl Envelope {
    /// The time at the middle of frame `index`, in seconds.
    pub fn time_of(&self, index: usize) -> f64 {
        let start = index * self.hop;
        (start as f64 + self.window as f64 / 2.0) / f64::from(self.rate)
    }

    /// How long one frame covers, in seconds.
    pub fn frame_seconds(&self) -> f64 {
        self.window as f64 / f64::from(self.rate)
    }

    /// The longest level in the envelope.
    pub fn peak_db(&self) -> f32 {
        self.db.iter().copied().fold(FLOOR_DB, f32::max)
    }

    /// How much of the sound is above `threshold_db`, in seconds.
    pub fn active_seconds(&self, threshold_db: f32) -> f64 {
        let active = self.db.iter().filter(|db| **db > threshold_db).count();
        active as f64 * HOP_SECONDS
    }
}

/// Measures mono samples at `rate`.
pub fn analyze(samples: &[f32], rate: u32) -> Envelope {
    assert!(rate > 0, "a sample rate is more than zero");
    let window = ((f64::from(rate) * WINDOW_SECONDS).round() as usize).max(1);
    let hop = ((f64::from(rate) * HOP_SECONDS).round() as usize).max(1);
    let duration = samples.len() as f64 / f64::from(rate);

    let mut db = Vec::new();
    if samples.len() < window {
        db.push(level(samples));
    } else {
        // One running sum of squares, moved a hop at a time, not a prefix sum
        // over the clip: a prefix needs eight bytes per sample on top of the
        // four the samples already cost, and one NaN in it turns every later
        // window into NaN - and so into the floor - because `prefix[k]` is
        // NaN from there on. `energy_of` is what keeps the sum finite.
        // Sliding needs `hop <= window`, which the two constants give for every
        // rate: 20 ms of window always covers the 10 ms it moves by.
        let mut energy: f64 = samples[..window].iter().copied().map(energy_of).sum();
        db.push(mean_to_db(energy / window as f64));
        let mut start = 0;
        while start + window + hop <= samples.len() {
            for sample in &samples[start..start + hop] {
                energy -= energy_of(*sample);
            }
            for sample in &samples[start + window..start + window + hop] {
                energy += energy_of(*sample);
            }
            start += hop;
            db.push(mean_to_db(energy / window as f64));
        }
    }

    Envelope {
        rate,
        window,
        hop,
        duration,
        db,
    }
}

/// Reads any audio file Concat can decode and measures it as mono.
pub fn analyze_file(path: impl AsRef<Path>) -> Result<Envelope, concat_media::Error> {
    let options = AudioOptions {
        rate: RATE,
        channels: 1,
        format: SampleFormat::F32,
        ..AudioOptions::default()
    };
    let mut decoder = AudioDecoder::open(path, &options)?;
    let mut samples = Vec::new();
    while let Some(frame) = decoder.next_f32()? {
        samples.extend_from_slice(&frame);
    }
    Ok(analyze(&samples, RATE))
}

fn level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return FLOOR_DB;
    }
    let energy: f64 = samples.iter().copied().map(energy_of).sum();
    mean_to_db(energy / samples.len() as f64)
}

/// One sample's contribution to a window's energy.
///
/// A sample that is not a finite number is nothing a listener hears, and a NaN
/// or an infinity carried into the sum is not a loudness at all: it either
/// poisons the whole sum or reports the floor for a window full of sound.
fn energy_of(sample: f32) -> f64 {
    if !sample.is_finite() {
        return 0.0;
    }
    f64::from(sample) * f64::from(sample)
}

fn mean_to_db(mean_square: f64) -> f32 {
    if mean_square <= 0.0 {
        return FLOOR_DB;
    }
    let db = 10.0 * mean_square.log10();
    (db as f32).max(FLOOR_DB)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(seconds: f64, amplitude: f32) -> Vec<f32> {
        let rate = RATE as f64;
        let count = (seconds * rate).round() as usize;
        (0..count)
            .map(|n| {
                amplitude * (2.0 * std::f64::consts::PI * 440.0 * n as f64 / rate).sin() as f32
            })
            .collect()
    }

    #[test]
    fn a_full_scale_sine_is_about_minus_three_db() {
        let envelope = analyze(&sine(1.0, 1.0), RATE);
        let peak = envelope.peak_db();
        assert!(
            (peak + 3.01).abs() < 0.2,
            "a full-scale sine's RMS is -3.01 dBFS, got {peak}"
        );
    }

    #[test]
    fn silence_is_the_floor() {
        let envelope = analyze(&vec![0.0; RATE as usize], RATE);
        assert!(envelope.db.iter().all(|db| *db == FLOOR_DB));
        assert_eq!(envelope.peak_db(), FLOOR_DB);
    }

    #[test]
    fn one_nan_sample_does_not_poison_the_windows_after_it() {
        // A prefix sum carries a NaN forward, so one bad sample turned every
        // later window into NaN and then into the -120 dB floor. The window
        // that holds the sample - not the rest of the clip - is all it may
        // affect.
        let mut samples = sine(1.0, 0.5);
        let at = RATE as usize / 5;
        samples[at] = f32::NAN;
        let envelope = analyze(&samples, RATE);
        assert!(envelope.db.iter().all(|db| db.is_finite()));
        // A 0.5 peak sine's RMS is -9.03 dBFS; one missing sample of 960 in a
        // window moves that by 1e-4 dB.
        for (index, db) in envelope.db.iter().enumerate() {
            assert!(
                (-9.1..=-8.9).contains(db),
                "window {index} is {db} dBFS; a NaN sample is not loudness"
            );
        }
        assert!(envelope.peak_db() > -10.0);
    }

    #[test]
    fn a_burst_is_seen_where_it_is() {
        let mut samples = vec![0.0; RATE as usize];
        let burst = sine(0.5, 0.25);
        let at = (0.5 * f64::from(RATE)) as usize;
        samples[at..at + burst.len()].copy_from_slice(&burst);
        let envelope = analyze(&samples, RATE);
        let loud: Vec<usize> = envelope
            .db
            .iter()
            .enumerate()
            .filter(|(_, db)| **db > -35.0)
            .map(|(i, _)| i)
            .collect();
        assert!(!loud.is_empty());
        assert!(envelope.time_of(loud[0]) > 0.4);
        assert!(envelope.time_of(*loud.last().unwrap()) < 1.1);
    }
}
