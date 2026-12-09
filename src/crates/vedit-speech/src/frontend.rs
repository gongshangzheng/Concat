// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The front end both Chinese models read: Kaldi filterbanks, the low frame
//! rate splice, and the mean/variance the model's `am.mvn` carries.
//!
//! Neither ONNX graph takes sound. `models/manifest.toml` says what they take
//! instead: 560 columns per frame, which is 80 mel filterbanks spliced seven
//! frames wide every six, then shifted and scaled by the statistics in
//! `am.mvn`. Every number here was read off the reference implementation the
//! A/B experiment ran, and this module is the port of it:
//!
//! | Step | Reference | Here |
//! | --- | --- | --- |
//! | samples to fbank | `torchaudio.compliance.kaldi.fbank`, reached through `funasr.utils.fbank` and `funasr/frontends/wav_frontend.py`'s `WavFrontend.forward` | [`Fbank`] |
//! | splice + shift | `wav_frontend.py`'s `apply_lfr` then `apply_cmvn`, in that order | [`apply_lfr`], [`apply_cmvn`] |
//! | both graphs' input | 560 = `n_mels` 80 × `lfr_m` 7, spliced **by frame**: each row is seven consecutive frames' 80 mel values, oldest first, so column `k * 80 + j` is mel `j` of the `k`-th frame in the window | [`apply_lfr`] |
//!
//! ## What the numbers are, and where each came from
//!
//! **Frame grid.** `frame_length` is 25 ms and `frame_shift` 10 ms, both
//! Floats in the config and both truncated to samples the way
//! `torchaudio`'s `_get_waveform_and_window_properties` truncates them: 400
//! samples per frame, 160 between frames, so frame `t` starts at sample
//! `t * 160`. The count with `snip_edges=True` - which the model's
//! `config.yaml` defaults to - is `1 + (n - 400) / 160`, integer division:
//! a frame that does not fit inside the clip is not emitted, and no padding
//! or reflection is added. A clip shorter than 400 samples yields no frames.
//! The FFT window is `_next_power_of_2(400)` = 512, the 400 samples padded
//! with zeros on the right.
//!
//! **Per frame.** In this order, as `_get_window` does it: dither is off (the
//! model's default of 1.0 is the one thing the reference deliberately does
//! not do - `models/verify-chinese-onnx.py` turns it off on both sides
//! because one frame of this clip encodes `在` against `再` by 0.08 of a
//! logit); the frame's mean is subtracted (`remove_dc_offset`); pre-emphasis
//! by 0.97 against the previous sample, the frame's first sample against
//! itself (`mode="replicate"`); a **symmetric** Hamming window,
//! `0.54 - 0.46 cos(2πi/(N-1))` with `N` = 400, not the periodic one; then
//! the power spectrum `|rfft|²`.
//!
//! **Mel banks.** 80 triangular filters between 20 Hz and
//! `high_freq = 0`, which `get_mel_banks` reads as Nyquist, so 8000 Hz. The
//! scale is Kaldi's, `1127 ln(1 + f/700)`, and the filters are **not**
//! normalised by area: each is the raw triangle. Filters are spaced over
//! `num_bins + 1` intervals, so the first and last are half triangles, and
//! the matrix covers `window_length_padded / 2` = 256 bins: the Nyquist bin
//! is dropped (`mel_energies` is padded with a zero column), which is why
//! [`Fbank`] sums bins `0..256` and not `0..=256`. The result is
//! `ln(max(energy, f32::EPSILON))`.
//!
//! **Splice.** `apply_lfr` is a strided view: `ceil(frames / 6)` windows,
//! window `i` covering frames `[6i, 6i + 7)` of a buffer that has three
//! copies of frame 0 **in front of** the first real frame - the left context
//! the model was trained with - and, when the buffer is too short for the
//! last window, `num_padding` more copies of the last frame behind it.
//! `num_padding` is the count `apply_lfr` computes, not `7 - leftover`:
//! `(2m - 2T + (T_lfr - 1 + last_idx) n) / 2 * (T_lfr - last_idx)` rows.
//!
//! **Shift and scale.** `apply_cmvn` runs *after* the splice, on the spliced
//! 560 columns, and in this order: `x += mean`, then `x *= var` - Kaldi's
//! `<AddShift>` then `<Rescale>`, read out of `am.mvn` by `load_cmvn`. The
//! file's two rows are not mean and standard deviation but the shift and the
//! **inverse** deviation, which is why nothing here divides.
//!
//! The same two steps are what the graphs' own metadata carries
//! (`neg_mean`, `inv_stddev` for SenseVoice), and `am.mvn` is where they came
//! from; reading the file keeps one source of truth for both graphs, whose
//! `am.mvn` is the same eleven kilobytes.

