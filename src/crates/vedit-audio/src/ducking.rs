// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! Turning a voice envelope into a BGM gain curve and a few linear keys.
//!
//! The curve ducks before a phrase, holds while it is said, and comes
//! back only after a pause. Keys are written where the curve bends, not
//! on a fixed grid, so a sentence with breathing room costs four or five
//! keys rather than a hundred.

use serde::Serialize;

use crate::envelope::Envelope;

/// How the gain follows the voice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DuckingParams {
    /// A frame above this level is speech.
    pub threshold_db: f32,
    /// How far down the BGM goes while speech is present, in dB.
    pub depth_db: f32,
    /// How long the gain takes to reach the ducked level.
    pub attack: f64,
    /// How long the ducked level is held after speech ends.
    pub hold: f64,
    /// How long the gain takes to come back to unity.
    pub release: f64,
    /// How early the duck begins before the first speech frame.
    pub lookahead: f64,
    /// Gaps shorter than this are not allowed to recover.
    pub min_gap: f64,
    /// Spans shorter than this are not speech.
    pub min_speech: f64,
    /// The largest level error the kept keys may have, in dB.
    pub max_error_db: f64,
}

impl Default for DuckingParams {
    fn default() -> DuckingParams {
        DuckingParams {
            threshold_db: -38.0,
            depth_db: 15.0,
            attack: 0.080,
            hold: 0.250,
            release: 0.450,
            lookahead: 0.050,
            min_gap: 0.180,
            min_speech: 0.080,
            max_error_db: 0.20,
        }
    }
}

/// A stretch of voice.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SpeechSpan {
    /// Where it starts on the clip, in seconds.
    pub start: f64,
    /// Where it ends, in seconds.
    pub end: f64,
}

/// One point of BGM gain automation.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct DuckKey {
    /// Where on the clip, in seconds.
    pub at: f64,
    /// Linear gain; one is the BGM as recorded.
    pub gain: f64,
}

impl DuckKey {
    /// The key's gain in dB.
    pub fn db(&self) -> f64 {
        20.0 * self.gain.max(1e-12).log10()
    }
}

/// The BGM automation a voice asks for.
#[derive(Clone, Debug, Serialize)]
pub struct DuckPlan {
    /// The voice spans that drove it.
    pub speech: Vec<SpeechSpan>,
    /// The keys, in time order.
    pub keys: Vec<DuckKey>,
    /// How many seconds of the clip were speech.
    pub speech_seconds: f64,
}

/// Builds the gain curve and its keys for a clip `length` seconds long.
pub fn duck(envelope: &Envelope, params: &DuckingParams, length: f64) -> DuckPlan {
    assert!(length >= 0.0, "a clip length is not below zero");
    let frame = envelope.frame_seconds();
    let mut spans = raw_spans(envelope, params.threshold_db, frame);
    spans = merge(spans, params.min_gap);
    spans.retain(|span| span.end - span.start >= params.min_speech);
    for span in &mut spans {
        span.start = span.start.max(0.0).min(length);
        span.end = span.end.max(0.0).min(length);
    }
    spans.retain(|span| span.end > span.start);

    let floor = 10.0_f64.powf(-f64::from(params.depth_db) / 20.0);
    let ideal: Vec<DuckKey> = sample_curve(&spans, params, floor, length)
        .into_iter()
        .collect();

    let tolerance = (1.0 - 10.0_f64.powf(-params.max_error_db / 20.0)).max(1e-6);
    let mut keys = simplify(&ideal, tolerance);
    keys = thin(keys, length);

    let speech_seconds = spans.iter().map(|span| span.end - span.start).sum();
    DuckPlan {
        speech: spans,
        keys,
        speech_seconds,
    }
}

/// The gain a full duck reaches, `depth_db` below unity.
///
/// The curve only ever ducks: unity is the BGM as recorded, and a depth that
/// is zero, negative or not a number is a setting with no ducking in it rather
/// than an error. A negative depth would put this floor above unity, where
/// `gain.clamp(floor, 1.0)` has no interval to clamp into and panics.
fn duck_floor(depth_db: f32) -> f64 {
    if !depth_db.is_finite() || depth_db <= 0.0 {
        return 1.0;
    }
    // Positive depths are clamped from above as well: a depth of a few hundred
    // dB rounds the floor to zero, which is a gain no key can carry.
    10.0_f64
        .powf(-f64::from(depth_db) / 20.0)
        .clamp(f64::MIN_POSITIVE, 1.0)
}

