// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! A template bundle's own face survives instantiation, and a bundle that
//! lost it refuses before a project folder exists.

use std::path::{Path, PathBuf};

use concat_doc::commands::{self, Command};
use concat_doc::model::{Frame, Media, MediaKind, Model, Size};
use concat_doc::{Document, Rate, Tick, TickLen};
use concat_host::templates::{self, SlotFill};

#[test]
fn a_bundle_keeps_its_font_and_instantiation_uses_it() {
    let scratch = tempfile::tempdir().expect("scratch");
    let config = scratch.path().join("config");
    let project = scratch.path().join("project");
    std::fs::create_dir_all(&project).expect("scratch dirs");
    let font = project.join("NotoSansCJKsc-Concat.otf");
    std::fs::write(&font, b"not really an otf").expect("writes");

    let mut doc = Document::<Model>::new();
    apply(&mut doc, Command::AddTimeline);
    let slot = apply(
        &mut doc,
        Command::AddMedia {
            media: Media {
                path: String::new(),
                name: "主讲人画面".to_owned(),
                kind: MediaKind::Video,
                length: Some(length(8.0)),
                rate: Some(Rate::FPS_30),
                size: Size::new(1920, 1080),
                has_sound: true,
                placeholder: true,
                ..Media::default()
            },
        },
    )
    .created
    .expect("a slot")
    .typed()
    .expect("a media id");
    apply(
        &mut doc,
        Command::AddClipAtFirstFree {
            media: slot,
            start: Tick::ZERO,
        },
    );
    apply(
        &mut doc,
        Command::AddFont {
            family: "Noto Sans CJK SC".to_owned(),
            path: font.to_string_lossy().into_owned(),
        },
    );

    let info = templates::save(
        &config,
        &doc,
        &Frame::hd(),
        &project.to_string_lossy(),
        "Chinese explainer",
    )
    .expect("saves");
    let bundle = PathBuf::from(&info.path);
    let packed = read(&bundle.join("template.concat"));
    let bundled = packed.fonts[0].path.clone();
    assert!(
        bundled.starts_with("assets/") && bundle.join(&bundled).is_file(),
        "{bundled}"
    );

    let location = scratch.path().join("projects");
    std::fs::create_dir_all(&location).expect("scratch dir");
    let made = templates::instantiate(
        &info.path,
        &location.to_string_lossy(),
        "From bundle",
        vec![fill(slot, "/mine/clip.mp4")],
    )
    .expect("instantiates");
    let opened = concat_host::session::read_document(Path::new(&made.path))
        .expect("reads back")
        .expect("a document");
    let font = &opened.fonts[0];
    assert_eq!(font.family, "Noto Sans CJK SC");
    assert!(
        Path::new(&font.path).is_absolute() && Path::new(&font.path).is_file(),
        "{}",
        font.path
    );

    std::fs::remove_file(bundle.join(&bundled)).expect("removes the bundled font");
    let refused = templates::instantiate(
        &info.path,
        &location.to_string_lossy(),
        "Lost font",
        vec![fill(slot, "/mine/clip.mp4")],
    )
    .expect_err("a bundle without its font is refused");
    assert!(refused.contains("Noto Sans CJK SC"), "{refused}");
    assert!(!location.join("Lost font").exists(), "no half-made project");
}

fn apply(document: &mut Document<Model>, command: Command) -> commands::Applied {
    let (after, applied) =
        commands::made(document, &command).unwrap_or_else(|error| panic!("{command:?}: {error}"));
    *document = after;
    applied
}

fn read(path: &Path) -> Document<Model> {
    let bytes = std::fs::read(path).expect("reads");
    concat_doc::file::read(&bytes).expect("a template").document
}

fn fill(media_id: concat_doc::model::MediaId, path: &str) -> SlotFill {
    SlotFill {
        media_id,
        item: Media {
            path: path.to_owned(),
            name: "clip.mp4".to_owned(),
            kind: MediaKind::Video,
            length: Some(length(10.0)),
            rate: Some(Rate::FPS_30),
            size: Size::new(1920, 1080),
            has_sound: true,
            ..Media::default()
        },
    }
}

fn length(seconds: f64) -> TickLen {
    TickLen::try_from(Tick::from_display_seconds(seconds).expect("a place").get())
        .expect("a length")
}