use std::path::Path;

use crate::Fail;

/// The rate both models hear at. A clip at any other rate has to be resampled
/// before it gets here.
pub const RATE: usize = 16_000;

/// Samples a frame covers: `frame_length` 25 ms.
const FRAME_LENGTH: usize = 400;
/// Samples between frames: `frame_shift` 10 ms.
const FRAME_SHIFT: usize = 160;
/// The FFT's size: 400 rounded up to a power of two.
const N_FFT: usize = 512;
/// Mel filters per frame, `n_mels`.
const MELS: usize = 80;
/// The lowest frequency a filter starts at, `low_freq`.
const LOW_FREQ: f64 = 20.0;
/// Pre-emphasis.
const PREEMPHASIS: f32 = 0.97;
/// What a filterbank energy is kept off zero by: `torch.finfo(torch.float).eps`.
const ENERGY_FLOOR: f32 = f32::EPSILON;

/// The model's mean and variance, as `am.mvn` carries them.
#[derive(Clone, Debug)]
pub struct Mvn {
    /// The shift added to every column: `<AddShift>`.
    pub mean: Vec<f32>,
    /// The scale every column is multiplied by: `<Rescale>`, an inverse
    /// deviation.
    pub scale: Vec<f32>,
}

impl Mvn {
    /// Read the two rows out of an `am.mvn`.
    ///
    /// The file is Kaldi's text form: a `<AddShift>` section with a
    /// `<LearnRateCoef>` row under it carrying the shift, and a `<Rescale>`
    /// section carrying the scale. `funasr/frontends/wav_frontend.py`'s
    /// `load_cmvn` reads exactly those two rows, and so does this.
    pub fn read(path: &Path) -> Result<Self, Fail> {
        let text = std::fs::read_to_string(path).map_err(|error| Fail::Mvn {
            path: path.to_path_buf(),
            why: error.to_string(),
        })?;
        let mut mean = None;
        let mut scale = None;
        let lines: Vec<&str> = text
            .lines()
            .filter(|line| !line.split_whitespace().next().is_none())
            .collect();
        let mut index = 0;
        while index < lines.len() {
            let fields: Vec<&str> = lines[index].split_whitespace().collect();
            let section = fields.first().copied().unwrap_or("");
            if section == "<AddShift>" || section == "<Rescale>" {
                // The row under the marker, not the marker: `load_cmvn`
                // reads `lines[i + 1]` and takes its fields `3..len - 1`.
                let next: Vec<&str> = lines
                    .get(index + 1)
                    .map(|line| line.split_whitespace().collect())
                    .unwrap_or_default();
                if next.first() == Some(&"<LearnRateCoef>") && next.len() > 4 {
                    let numbers: Vec<f32> = next[3..next.len() - 1]
                        .iter()
                        .filter_map(|field| field.parse().ok())
                        .collect();
                    if section == "<AddShift>" {
                        mean = Some(numbers);
                    } else {
                        scale = Some(numbers);
                    }
                }
                index += 1;
            }
            index += 1;
        }
        let (Some(mean), Some(scale)) = (mean, scale) else {
            return Err(Fail::Mvn {
                path: path.to_path_buf(),
                why: "no <AddShift>/<Rescale> statistics".to_owned(),
            });
        };
        if mean.len() != scale.len() || mean.is_empty() {
            return Err(Fail::Mvn {
                path: path.to_path_buf(),
                why: format!(
                    "{} shifts and {} scales do not pair up",
                    mean.len(),
                    scale.len()
                ),
            });
        }
        Ok(Self { mean, scale })
    }
}

/// The filterbanks, the splice and the statistics: everything between sound
/// and what a graph takes.
#[derive(Clone, Debug)]
pub struct FrontEnd {
    /// The 400-point symmetric Hamming window.
    window: Vec<f32>,
    /// The 80 filters as `(first bin, weights from there)`.
    filters: Vec<(usize, Vec<f32>)>,
    /// The FFT's twiddles, by stage.
    twiddles: Vec<Vec<(f32, f32)>>,
    /// Where each stage's butterflies pair up, already bit-reversed.
    rev: Vec<usize>,
    /// Frames spliced into one row: `lfr_m`.
    window_frames: usize,
    /// Frames between rows: `lfr_n`.
    step_frames: usize,
    /// The shift and scale, when the model has them.
    mvn: Option<Mvn>,
}