fn raw_spans(envelope: &Envelope, threshold_db: f32, frame: f64) -> Vec<SpeechSpan> {
    let mut spans = Vec::new();
    let mut start: Option<f64> = None;
    for (index, db) in envelope.db.iter().enumerate() {
        let at = envelope.time_of(index);
        if *db > threshold_db {
            if start.is_none() {
                start = Some((at - frame / 2.0).max(0.0));
            }
        } else if let Some(from) = start.take() {
            spans.push(SpeechSpan {
                start: from,
                end: (at - frame / 2.0).max(from),
            });
        }
    }
    if let Some(from) = start {
        let end = envelope
            .db
            .len()
            .checked_sub(1)
            .map(|last| envelope.time_of(last) + frame / 2.0)
            .unwrap_or(from);
        spans.push(SpeechSpan {
            start: from,
            end: end.max(from),
        });
    }
    spans
}

fn merge(mut spans: Vec<SpeechSpan>, min_gap: f64) -> Vec<SpeechSpan> {
    spans.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut out: Vec<SpeechSpan> = Vec::new();
    for span in spans {
        match out.last_mut() {
            Some(last) if span.start - last.end < min_gap => {
                last.end = last.end.max(span.end);
            }
            _ => out.push(span),
        }
    }
    out
}

fn sample_curve(
    spans: &[SpeechSpan],
    params: &DuckingParams,
    floor: f64,
    length: f64,
) -> Vec<DuckKey> {
    if length <= 0.0 {
        return vec![DuckKey { at: 0.0, gain: 1.0 }];
    }
    let steps = (30.0_f64).max((length * 1000.0).ceil() as f64);
    let step = length / steps;
    let mut keys = Vec::with_capacity(steps as usize + 1);
    for index in 0..=steps as usize {
        let at = (index as f64 * step).min(length);
        keys.push(DuckKey {
            at,
            gain: gain_at(spans, params, floor, at),
        });
    }
    keys
}

fn gain_at(spans: &[SpeechSpan], params: &DuckingParams, floor: f64, at: f64) -> f64 {
    let mut gain = 1.0_f64;
    for span in spans {
        let duck_start = (span.start - params.lookahead).max(0.0);
        let attack_start = duck_start - params.attack;
        let hold_end = span.end + params.hold;
        let release_end = hold_end + params.release;
        let curve = if at <= attack_start {
            1.0
        } else if at < duck_start {
            let t = (at - attack_start) / (duck_start - attack_start).max(1e-9);
            1.0 + (floor - 1.0) * t
        } else if at <= hold_end {
            floor
        } else if at < release_end {
            let t = (at - hold_end) / (release_end - hold_end).max(1e-9);
            floor + (1.0 - floor) * t
        } else {
            1.0
        };
        gain = gain.min(curve);
    }
    gain.clamp(floor, 1.0)
}

/// Ramer-Douglas-Peucker over `(at, gain)`, keeping the bends within
/// `tolerance` of the curve they cut.
fn simplify(points: &[DuckKey], tolerance: f64) -> Vec<DuckKey> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((first, last)) = stack.pop() {
        if last <= first + 1 {
            continue;
        }
        let a = points[first];
        let b = points[last];
        let span = (b.at - a.at).max(1e-12);
        let mut worst = 0.0_f64;
        let mut worst_at = first;
        for (offset, point) in points[first + 1..last].iter().enumerate() {
            let t = (point.at - a.at) / span;
            let line = a.gain + (b.gain - a.gain) * t;
            let error = (point.gain - line).abs();
            if error > worst {
                worst = error;
                worst_at = first + 1 + offset;
            }
        }
        if worst > tolerance {
            keep[worst_at] = true;
            stack.push((first, worst_at));
            stack.push((worst_at, last));
        }
    }
    points
        .iter()
        .enumerate()
        .filter(|(index, _)| keep[*index])
        .map(|(_, point)| *point)
        .collect()
}

/// Keys rounding to the same tick collapse to the last of them, and the
/// clip's ends are always present.
fn thin(mut keys: Vec<DuckKey>, length: f64) -> Vec<DuckKey> {
    if keys.is_empty() {
        keys.push(DuckKey { at: 0.0, gain: 1.0 });
    }
    keys[0].at = 0.0;
    if let Some(last) = keys.last_mut() {
        last.at = length;
    }
    let mut out: Vec<DuckKey> = Vec::with_capacity(keys.len() + 2);
    for key in keys {
        if let Some(last) = out.last_mut()
            && (last.at - key.at).abs() < 1e-9
        {
            *last = key;
            continue;
        }
        out.push(key);
    }
    if out.first().is_none_or(|key| key.at > 0.0) {
        out.insert(0, DuckKey { at: 0.0, gain: 1.0 });
    }
    if out.last().is_none_or(|key| key.at < length) {
        out.push(DuckKey {
            at: length,
            gain: 1.0,
        });
    }
    out
}

