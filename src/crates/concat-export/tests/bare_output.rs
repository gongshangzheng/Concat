// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! An export to a bare file name - `bare.mp4`, with no folder in front of
//! it - writes beside itself in the working directory: the scratch file it
//! renders into, and the file it leaves. Such a name's parent is the empty
//! path, and an export that read that as a folder would either fail to make
//! `""` or write under the filesystem's root instead of where the person
//! meant (audit 2026-12-08, finding 14).
//!
//! A test binary runs in a process of its own, so the working directory
//! this test changes is the temp folder's for this file alone.

use std::path::Path;
use std::sync::atomic::AtomicBool;

use concat_core::time::FrameRate;
use concat_export::{ClipKind, ColorSpace, ExportClip, ExportRequest, Reporter, render_on};
use concat_media::{ColorRange, EncodeOptions, Encoder, FrameSink, RateMode, VideoCodec};

#[test]
fn a_bare_output_name_writes_beside_itself_in_the_working_directory() {
    let root = std::env::temp_dir().join(format!(
        "concat-export-bare-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos())
    ));
    std::fs::create_dir_all(&root).expect("a temp dir");
    let source = root.join("source.mp4");
    let Ok(mut encoder) = Encoder::create(
        &source,
        64,
        64,
        FrameRate::THIRTY,
        &EncodeOptions::default(),
    ) else {
        eprintln!("no encoder here; skipped");
        let _ = std::fs::remove_dir_all(&root);
        return;
    };
    for _ in 0..6 {
        encoder
            .write_frame(&concat_core::frame::Frame::black(64, 64))
            .expect("writes");
    }
    encoder.finish().expect("finishes");

    let mut footage = ExportClip::blank(ClipKind::Video, 0.0, 0.2, 0);
    footage.path = source.to_string_lossy().into_owned();
    footage.media_width = Some(64);
    footage.media_height = Some(64);
    footage.muted = true;
    footage.has_audio = Some(false);
    let request = ExportRequest {
        canvas: [0, 0, 0, 255],
        output: "bare.mp4".to_owned(),
        width: 64,
        height: 64,
        rate_num: 30,
        rate_den: 1,
        crf: 30,
        preset: "ultrafast".to_owned(),
        codec: VideoCodec::H264,
        ten_bit: false,
        rate_mode: RateMode::Vbr,
        bitrate_kbps: 0,
        color_range: ColorRange::Limited,
        color_space: ColorSpace::Sdr,
        hdr: false,
        effect_time_offset: 0.0,
        clips: vec![footage],
        resume: None,
    };

    // The export runs where a person would run it: the folder they are in,
    // with the destination a name and nothing more.
    let before = std::env::current_dir().expect("a working directory");
    std::env::set_current_dir(&root).expect("the temp folder");
    let cancel = AtomicBool::new(false);
    let mut progress = |_: i64, _: i64, _: &'static str| {};
    let written = render_on(
        &request,
        None,
        Reporter {
            progress: &mut progress,
            cancel: &cancel,
        },
    );
    let here = std::env::current_dir().expect("a working directory");
    std::env::set_current_dir(&before).expect("back where the test binary started");

    let written = match written {
        Ok(written) => written,
        Err(error) => {
            let _ = std::fs::remove_dir_all(&root);
            // A machine with nothing to draw on cannot take this test; the
            // export's own words say so, on every platform.
            if error.to_string().contains("GPU") {
                eprintln!("nothing to draw on here; skipped: {error}");
                return;
            }
            panic!("an export to a bare name failed: {error}");
        }
    };
    assert_eq!(written, "bare.mp4", "the file is the name the caller gave");
    assert_eq!(
        here.canonicalize().ok(),
        root.canonicalize().ok(),
        "the working directory is the caller's"
    );
    let file = here.join(&written);
    assert!(file.is_file(), "{} was written", file.display());
    assert!(
        file.metadata().is_ok_and(|meta| meta.len() > 0),
        "{} has bytes in it",
        file.display()
    );
    // Nothing was written to the filesystem's root: the name is the whole
    // of the path, and the scratch files were its siblings here.
    assert!(
        !Path::new("/bare.mp4").exists(),
        "the export did not take the bare name for the root"
    );
    let _ = std::fs::remove_dir_all(&root);
}