impl FrontEnd {
    /// The front end both models use: 80 mels, seven frames spliced every
    /// six, the `am.mvn` at `mvn` applied last. `mvn` is `None` only for a
    /// graph that carries its own statistics.
    pub fn new(mvn: Option<Mvn>) -> Self {
        let window = (0..FRAME_LENGTH)
            .map(|i| {
                let phase = 2.0 * std::f64::consts::PI * i as f64 / (FRAME_LENGTH - 1) as f64;
                (0.54 - 0.46 * phase.cos()) as f32
            })
            .collect();
        Self {
            window,
            filters: mel_filters(),
            twiddles: twiddles(),
            rev: bit_reversal(),
            window_frames: 7,
            step_frames: 6,
            mvn,
        }
    }

    /// The same, from `config.yaml`'s `lfr_m` and `lfr_n` and its `am.mvn`.
    pub fn from_config(mvn: Option<Mvn>, lfr_m: usize, lfr_n: usize) -> Self {
        let mut front = Self::new(mvn);
        front.window_frames = lfr_m.max(1);
        front.step_frames = lfr_n.max(1);
        front
    }

    /// The columns a row has: `n_mels * lfr_m`, 560 for both models.
    pub fn columns(&self) -> usize {
        MELS * self.window_frames
    }

    /// Sound to the rows a graph takes: `(features, rows)`, row-major, each
    /// row [`Self::columns`] wide.
    pub fn features(&self, pcm: &[f32]) -> (Vec<f32>, usize) {
        let (fbank, frames) = self.fbank(pcm);
        let (mut spliced, rows) =
            apply_lfr(&fbank, frames, MELS, self.window_frames, self.step_frames);
        if let Some(mvn) = &self.mvn {
            apply_cmvn(&mut spliced, rows, mvn);
        }
        (spliced, rows)
    }

    /// The 80 mel filterbanks, one row per frame, and how many frames.
    ///
    /// Every step is `torchaudio`'s, in its order; see the module
    /// documentation for which and why.
    pub fn fbank(&self, pcm: &[f32]) -> (Vec<f32>, usize) {
        if pcm.len() < FRAME_LENGTH {
            return (Vec::new(), 0);
        }
        let frames = 1 + (pcm.len() - FRAME_LENGTH) / FRAME_SHIFT;
        let mut out = vec![0.0f32; frames * MELS];
        let mut frame = vec![0.0f32; FRAME_LENGTH];
        let mut re = vec![0.0f32; N_FFT];
        let mut im = vec![0.0f32; N_FFT];
        let mut power = [0.0f32; N_FFT / 2];
        for index in 0..frames {
            let start = index * FRAME_SHIFT;
            // `upsacle_samples`: the model reads int16-scale samples.
            for (k, sample) in frame.iter_mut().enumerate() {
                *sample = pcm[start + k] * 32768.0;
            }
            let mean: f32 = frame.iter().sum::<f32>() / FRAME_LENGTH as f32;
            for sample in frame.iter_mut() {
                *sample -= mean;
            }
            // Pre-emphasis, the first sample against itself.
            let mut previous = frame[0];
            for sample in frame.iter_mut() {
                let now = *sample;
                *sample = now - PREEMPHASIS * previous;
                previous = now;
            }
            for (k, sample) in frame.iter().enumerate() {
                re[k] = sample * self.window[k];
            }
            // The window sits at the front of the FFT's frame and the rest is
            // zeros: `padded_window_size != window_size` pads on the right.
            re[FRAME_LENGTH..].iter_mut().for_each(|x| *x = 0.0);
            im.iter_mut().for_each(|x| *x = 0.0);
            self.fft(&mut re, &mut im);
            for (bin, value) in power.iter_mut().enumerate() {
                *value = re[bin] * re[bin] + im[bin] * im[bin];
            }
            for (mel, (first, weights)) in self.filters.iter().enumerate() {
                let mut energy = 0.0f32;
                for (offset, weight) in weights.iter().enumerate() {
                    energy += weight * power[first + offset];
                }
                out[index * MELS + mel] = energy.max(ENERGY_FLOOR).ln();
            }
        }
        (out, frames)
    }

