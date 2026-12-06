// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Comparing two BGM gain trajectories against the sources they duck.
//!
//! The stems are the measurement: a BGM solo before ducking and the same
//! solo after, from each pipeline. Their difference, window by window, is
//! the gain that pipeline actually applied. The voice tells the windows
//! which of them were speech.

use std::path::Path;

use concat_media::samples::{AudioDecoder, AudioOptions, SampleFormat};
use serde::Serialize;

use crate::ducking::{DuckingParams, SpeechSpan};
use crate::envelope::{Envelope, RATE, analyze_file};

/// One pipeline's measured gain ride.
#[derive(Clone, Debug, Serialize)]
pub struct DuckMetrics {
    /// The median gain in speech, in dB.
    pub median_duck_db: f64,
    /// The gentle end of the ride, in dB.
    pub p10_duck_db: f64,
    /// The deep end of the ride, in dB.
    pub p90_duck_db: f64,
    /// The median of each pause's highest gain, in dB. This is how far
    /// the bed comes back between phrases, not its gain 100 ms after a
    /// phrase, which is still inside hold and release.
    pub pause_peak_db: f64,
    /// The least recovered pause, in dB.
    pub pause_peak_min_db: f64,
    /// The most recovered pause, in dB.
    pub pause_peak_max_db: f64,
    /// How many pauses the median and the ends describe.
    pub pause_count: usize,
    /// The largest change between two neighbouring 10 ms windows, in dB.
    pub max_step_db: f64,
    /// Where that change begins, in seconds.
    pub max_step_at_seconds: f64,
    /// How far above unity the gain ever went, in dB.
    pub max_boost_db: f64,
}

/// Two rides and what separates them.
#[derive(Clone, Debug, Serialize)]
pub struct Comparison {
    /// How long the compared sound is, in seconds.
    pub seconds: f64,
    /// The span the voice occupied, in seconds of the clip.
    pub speech_seconds: f64,
    /// The keyframe pipeline's ride.
    pub keyframes: DuckMetrics,
    /// The sidechain compressor's ride.
    pub external: DuckMetrics,
    /// The RMS difference between the two rides on speech frames, in dB.
    pub disagreement_db: f64,
    /// The largest disagreement on speech frames, in dB.
    pub worst_disagreement_db: f64,
    /// Whether the measured differences are below what a listener should
    /// notice: depth within 3 dB of each other, no boost, and no step
    /// over 2 dB in 10 ms.
    pub perceptually_close: bool,
}

/// Compares a keyframe BGM stem and an external one against the same
/// unducked BGM and voice.
pub fn compare(
    voice: impl AsRef<Path>,
    bgm: impl AsRef<Path>,
    keyframes: impl AsRef<Path>,
    external: impl AsRef<Path>,
) -> Result<Comparison, concat_media::Error> {
    let voice = analyze_file(voice)?;
    let bgm = read(bgm)?;
    let keyed = read(keyframes)?;
    let sidechain = read(external)?;
    let len = bgm.len().min(keyed.len()).min(sidechain.len());
    let seconds = len as f64 / f64::from(RATE);
    let key_gain = gain_curve_samples(&bgm[..len], &keyed[..len]);
    let side_gain = gain_curve_samples(&bgm[..len], &sidechain[..len]);
    let runs = speech_runs(&voice, &DuckingParams::default(), key_gain.len());
    Ok(from_gains(seconds, &runs, key_gain, side_gain))
}

/// The same comparison once the files are levels.
pub fn compare_envelopes(
    voice: &Envelope,
    bgm: &Envelope,
    keyed: &Envelope,
    sidechain: &Envelope,
) -> Comparison {
    let seconds = [
        voice.db.len(),
        bgm.db.len(),
        keyed.db.len(),
        sidechain.db.len(),
    ]
    .into_iter()
    .min()
    .unwrap_or(0) as f64
        * 0.010;
    let key_gain = gain_curve(bgm, keyed);
    let side_gain = gain_curve(bgm, sidechain);
    let runs = speech_runs(voice, &DuckingParams::default(), key_gain.len());
    from_gains(seconds, &runs, key_gain, side_gain)
}

