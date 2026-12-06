// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! How long a file is, in both of the clocks the app keeps it in.
//!
//! [`concat_media::probe`] states a container's duration in **seconds**;
//! the document stores that same instant in **ticks**, of which a second
//! is [`TICKS_PER_SECOND`] = 705 600 000. There is one clock, sampled
//! twice, and the ratio between the two readings is 705 600 000 - not
//! 1 000 000 000.
//!
//! This module exists because that ratio was read as nanoseconds once, and
//! the misreading reached a report as a defect. The 3.8 task book opened
//! with "`media.import` records a duration that is 0.7056 of the true one".
//! The numbers behind it were a 20.000 s file probed as `duration: 20.0`
//! and imported as `media.length: 14_112_000_000`. Taken for nanoseconds,
//! 14 112 000 000 reads as 14.112 s - and `705_600_000 / 1_000_000_000`
//! = 0.7056, which is where every "a fixed 0.7056 of the truth" claim came
//! from. Taken for what it is, `14_112_000_000 / 705_600_000` = 20.000000:
//! the import is exact, and neither `concat_media::probe` nor
//! [`crate::media::MediaSummary::to_new_media`] ever scaled a length.
//!
//! The same misreading is behind the "compressed time" seen in the caption
//! commands in the same reproduction: a cue placed at `start = 0.05` lands
//! at 35 280 000 ticks, which is 0.05 s, and was reported as 0.035 s; 9.83
//! lands at 6 936 048 000 (reported 6.936) and 18.065 at 12 746 664 000
//! (reported 12.747). One clock, read as if it were another, is all that
//! was ever wrong - so the tests below are the guard against reading it
//! that way again, and nothing here asks the import path to change.
//!
//! The three of them: a WAV of a whole number of seconds, an MP4 and a MOV
//! of a whole number of frames, and the 20-second file whose tick count is
//! written out in full so that a tick taken for a nanosecond - or a
//! `TICKS_PER_SECOND` changed to 10^9 - fails in the open.

use std::path::Path;

use concat_core::frame::Frame;
use concat_core::time::FrameRate;
use concat_doc::TICKS_PER_SECOND;
use concat_media::{EncodeOptions, Encoder, FrameSink, RateMode, VideoCodec};

use crate::media;

/// The rate every WAV below is written at: 48 kHz, one channel, sixteen
/// bits a sample.
const WAV_RATE: u32 = 48_000;

/// The picture the encoded files are, small enough to encode inline and
/// even on both sides for the encoder's chroma.
const WIDTH: u32 = 160;
const HEIGHT: u32 = 90;

/// A silent PCM WAV of `samples` samples at [`WAV_RATE`]: RIFF, `fmt `,
/// `data`, no metadata a demuxer could take for a length of its own.
fn write_silence(path: &Path, samples: u32) {
    let data = vec![0u8; samples as usize * 2];
    let mut bytes = Vec::with_capacity(44 + data.len());
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    // PCM
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&WAV_RATE.to_le_bytes());
    // byte rate, then block align
    bytes.extend_from_slice(&(WAV_RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&data);
    std::fs::write(path, bytes).expect("writes the wav");
}