    /// A 512-point forward FFT, in place.
    fn fft(&self, re: &mut [f32], im: &mut [f32]) {
        for (i, j) in self.rev.iter().enumerate() {
            if i < *j {
                re.swap(i, *j);
                im.swap(i, *j);
            }
        }
        let mut span = 2;
        for stage in &self.twiddles {
            let half = span / 2;
            let mut base = 0;
            while base < N_FFT {
                for (k, &(cos, sin)) in stage.iter().enumerate() {
                    let a = base + k;
                    let b = a + half;
                    let (br, bi) = (re[b], im[b]);
                    let tr = br * cos - bi * sin;
                    let ti = br * sin + bi * cos;
                    re[b] = re[a] - tr;
                    im[b] = im[a] - ti;
                    re[a] += tr;
                    im[a] += ti;
                }
                base += span;
            }
            span *= 2;
        }
    }
}

/// The twiddles of each butterfly stage of a 512-point FFT.
fn twiddles() -> Vec<Vec<(f32, f32)>> {
    let mut stages = Vec::new();
    let mut span = 2;
    while span <= N_FFT {
        let half = span / 2;
        stages.push(
            (0..half)
                .map(|k| {
                    let angle = -2.0 * std::f64::consts::PI * k as f64 / span as f64;
                    (angle.cos() as f32, angle.sin() as f32)
                })
                .collect(),
        );
        span *= 2;
    }
    stages
}

/// The bit-reversal permutation of a 512-point FFT.
fn bit_reversal() -> Vec<usize> {
    let bits = N_FFT.trailing_zeros();
    (0..N_FFT)
        .map(|i| {
            let mut out = 0;
            for bit in 0..bits {
                if i & (1 << bit) != 0 {
                    out |= 1 << (bits - 1 - bit);
                }
            }
            out
        })
        .collect()
}

/// The 80 triangular filters over the 256 bins below Nyquist.
///
/// `get_mel_banks`, with `low_freq` 20 Hz, `high_freq` Nyquist, no VTLN, and
/// Kaldi's own mel scale. Each filter is kept from its first non-zero weight
/// to its last, with the bin the run starts at.
fn mel_filters() -> Vec<(usize, Vec<f32>)> {
    let bins = N_FFT / 2;
    let rate = RATE as f64;
    let nyquist = 0.5 * rate;
    let high = nyquist;
    let fft_bin_width = rate / N_FFT as f64;
    let mel = |hz: f64| 1127.0 * (1.0 + hz / 700.0).ln();
    let mel_low = mel(LOW_FREQ);
    let mel_high = mel(high);
    let delta = (mel_high - mel_low) / (MELS + 1) as f64;
    let bin_mels: Vec<f64> = (0..bins).map(|k| mel(fft_bin_width * k as f64)).collect();
    (0..MELS)
        .map(|m| {
            let left = mel_low + m as f64 * delta;
            let centre = mel_low + (m as f64 + 1.0) * delta;
            let right = mel_low + (m as f64 + 2.0) * delta;
            let weights: Vec<f32> = bin_mels
                .iter()
                .map(|value| {
                    let up = (value - left) / (centre - left);
                    let down = (right - value) / (right - centre);
                    up.min(down).max(0.0) as f32
                })
                .collect();
            let first = weights.iter().position(|&w| w > 0.0).unwrap_or(0);
            let last = weights.iter().rposition(|&w| w > 0.0).unwrap_or(first);
            (first, weights[first..=last].to_vec())
        })
        .collect()
}