fn from_gains(
    seconds: f64,
    runs: &[(usize, usize)],
    key_gain: Vec<f64>,
    side_gain: Vec<f64>,
) -> Comparison {
    let speech_seconds = runs
        .iter()
        .map(|(start, end)| (end - start + 1) as f64 * 0.010)
        .sum();
    let speech: Vec<usize> = runs.iter().flat_map(|(start, end)| *start..=*end).collect();

    let keyframes = metrics(&key_gain, runs);
    let external = metrics(&side_gain, runs);
    let mut squared = 0.0;
    let mut count = 0usize;
    let mut worst = 0.0_f64;
    for index in speech.iter().copied() {
        let a = key_gain[index];
        let b = side_gain[index];
        if a.is_finite() && b.is_finite() {
            let difference = a - b;
            squared += difference * difference;
            worst = worst.max(difference.abs());
            count += 1;
        }
    }
    let disagreement_db = if count == 0 {
        0.0
    } else {
        (squared / count as f64).sqrt()
    };
    let perceptually_close = (keyframes.median_duck_db - external.median_duck_db).abs() <= 3.0
        && keyframes.max_boost_db <= 0.5
        && external.max_boost_db <= 0.5
        && keyframes.max_step_db <= 2.0
        && external.max_step_db <= 2.0;

    Comparison {
        seconds,
        speech_seconds,
        keyframes,
        external,
        disagreement_db,
        worst_disagreement_db: worst,
        perceptually_close,
    }
}

fn read(path: impl AsRef<Path>) -> Result<Vec<f32>, concat_media::Error> {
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
    Ok(samples)
}

/// The gain a stem carries, window by window, by least squares against
/// the source. Unlike a ratio of two RMS levels this stays stable where
/// the source momentarily cancels to almost nothing.
fn gain_curve_samples(source: &[f32], ducked: &[f32]) -> Vec<f64> {
    let window = (f64::from(RATE) * 0.020).round() as usize;
    let hop = (f64::from(RATE) * 0.010).round() as usize;
    if source.len() < window {
        return vec![f64::NAN];
    }
    let mut out = Vec::with_capacity((source.len() - window) / hop + 1);
    let mut start = 0;
    while start + window <= source.len() {
        let mut dot = 0.0_f64;
        let mut energy = 0.0_f64;
        for index in start..start + window {
            let a = f64::from(source[index]);
            let b = f64::from(ducked[index]);
            dot += a * b;
            energy += a * a;
        }
        if energy < 1e-9 {
            out.push(f64::NAN);
        } else {
            let gain = (dot / energy).max(1e-6);
            out.push(20.0 * gain.log10());
        }
        start += hop;
    }
    out
}

fn speech_frames(voice: &Envelope, threshold_db: f32) -> Vec<usize> {
    voice
        .db
        .iter()
        .enumerate()
        .filter(|(_, db)| **db > threshold_db)
        .map(|(index, _)| index)
        .collect()
}

/// The speech runs the ducking itself would see: raw threshold crossings
/// merged across gaps shorter than `min_gap`, then runs shorter than
/// `min_speech` dropped. Without this a breath or a click makes a pause
/// look like many tiny pauses, and none of them gets time to recover.
fn speech_runs(voice: &Envelope, params: &DuckingParams, limit: usize) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for index in speech_frames(voice, params.threshold_db) {
        if index >= limit {
            break;
        }
        match runs.last_mut() {
            Some((_, end)) if index == *end + 1 => *end = index,
            _ => runs.push((index, index)),
        }
    }
    let gap = ((params.min_gap / 0.010).round() as usize).max(1);
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for run in runs {
        match merged.last_mut() {
            Some(last) if run.0 - last.1 < gap => last.1 = run.1,
            _ => merged.push(run),
        }
    }
    let minimum = ((params.min_speech / 0.010).round() as usize).max(1);
    merged.retain(|(start, end)| end - start + 1 >= minimum);
    merged
}

fn gain_curve(source: &Envelope, ducked: &Envelope) -> Vec<f64> {
    source
        .db
        .iter()
        .zip(&ducked.db)
        .map(|(before, after)| {
            if *before <= -70.0 {
                f64::NAN
            } else {
                f64::from(*after) - f64::from(*before)
            }
        })
        .collect()
}