/// A silent picture of exactly `frames` frames at thirty a second, in the
/// container `path`'s extension names.
fn encode_frames(path: &Path, frames: u32) {
    let options = EncodeOptions {
        codec: VideoCodec::H264,
        preset: "ultrafast".to_owned(),
        crf: 18,
        rate_mode: RateMode::Vbr,
        bitrate_kbps: 0,
        ten_bit: false,
        color_range: concat_media::ColorRange::Limited,
        hardware: false,
        threads: 0,
        software_only: true,
    };
    let mut encoder = Encoder::create(path, WIDTH, HEIGHT, FrameRate::THIRTY, &options)
        .expect("the linked FFmpeg encodes");
    let mut frame = Frame::black(WIDTH, HEIGHT);
    for index in 0..frames {
        // Not the same picture every frame, so the encoder has nothing to
        // collapse and the file really holds `frames` of them.
        frame.fill([(index % 200 + 20) as u8, 60, 200, 255]);
        encoder.write_frame(&frame).expect("writes a frame");
    }
    encoder.finish().expect("finishes the picture");
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The document's length for a probed file, in ticks.
fn ticks_of(path: &Path) -> i64 {
    media::probe(&text(path))
        .expect("probes the file")
        .to_new_media()
        .length
        .expect("a sound or a picture has a length")
        .get()
}

/// A WAV of a whole number of seconds imports at exactly that many
/// seconds: the probe's own duration, and the document's ticks divided by
/// [`TICKS_PER_SECOND`], are the same number.
#[test]
fn a_wav_imports_at_its_true_length() {
    const SECONDS: i64 = 7;
    let dir = tempfile::tempdir().expect("a scratch folder");
    let path = dir.path().join("seven-seconds.wav");
    write_silence(&path, SECONDS as u32 * WAV_RATE);

    let probed = media::probe(&text(&path)).expect("probes the wav");
    let duration = probed.duration.expect("a wav states its length");
    let one_sample = 1.0 / f64::from(WAV_RATE);
    assert!(
        (duration - SECONDS as f64).abs() <= one_sample,
        "the probe said {duration} s for a {SECONDS} s wav"
    );

    let length = probed
        .to_new_media()
        .length
        .expect("sound has a length")
        .get();
    assert_eq!(
        length,
        SECONDS * TICKS_PER_SECOND,
        "{length} ticks is not {SECONDS} s of {TICKS_PER_SECOND} a second"
    );

    // And the way back: the document's ticks, read at the document's own
    // rate, are the seconds the probe stated - to the nearest tick, since
    // a tick is the finest the document keeps.
    let read_back = length as f64 / TICKS_PER_SECOND as f64;
    assert!(
        (read_back - duration).abs() <= 1.0 / TICKS_PER_SECOND as f64,
        "the probe said {duration} s and the document kept {read_back} s"
    );
    // A frame's slack is what a container that states its length loosely
    // could ever need; a scaled clock would miss by 0.296 s in every 0.42.
    assert!(
        (read_back - SECONDS as f64).abs() <= 1.0 / 30.0,
        "the document kept {read_back} s for a {SECONDS} s file"
    );
}

/// The same number of frames is the same length of time in an MP4 and in a
/// MOV, and both containers are read into the document at their true
/// length. Two containers, not one: a muxer's own clock is exactly what a
/// unit misreading is mistaken for.
#[test]
fn an_mp4_and_a_mov_of_the_same_frames_report_the_same_length() {
    const FRAMES: u32 = 60;
    let seconds = f64::from(FRAMES) / 30.0;
    let one_frame = 1.0 / 30.0;
    let dir = tempfile::tempdir().expect("a scratch folder");

    for extension in ["mp4", "mov"] {
        let path = dir.path().join(format!("two-seconds.{extension}"));
        encode_frames(&path, FRAMES);

        let probed = media::probe(&text(&path)).expect("probes the picture");
        let duration = probed
            .duration
            .unwrap_or_else(|| panic!("a {extension} states its length"));
        assert!(
            (duration - seconds).abs() <= one_frame,
            "the probe said {duration} s for {FRAMES} frames at 30 fps in a .{extension}"
        );

        let read_back = ticks_of(&path) as f64 / TICKS_PER_SECOND as f64;
        assert!(
            (read_back - seconds).abs() <= one_frame,
            "the document kept {read_back} s for {FRAMES} frames at 30 fps in a .{extension}"
        );
        assert!(
            (read_back - duration).abs() <= one_frame,
            "the probe said {duration} s and the document kept {read_back} s in a .{extension}"
        );
    }
}

/// The dimension lock: 20.000 s of sound is 14 112 000 000 ticks, and the
/// arithmetic of the misreading is kept here, in the open, so that it can
/// never be mistaken for a measurement again.
///
/// This one test is what a future reader trips over. Writ large in one
/// place: divide a tick count by 705 600 000 and a second comes out;
/// divide it by 1 000 000 000 and the "defect" comes out. Change
/// `TICKS_PER_SECOND` to a billion and the first assertion fails; read the
/// tick as a nanosecond anywhere and the second tells you what you did.
#[test]
fn twenty_seconds_is_14112000000_ticks() {
    assert_eq!(
        TICKS_PER_SECOND, 705_600_000,
        "the document's second, which the numbers below are written in"
    );

    let dir = tempfile::tempdir().expect("a scratch folder");
    let path = dir.path().join("twenty-seconds.wav");
    write_silence(&path, 20 * WAV_RATE);

    let probed = media::probe(&text(&path)).expect("probes the wav");
    let duration = probed.duration.expect("a wav states its length");
    assert!(
        (duration - 20.0).abs() <= 1.0 / f64::from(WAV_RATE),
        "the probe said {duration} s for a 20 s wav"
    );

    let length = probed
        .to_new_media()
        .length
        .expect("sound has a length")
        .get();
    assert_eq!(
        length, 14_112_000_000,
        "20 s of sound is 14 112 000 000 ticks: not 20 000 000 000"
    );

    // The reading that is right.
    assert_eq!(
        length as f64 / TICKS_PER_SECOND as f64,
        20.0,
        "14 112 000 000 / 705 600 000 is 20 seconds"
    );

    // The reading that is wrong, kept on purpose: this is the arithmetic
    // behind "the import is 0.7056 of the truth". It is a misreading, not
    // a fact, and it is here so that the next reader sees what was done.
    assert_eq!(
        length as f64 / 1_000_000_000 as f64,
        14.112,
        "a tick taken for a nanosecond: the misreading, not the length"
    );
    assert_eq!(
        TICKS_PER_SECOND as f64 / 1_000_000_000 as f64,
        0.7056,
        "where the 0.7056 came from, and all it ever was"
    );
}