/// The low frame rate splice: `ceil(frames / step)` rows of `window` frames
/// each, three copies of the first frame in front of the buffer and the last
/// frame repeated behind it when the tail does not fill a row.
///
/// This is `apply_lfr` in `funasr/frontends/wav_frontend.py`, including its
/// `num_padding` arithmetic - which is not `window - leftover` but
/// `(2m - 2T + (rows - 1 + last) n) / 2 * (rows - last)` rows, so a clip
/// whose frames do not divide evenly gets more copies of the last frame than
/// a plain window would need.
pub fn apply_lfr(
    fbank: &[f32],
    frames: usize,
    columns: usize,
    window: usize,
    step: usize,
) -> (Vec<f32>, usize) {
    if frames == 0 {
        return (Vec::new(), 0);
    }
    let left = (window - 1) / 2;
    let rows = frames.div_ceil(step);
    let mut buffer: Vec<f32> = Vec::with_capacity((left + frames) * columns);
    for _ in 0..left {
        buffer.extend_from_slice(&fbank[..columns]);
    }
    buffer.extend_from_slice(&fbank[..frames * columns]);
    let total = frames + left;
    let last = (total.saturating_sub(window)) / step + 1;
    // `total` can be below `last * step`: with one or two frames the last row
    // starts at frame six, past the end of a four- or five-frame buffer. That
    // subtraction has to saturate as well; wrapping here panicked a debug build
    // on any clip between 400 and 719 samples at 16 kHz.
    let needed = window.saturating_sub(total.saturating_sub(last * step));
    if needed > 0 {
        let padding =
            (2 * window) as f64 - 2.0 * total as f64 + (rows - 1 + last) as f64 * step as f64;
        let copies = (padding / 2.0 * (rows - last) as f64) as usize;
        let last_row = &fbank[(frames - 1) * columns..frames * columns];
        for _ in 0..copies.max(1) {
            buffer.extend_from_slice(last_row);
        }
    }
    let mut out = Vec::with_capacity(rows * window * columns);
    for row in 0..rows {
        let start = row * step * columns;
        let need = start + window * columns;
        if need <= buffer.len() {
            out.extend_from_slice(&buffer[start..need]);
        } else {
            // The reference would read past the buffer here; the last row is
            // repeated instead, which is what its padding is for.
            let available = buffer[start..].to_vec();
            out.extend_from_slice(&available);
            while out.len() < (row + 1) * window * columns {
                let tail = out[out.len() - columns..].to_vec();
                out.extend_from_slice(&tail);
            }
        }
    }
    (out, rows)
}