fn metrics(gain: &[f64], runs: &[(usize, usize)]) -> DuckMetrics {
    let mut speech_gains: Vec<f64> = runs
        .iter()
        .flat_map(|(start, end)| gain[*start..=*end].iter().copied())
        .filter(|value| value.is_finite())
        .collect();
    speech_gains.sort_by(f64::total_cmp);
    let median = percentile(&speech_gains, 0.5);
    let p10 = percentile(&speech_gains, 0.1);
    let p90 = percentile(&speech_gains, 0.9);
    let pause_peaks = pause_peaks(gain, runs);
    let pause_peak = percentile(&pause_peaks, 0.5);
    let pause_peak_min = pause_peaks.first().copied().unwrap_or(f64::NAN);
    let pause_peak_max = pause_peaks.last().copied().unwrap_or(f64::NAN);
    let mut max_step = 0.0_f64;
    let mut max_step_at = f64::NAN;
    let mut previous: Option<f64> = None;
    for (index, value) in gain.iter().copied().enumerate() {
        if !value.is_finite() {
            previous = None;
            continue;
        }
        if let Some(last) = previous {
            let step = (value - last).abs();
            if step > max_step {
                max_step = step;
                max_step_at = index as f64 * 0.010;
            }
        }
        previous = Some(value);
    }
    let max_boost = gain
        .iter()
        .copied()
        .filter(|value| value.is_finite())
        .fold(f64::NEG_INFINITY, f64::max)
        .max(0.0);
    DuckMetrics {
        median_duck_db: clean(median),
        p10_duck_db: clean(p10),
        p90_duck_db: clean(p90),
        pause_peak_db: clean(pause_peak),
        pause_peak_min_db: clean(pause_peak_min),
        pause_peak_max_db: clean(pause_peak_max),
        pause_count: pause_peaks.len(),
        max_step_db: clean(max_step),
        max_step_at_seconds: clean(max_step_at),
        max_boost_db: clean(max_boost),
    }
}

/// The highest gain in each pause after a speech run, before the next run.
/// A short pause may not reach unity, and the peak then says how far it
/// did get rather than pretending the hold is the recovery.
fn pause_peaks(gain: &[f64], runs: &[(usize, usize)]) -> Vec<f64> {
    let mut peaks = Vec::new();
    for (index, (_, end)) in runs.iter().enumerate() {
        let until = runs.get(index + 1).map_or(gain.len(), |(start, _)| *start);
        if until <= end + 1 {
            continue;
        }
        let peak = gain[end + 1..until]
            .iter()
            .copied()
            .filter(|value| value.is_finite())
            .fold(f64::NEG_INFINITY, f64::max);
        if peak.is_finite() {
            peaks.push(peak);
        }
    }
    peaks.sort_by(f64::total_cmp);
    peaks
}

fn percentile(sorted: &[f64], fraction: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let at = ((sorted.len() - 1) as f64 * fraction).round() as usize;
    sorted[at]
}

fn clean(value: f64) -> f64 {
    if value.is_finite() {
        (value * 100.0).round() / 100.0
    } else {
        f64::NAN
    }
}

/// The speech spans a comparison keeps for a report, from the same voice
/// envelope the ducking used.
pub fn spans(voice: &Envelope, threshold_db: f32) -> Vec<SpeechSpan> {
    let mut out = Vec::new();
    let mut start = None;
    for (index, db) in voice.db.iter().enumerate() {
        let at = voice.time_of(index);
        if *db > threshold_db {
            start.get_or_insert((at - voice.frame_seconds() / 2.0).max(0.0));
        } else if let Some(from) = start.take() {
            out.push(SpeechSpan {
                start: from,
                end: (at - voice.frame_seconds() / 2.0).max(from),
            });
        }
    }
    out
}

