// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! Writes the sample template's `template.json` and `template.concat`.
//!
//! Run from the repository root after changing the design:
//!
//! ```text
//! cargo run -p vedit-templates --example make_sample -- assets/templates/dashi-explainer-zh
//! ```
//!
//! The document is built through the same commands the editor uses, so the
//! checked-in file cannot drift into a shape the editor refuses. The bundled
//! media, font and poster are ordinary files beside it; this example does not
//! rewrite them.

use std::path::PathBuf;

use concat_doc::commands::{self, Command};
use concat_doc::model::{Color, Media, MediaKind, Model, Size, TextAlign, Title};
use concat_doc::{Document, Rate, Tick, TickLen};

const NAME: &str = "中文讲解 · 打样";
const FONT: &str = "Noto Sans CJK SC";
const FONT_PATH: &str = "assets/NotoSansCJKsc-Concat.otf";

fn main() {
    let root = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("assets/templates/dashi-explainer-zh"));
    std::fs::create_dir_all(&root).expect("the template folder");

    let mut document = Document::<Model>::new();
    let timeline = apply(&mut document, Command::AddTimeline)
        .created
        .expect("a timeline")
        .typed()
        .expect("a sequence id");

    let background = apply(
        &mut document,
        Command::AddMedia {
            media: video("assets/background.mp4", "讲解底图", 8.0, false),
        },
    )
    .created
    .expect("the background")
    .typed()
    .expect("a media id");
    let slot = apply(
        &mut document,
        Command::AddMedia {
            media: Media {
                path: String::new(),
                placeholder: true,
                ..video("", "主讲人画面", 8.0, true)
            },
        },
    )
    .created
    .expect("the slot")
    .typed()
    .expect("a media id");

    apply(
        &mut document,
        Command::AddClipAtFirstFree {
            media: background,
            start: Tick::ZERO,
        },
    );
    apply(
        &mut document,
        Command::AddClipAtFirstFree {
            media: slot,
            start: Tick::ZERO,
        },
    );
    apply(
        &mut document,
        Command::AddFont {
            family: FONT.to_owned(),
            path: FONT_PATH.to_owned(),
        },
    );
    apply(
        &mut document,
        Command::AddTextClip {
            start: at(0.5),
            len: Some(length(4.6)),
            lane: None,
            above: true,
            offset_y: Some(-0.18),
            title: Some(Title {
                content: "三步讲清一个概念".to_owned(),
                font_family: FONT.to_owned(),
                font_size: 0.082,
                font_weight: 700.0,
                color: Color::WHITE,
                align: TextAlign::Center,
                plate: Some(Color {
                    r: 5,
                    g: 10,
                    b: 20,
                    a: 150,
                }),
                plate_padding_x: 0.026,
                plate_padding_y: 0.016,
                plate_radius: 0.022,
                ..Title::default()
            }),
        },
    );
    apply(
        &mut document,
        Command::AddTextClip {
            start: at(5.3),
            len: Some(length(2.4)),
            lane: None,
            above: true,
            offset_y: Some(0.18),
            title: Some(Title {
                content: "把复杂的事讲简单".to_owned(),
                font_family: FONT.to_owned(),
                font_size: 0.045,
                font_weight: 500.0,
                color: Color {
                    r: 208,
                    g: 220,
                    b: 238,
                    a: 255,
                },
                align: TextAlign::Center,
                ..Title::default()
            }),
        },
    );
    apply(
        &mut document,
        Command::RenameTimeline {
            sequence: timeline,
            name: "讲解 · 打样".to_owned(),
        },
    );

    concat_doc::save::save_document(&root.join("template.concat"), &document)
        .expect("writes template.concat");
    // The saver keeps the file it replaced beside the new one; a bundle is
    // one document, not a history of this example's runs.
    let _ = std::fs::remove_file(root.join("template.concat.prev"));
    let manifest = serde_json::json!({
        "name": NAME,
        "width": 1920,
        "height": 1080,
        "rateNum": 30,
        "rateDen": 1,
    });
    std::fs::write(
        root.join("template.json"),
        serde_json::to_vec_pretty(&manifest).expect("encodes template.json"),
    )
    .expect("writes template.json");
}

fn apply(document: &mut Document<Model>, command: Command) -> commands::Applied {
    let (after, applied) =
        commands::made(document, &command).unwrap_or_else(|error| panic!("{command:?}: {error}"));
    *document = after;
    applied
}

fn video(path: &str, name: &str, seconds: f64, has_sound: bool) -> Media {
    Media {
        path: path.to_owned(),
        name: name.to_owned(),
        kind: MediaKind::Video,
        length: Some(length(seconds)),
        rate: Some(Rate::FPS_30),
        size: Size::new(1920, 1080),
        has_sound,
        ..Media::default()
    }
}

fn at(seconds: f64) -> Tick {
    Tick::from_display_seconds(seconds).expect("a place")
}

fn length(seconds: f64) -> TickLen {
    TickLen::try_from(at(seconds).get()).expect("a length")
}