/// `x += mean; x *= scale`, every row, as `apply_cmvn` does after the splice.
pub fn apply_cmvn(features: &mut [f32], rows: usize, mvn: &Mvn) {
    let columns = mvn.mean.len();
    if columns == 0 || rows == 0 {
        return;
    }
    for row in features.chunks_mut(columns).take(rows) {
        for (value, (mean, scale)) in row.iter_mut().zip(mvn.mean.iter().zip(&mvn.scale)) {
            *value = (*value + mean) * scale;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clip_shorter_than_a_frame_has_no_frames() {
        let front = FrontEnd::new(None);
        assert_eq!(front.fbank(&[0.0; 399]).1, 0);
        assert_eq!(front.fbank(&[0.0; 400]).1, 1);
        assert_eq!(front.fbank(&[0.0; 559]).1, 1);
        assert_eq!(front.fbank(&[0.0; 560]).1, 2);
    }

    #[test]
    fn a_one_or_two_frame_clip_splices_instead_of_underflowing() {
        // `total - last * step` is below zero for the first two frames, and
        // usize subtraction panics in a debug build rather than wrapping. A
        // 16 kHz clip of 400..720 samples is exactly that range, so the whole
        // filterbank-to-graph path was unreachable for a clip under 45 ms.
        let front = FrontEnd::new(None);
        for length in [400usize, 559, 560, 719] {
            let pcm = vec![0.25_f32; length];
            let frames = front.fbank(&pcm).1;
            assert!(frames <= 2, "{length} samples are {frames} frames");
            let (features, rows) = front.features(&pcm);
            assert_eq!(rows, 1, "ceil({frames} / 6) rows for {length} samples");
            assert_eq!(features.len(), rows * 560, "{length} samples");
            assert!(features.iter().all(|x| x.is_finite()));
        }
        // The tail is the last frame repeated until the window is full, which
        // is what the reference's `num_padding` copies are: a one-frame clip's
        // row is seven copies of that frame, and a two-frame clip's row is four
        // of the first and three of the second.
        let front = FrontEnd::new(None);
        for length in [400usize, 560] {
            let pcm: Vec<f32> = (0..length).map(|i| i as f32 / length as f32).collect();
            let (fbank, frames) = front.fbank(&pcm);
            let (spliced, rows) = apply_lfr(&fbank, frames, MELS, 7, 6);
            assert_eq!(rows, 1, "{length} samples");
            for window in 0..7usize {
                // Three copies of frame 0 in front, then the frames, then the
                // last frame again for as long as the window needs.
                let want = window.saturating_sub(3).min(frames - 1);
                assert_eq!(
                    &spliced[window * MELS..(window + 1) * MELS],
                    &fbank[want * MELS..(want + 1) * MELS],
                    "{length} samples, window {window}"
                );
            }
        }
    }

    #[test]
    fn the_splice_starts_with_three_copies_of_the_first_frame() {
        // Five frames of four columns each; rows are windows of seven every
        // six, and the buffer starts with frame 0 three times.
        let frames = 5;
        let columns = 4;
        let fbank: Vec<f32> = (0..frames * columns).map(|i| i as f32).collect();
        let (spliced, rows) = apply_lfr(&fbank, frames, columns, 7, 6);
        assert_eq!(rows, 1, "ceil(5 / 6)");
        assert_eq!(spliced.len(), 7 * columns);
        // Three copies of frame 0 - `(lfr_m - 1) / 2` of them, in front of
        // the buffer - then frames 0, 1, 2 and 3.
        assert_eq!(&spliced[..columns], &[0.0, 1.0, 2.0, 3.0]);
        assert_eq!(&spliced[3 * columns..4 * columns], &[0.0, 1.0, 2.0, 3.0]);
        assert_eq!(&spliced[4 * columns..5 * columns], &[4.0, 5.0, 6.0, 7.0]);
        assert_eq!(&spliced[6 * columns..], &[12.0, 13.0, 14.0, 15.0]);
    }

    #[test]
    fn the_splice_pads_the_tail_with_the_last_frame() {
        let frames = 8;
        let columns = 2;
        let fbank: Vec<f32> = (0..frames * columns).map(|i| i as f32).collect();
        let (spliced, rows) = apply_lfr(&fbank, frames, columns, 7, 6);
        assert_eq!(rows, 2, "ceil(8 / 6)");
        // Row 1 covers padded rows 6..13: frames 3..8 and then the tail.
        assert_eq!(spliced.len(), rows * 7 * columns);
        let row = &spliced[7 * columns..];
        assert_eq!(&row[..columns], &[6.0, 7.0], "frame 3");
        assert_eq!(&row[4 * columns..5 * columns], &[14.0, 15.0], "frame 7");
        assert_eq!(&row[6 * columns..], &[14.0, 15.0], "the last frame, again");
    }

    #[test]
    fn cmvn_shifts_then_scales() {
        let mvn = Mvn {
            mean: vec![1.0, -2.0],
            scale: vec![2.0, 0.5],
        };
        let mut features = vec![0.0, 0.0, 1.0, 1.0];
        apply_cmvn(&mut features, 2, &mvn);
        assert_eq!(features, vec![2.0, -1.0, 4.0, -0.5]);
    }

    #[test]
    fn an_mvn_file_is_read_the_way_load_cmvn_reads_it() {
        let dir = std::env::temp_dir().join("vedit-speech-mvn");
        std::fs::create_dir_all(&dir).expect("a directory");
        let path = dir.join("synthetic-am.mvn");
        std::fs::write(
            &path,
            "<AddShift> 2 2\n<LearnRateCoef> 0 [ -1.5 2.5 ] 0 \n\
             <Rescale> 2 2\n<LearnRateCoef> 0 [ 0.5 3.0 ] 0 \n",
        )
        .expect("a fixture");
        let mvn = Mvn::read(&path).expect("two rows");
        assert_eq!(mvn.mean, vec![-1.5, 2.5]);
        assert_eq!(mvn.scale, vec![0.5, 3.0]);
    }

    #[test]
    fn a_tone_becomes_finite_finite_features() {
        // One second of 440 Hz: 98 frames, 98 rows (ceil(98 / 6) = 17), each
        // 560 wide.
        let pcm: Vec<f32> = (0..RATE)
            .map(|i| 0.25 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / RATE as f32).sin())
            .collect();
        let front = FrontEnd::new(None);
        let (fbank, frames) = front.fbank(&pcm);
        assert_eq!(frames, 98, "1 + (16000 - 400) / 160");
        assert_eq!(fbank.len(), frames * MELS);
        assert!(fbank.iter().all(|x| x.is_finite()));
        let (features, rows) = front.features(&pcm);
        assert_eq!(rows, 17, "ceil(98 / 6)");
        assert_eq!(features.len(), rows * 560);
        assert!(features.iter().all(|x| x.is_finite()));
        // A tone at one frequency lights the filters around it and not the
        // far end of the band. The margin is 5 nepers - 22 dB - and not more:
        // the frame is 400 samples zero-padded to 512, whose leakage puts
        // about -45 dB of a 440 Hz tone into the top filter, which is a real
        // value rather than the floor.
        let row = &fbank[30 * MELS..31 * MELS];
        let loudest = row
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .expect("a filter")
            .0;
        assert!(
            (10..25).contains(&loudest),
            "440 Hz lands near the bottom of the band, filter {loudest}: {row:?}"
        );
        assert!(
            row[79] < row[loudest] - 5.0,
            "the top of the band stays quiet: filter 79 is {} against {}",
            row[79],
            row[loudest]
        );
    }
}