/// The frames of a synthetic envelope, for tests and reports that build
/// levels rather than read files.
pub fn from_windows(db: Vec<f32>) -> Envelope {
    Envelope {
        rate: crate::envelope::RATE,
        window: (crate::envelope::RATE as f64 * 0.020) as usize,
        hop: (crate::envelope::RATE as f64 * 0.010) as usize,
        duration: db.len() as f64 * 0.010,
        db,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_rides_agree() {
        let mut voice = vec![-120.0; 100];
        voice[20..50].fill(-20.0);
        let mut bgm = vec![-30.0; 100];
        bgm[0] = -120.0;
        let mut ducked = bgm.clone();
        for index in 10..20 {
            let amount = 15.0 * (index - 9) as f32 / 10.0;
            ducked[index] -= amount;
        }
        for index in 20..40 {
            ducked[index] = -45.0;
        }
        for index in 40..50 {
            let amount = 15.0 * (50 - index) as f32 / 10.0;
            ducked[index] -= amount;
        }
        let comparison = compare_envelopes(
            &from_windows(voice),
            &from_windows(bgm.clone()),
            &from_windows(ducked.clone()),
            &from_windows(ducked),
        );
        assert!(comparison.perceptually_close);
        assert!(comparison.disagreement_db < 1e-9);
        assert!((comparison.keyframes.median_duck_db + 15.0).abs() < 0.1);
    }

    #[test]
    fn a_shallower_ride_is_not_close() {
        let mut voice = vec![-120.0; 100];
        voice[20..50].fill(-20.0);
        let bgm = vec![-30.0; 100];
        let mut keyed = bgm.clone();
        let mut side = bgm.clone();
        for index in 20..50 {
            keyed[index] = -45.0;
            side[index] = -33.0;
        }
        let comparison = compare_envelopes(
            &from_windows(voice),
            &from_windows(bgm),
            &from_windows(keyed),
            &from_windows(side),
        );
        assert!(!comparison.perceptually_close);
        assert!(comparison.disagreement_db > 10.0);
    }

    #[test]
    fn silent_bgm_windows_do_not_join_the_median() {
        let mut voice = vec![-120.0; 100];
        voice[20..50].fill(-20.0);
        let mut bgm = vec![-30.0; 100];
        bgm[10..20].fill(-120.0);
        let mut ducked = bgm.clone();
        for index in 20..50 {
            ducked[index] = -45.0;
        }
        let comparison = compare_envelopes(
            &from_windows(voice),
            &from_windows(bgm),
            &from_windows(ducked.clone()),
            &from_windows(ducked),
        );
        assert!(comparison.keyframes.median_duck_db.is_finite());
    }

    #[test]
    fn pause_peak_is_how_far_the_bed_comes_back() {
        let gain = vec![-15.0; 100];
        let runs = [(10, 19)];
        let peaks = pause_peaks(&gain, &runs);
        assert_eq!(peaks.len(), 1);
        assert!((peaks[0] + 15.0).abs() < 1e-9);

        let mut recovered = gain;
        recovered[30..].fill(0.0);
        assert!(pause_peaks(&recovered, &runs)[0].abs() < 1e-9);
    }

    #[test]
    fn a_breath_does_not_split_a_speech_run() {
        let mut voice = vec![-120.0; 100];
        voice[10..20].fill(-20.0);
        voice[25..35].fill(-20.0);
        let params = DuckingParams::default();
        let runs = speech_runs(&from_windows(voice), &params, 100);
        assert_eq!(runs, vec![(10, 34)]);
    }

    #[test]
    fn max_step_points_at_the_window_it_begins() {
        let mut gain = vec![0.0; 100];
        gain[40..].fill(-15.0);
        let metrics = metrics(&gain, &[]);
        assert!((metrics.max_step_db - 15.0).abs() < 1e-9);
        assert!((metrics.max_step_at_seconds - 0.40).abs() < 1e-9);
    }

    #[test]
    fn a_constant_gain_measures_its_db() {
        let source: Vec<f32> = (0..48_000)
            .map(|index| (index as f64 * 0.037).sin() as f32 * 0.2)
            .collect();
        let ducked: Vec<f32> = source.iter().map(|sample| sample * 0.5).collect();
        let gain = gain_curve_samples(&source, &ducked);
        assert!(!gain.is_empty());
        for value in gain {
            assert!((value + 6.02).abs() < 0.01, "{value}");
        }
    }
}