/// The curve a key list describes at `at`, as the editor's linear keys
/// do.
pub fn value_at(keys: &[DuckKey], at: f64) -> f64 {
    let Some(first) = keys.first() else {
        return 1.0;
    };
    if at <= first.at {
        return first.gain;
    }
    for pair in keys.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if at <= b.at {
            if b.at <= a.at {
                return b.gain;
            }
            let t = (at - a.at) / (b.at - a.at);
            return a.gain + (b.gain - a.gain) * t;
        }
    }
    keys.last().map_or(1.0, |key| key.gain)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::envelope::{RATE, analyze};

    fn burst(seconds: f64, from: f64, to: f64) -> Vec<f32> {
        let rate = f64::from(RATE);
        let count = (seconds * rate) as usize;
        (0..count)
            .map(|n| {
                let t = n as f64 / rate;
                if (from..to).contains(&t) {
                    0.25 * (2.0 * std::f64::consts::PI * 300.0 * t).sin() as f32
                } else {
                    0.0
                }
            })
            .collect()
    }

    #[test]
    fn one_burst_ducks_and_recovers() {
        let envelope = analyze(&burst(2.0, 0.5, 1.0), RATE);
        let params = DuckingParams::default();
        let plan = duck(&envelope, &params, 2.0);
        assert_eq!(plan.speech.len(), 1);
        let span = plan.speech[0];
        assert!((span.start - 0.5).abs() < 0.03, "{span:?}");
        assert!((span.end - 1.0).abs() < 0.03, "{span:?}");
        let floor = 10.0_f64.powf(-f64::from(params.depth_db) / 20.0);
        let deepest = plan.keys.iter().map(|key| key.gain).fold(1.0_f64, f64::min);
        assert!(
            (deepest - floor).abs() < 1e-6,
            "floor {floor}, got {deepest}"
        );
        assert!((value_at(&plan.keys, 0.0) - 1.0).abs() < 1e-9);
        assert!((value_at(&plan.keys, 2.0) - 1.0).abs() < 1e-9);
        assert!((value_at(&plan.keys, 0.75) - floor).abs() < 1e-6);
        assert!(plan.keys.len() <= 12, "keys: {:?}", plan.keys);
    }

    #[test]
    fn keys_are_sorted_unique_and_bounded() {
        let envelope = analyze(&burst(3.0, 0.4, 0.8), RATE);
        let params = DuckingParams::default();
        let plan = duck(&envelope, &params, 3.0);
        let floor = 10.0_f64.powf(-f64::from(params.depth_db) / 20.0);
        for pair in plan.keys.windows(2) {
            assert!(pair[0].at < pair[1].at, "{:?}", plan.keys);
        }
        for key in &plan.keys {
            assert!(key.gain > 0.0);
            assert!(key.gain <= 1.0 + 1e-12);
            assert!(key.gain >= floor - 1e-12);
        }
        assert_eq!(plan.keys.first().map(|key| key.at), Some(0.0));
        assert_eq!(plan.keys.last().map(|key| key.at), Some(3.0));
    }

    #[test]
    fn a_negative_depth_leaves_the_bgm_alone_instead_of_panicking() {
        // `depth_db` is how far down the BGM goes, so a negative depth asks for
        // a floor above unity and `gain.clamp(floor, 1.0)` had no interval to
        // clamp into. It is a nonsense setting, not a crash: nothing ducks.
        let envelope = analyze(&burst(2.0, 0.5, 1.0), RATE);
        let params = DuckingParams {
            depth_db: -3.0,
            ..DuckingParams::default()
        };
        let plan = duck(&envelope, &params, 2.0);
        assert_eq!(plan.speech.len(), 1, "the voice is still reported");
        assert!(!plan.keys.is_empty());
        for key in &plan.keys {
            assert!(
                (key.gain - 1.0).abs() < 1e-12,
                "a negative depth cannot raise or lower: {key:?}"
            );
        }
        for step in 0..=2000 {
            let at = step as f64 * 0.001;
            assert!((value_at(&plan.keys, at) - 1.0).abs() < 1e-12, "at {at}");
        }
    }

    #[test]
    fn short_gaps_do_not_recover() {
        let mut samples = burst(3.0, 0.4, 0.9);
        let second = burst(3.0, 1.1, 1.6);
        for (out, add) in samples.iter_mut().zip(second) {
            *out += add;
        }
        let envelope = analyze(&samples, RATE);
        let params = DuckingParams {
            min_gap: 0.25,
            ..DuckingParams::default()
        };
        let plan = duck(&envelope, &params, 3.0);
        assert_eq!(plan.speech.len(), 1, "a 200 ms gap is inside min_gap");
    }

    #[test]
    fn the_keys_follow_the_ideal_curve() {
        let envelope = analyze(&burst(4.0, 0.5, 1.1), RATE);
        let params = DuckingParams::default();
        let plan = duck(&envelope, &params, 4.0);
        let floor = 10.0_f64.powf(-f64::from(params.depth_db) / 20.0);
        for step in 0..=4000 {
            let at = step as f64 * 0.001;
            let ideal = gain_at(&plan.speech, &params, floor, at);
            let keyed = value_at(&plan.keys, at);
            let error_db = 20.0 * (keyed / ideal).log10().abs();
            assert!(error_db < 0.25, "at {at}: {error_db} dB");
        }
    }
}
