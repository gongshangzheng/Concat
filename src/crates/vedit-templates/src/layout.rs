// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The typography the bundled templates ship, and the document each one is.
//!
//! A layout is data: the words a template sets, where each line sits on the
//! frame, when it comes on, and how big its plate and face are. The face,
//! the background picture and the poster are files in the bundle;
//! `examples/make_templates` writes each bundle's `template.concat` from the
//! declaration here, and a test holds the checked-in document to it, so what
//! ships is what was designed and a layout edit is a diff in this file.
//!
//! The frame, rate and family are shared: every bundled template sets its
//! Chinese in the face it carries, at 1920 by 1080 and thirty frames a
//! second, because a template that named a face it did not carry would be
//! drawn in whatever the person's machine happens to have.

use concat_doc::commands::{self, Command};
use concat_doc::model::{Color, Media, MediaKind, Model, Size, TextAlign, Title};
use concat_doc::{Document, Rate, Tick, TickLen};

/// The family every bundled template names, as the face calls itself.
pub const FONT_FAMILY: &str = "Noto Sans CJK SC";

/// The face itself, relative to the bundle.
pub const FONT_PATH: &str = "assets/NotoSansCJKsc-Concat.otf";

/// The bundled picture a template cuts under its slot, relative to the
/// bundle: the same file in every bundle, so each one stands alone.
pub const BACKGROUND_PATH: &str = "assets/background.mp4";

/// The output every bundled template is designed for.
pub const WIDTH: u32 = 1920;
/// See [`WIDTH`].
pub const HEIGHT: u32 = 1080;
/// See [`WIDTH`].
pub const RATE: Rate = Rate::FPS_30;

/// One bundled template's typography.
pub struct Layout {
    /// The folder under `assets/templates/`, and what the seed copies.
    pub folder: &'static str,
    /// The name the gallery shows.
    pub name: &'static str,
    /// The sequence's name inside the document.
    pub sequence: &'static str,
    /// How long the template runs, in seconds.
    pub seconds: f64,
    /// What the timeline calls the bundled picture.
    pub background: &'static str,
    /// What the timeline calls the slot a person fills.
    pub slot: &'static str,
    /// The titles, in the order the document adds them.
    pub lines: &'static [Line],
}

/// One title a template sets.
pub struct Line {
    /// The words.
    pub content: &'static str,
    /// When it comes on, in seconds from the start.
    pub start: f64,
    /// How long it stays, in seconds.
    pub len: f64,
    /// Down from the frame's centre, as a share of its height.
    pub offset_y: f64,
    /// Across from the frame's centre, as a share of its width; zero for
    /// centred, which needs no placement of its own.
    pub offset_x: f64,
    /// The cap height as a share of the frame's height.
    pub size: f64,
    /// CSS's weight scale.
    pub weight: f64,
    /// The fill.
    pub color: [u8; 4],
    /// How the lines sit in their block, and which point of it is pinned.
    pub align: TextAlign,
    /// The plate behind the words, or none.
    pub plate: Option<[u8; 4]>,
    /// Air either side of the words, and above and below them.
    pub plate_padding: (f64, f64),
    /// The plate's corners.
    pub plate_radius: f64,
    /// The widest a line may run as a share of the frame's width; zero for
    /// no limit.
    pub max_width: f64,
}

/// What a line with no plate keeps, so the document writes no plate fields.
const NO_PLATE: (f64, f64) = (0.0315, 0.018);

/// The layouts every build carries, in folder order.
pub static LAYOUTS: &[Layout] = &[
    Layout {
        folder: "dashi-explainer-zh",
        name: "中文讲解 · 打样",
        sequence: "讲解 · 打样",
        seconds: 8.0,
        background: "讲解底图",
        slot: "主讲人画面",
        lines: &[
            Line {
                content: "三步讲清一个概念",
                start: 0.5,
                len: 4.6,
                offset_y: -0.18,
                offset_x: 0.0,
                size: 0.082,
                weight: 700.0,
                color: [255, 255, 255, 255],
                align: TextAlign::Center,
                plate: Some([5, 10, 20, 150]),
                plate_padding: (0.026, 0.016),
                plate_radius: 0.022,
                max_width: 0.0,
            },
            Line {
                content: "把复杂的事讲简单",
                start: 5.3,
                len: 2.4,
                offset_y: 0.18,
                offset_x: 0.0,
                size: 0.045,
                weight: 500.0,
                color: [208, 220, 238, 255],
                align: TextAlign::Center,
                plate: None,
                plate_padding: NO_PLATE,
                plate_radius: 0.0135,
                max_width: 0.0,
            },
        ],
    },
    Layout {
        folder: "dashi-points-zh",
        name: "中文要点 · 清单",
        sequence: "要点 · 清单",
        seconds: 8.0,
        background: "要点底图",
        slot: "主讲人画面",
        lines: &[
            Line {
                content: "三个要点，一次讲清",
                start: 0.4,
                len: 7.2,
                offset_y: -0.30,
                offset_x: 0.0,
                size: 0.062,
                weight: 700.0,
                color: [255, 255, 255, 255],
                align: TextAlign::Center,
                plate: Some([5, 10, 20, 150]),
                plate_padding: (0.026, 0.016),
                plate_radius: 0.022,
                max_width: 0.0,
            },
            Line {
                content: "先说结论",
                start: 1.2,
                len: 6.4,
                offset_y: -0.04,
                offset_x: -0.26,
                size: 0.048,
                weight: 700.0,
                color: [244, 247, 255, 255],
                align: TextAlign::Left,
                plate: None,
                plate_padding: NO_PLATE,
                plate_radius: 0.0135,
                max_width: 0.62,
            },
            Line {
                content: "再讲依据",
                start: 2.8,
                len: 4.8,
                offset_y: 0.08,
                offset_x: -0.26,
                size: 0.048,
                weight: 700.0,
                color: [244, 247, 255, 255],
                align: TextAlign::Left,
                plate: None,
                plate_padding: NO_PLATE,
                plate_radius: 0.0135,
                max_width: 0.62,
            },
            Line {
                content: "最后给例子",
                start: 4.4,
                len: 3.2,
                offset_y: 0.20,
                offset_x: -0.26,
                size: 0.048,
                weight: 700.0,
                color: [244, 247, 255, 255],
                align: TextAlign::Left,
                plate: None,
                plate_padding: NO_PLATE,
                plate_radius: 0.0135,
                max_width: 0.62,
            },
        ],
    },
    Layout {
        folder: "dashi-chapter-zh",
        name: "中文章节 · 标题",
        sequence: "章节 · 标题",
        seconds: 8.0,
        background: "章节底图",
        slot: "主讲人画面",
        lines: &[
            Line {
                content: "第一章",
                start: 0.5,
                len: 6.8,
                offset_y: -0.14,
                offset_x: 0.0,
                size: 0.10,
                weight: 800.0,
                color: [244, 247, 255, 255],
                align: TextAlign::Center,
                plate: Some([5, 10, 20, 130]),
                plate_padding: (0.030, 0.018),
                plate_radius: 0.020,
                max_width: 0.0,
            },
            Line {
                content: "中文字体与版式",
                start: 0.9,
                len: 6.4,
                offset_y: 0.02,
                offset_x: 0.0,
                size: 0.050,
                weight: 700.0,
                color: [208, 220, 238, 255],
                align: TextAlign::Center,
                plate: None,
                plate_padding: NO_PLATE,
                plate_radius: 0.0135,
                max_width: 0.0,
            },
            Line {
                content: "模板包自带字体，缺字体即报错",
                start: 1.6,
                len: 5.6,
                offset_y: 0.14,
                offset_x: 0.0,
                size: 0.030,
                weight: 400.0,
                color: [170, 186, 208, 255],
                align: TextAlign::Center,
                plate: None,
                plate_padding: NO_PLATE,
                plate_radius: 0.0135,
                max_width: 0.0,
            },
        ],
    },
];

/// The layout for one bundle folder.
pub fn layout(folder: &str) -> Option<&'static Layout> {
    LAYOUTS.iter().find(|layout| layout.folder == folder)
}

/// The document a layout is: one sequence, the bundled picture and the slot
/// under it, the face, then the titles in order.
pub fn document(layout: &Layout) -> Document<Model> {
    let mut document = Document::<Model>::new();
    let sequence = apply(&mut document, Command::AddTimeline)
        .created
        .expect("a timeline")
        .typed()
        .expect("a sequence id");

    let background = apply(
        &mut document,
        Command::AddMedia {
            media: picture(BACKGROUND_PATH, layout.background, layout.seconds, false),
        },
    )
    .created
    .expect("the bundled picture")
    .typed()
    .expect("a media id");
    let slot = apply(
        &mut document,
        Command::AddMedia {
            media: Media {
                path: String::new(),
                placeholder: true,
                ..picture("", layout.slot, layout.seconds, true)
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
            family: FONT_FAMILY.to_owned(),
            path: FONT_PATH.to_owned(),
        },
    );
    for line in layout.lines {
        let added = apply(
            &mut document,
            Command::AddTextClip {
                start: at(line.start),
                len: Some(length(line.len)),
                lane: None,
                above: true,
                offset_y: Some(line.offset_y),
                title: Some(title(line)),
            },
        )
        .created
        .expect("a title")
        .typed()
        .expect("an item id");
        if line.offset_x != 0.0 {
            apply(
                &mut document,
                Command::SetClipTransform {
                    item: added,
                    offset_x: Some(line.offset_x),
                    offset_y: None,
                    rotation: None,
                    scale: None,
                    stretch_x: None,
                    stretch_y: None,
                },
            );
        }
    }
    apply(
        &mut document,
        Command::RenameTimeline {
            sequence,
            name: layout.sequence.to_owned(),
        },
    );
    document
}

fn title(line: &Line) -> Title {
    Title {
        content: line.content.to_owned(),
        font_family: FONT_FAMILY.to_owned(),
        font_size: line.size,
        font_weight: line.weight,
        color: colour(line.color),
        align: line.align.clone(),
        plate: line.plate.map(colour),
        plate_padding_x: line.plate_padding.0,
        plate_padding_y: line.plate_padding.1,
        plate_radius: line.plate_radius,
        max_width: line.max_width,
        ..Title::default()
    }
}

fn colour([r, g, b, a]: [u8; 4]) -> Color {
    Color { r, g, b, a }
}

fn picture(path: &str, name: &str, seconds: f64, has_sound: bool) -> Media {
    Media {
        path: path.to_owned(),
        name: name.to_owned(),
        kind: MediaKind::Video,
        length: Some(length(seconds)),
        rate: Some(RATE),
        size: Size::new(WIDTH, HEIGHT),
        has_sound,
        ..Media::default()
    }
}

fn apply(document: &mut Document<Model>, command: Command) -> commands::Applied {
    let (after, applied) =
        commands::made(document, &command).unwrap_or_else(|error| panic!("{command:?}: {error}"));
    *document = after;
    applied
}

fn at(seconds: f64) -> Tick {
    Tick::from_display_seconds(seconds).expect("a place")
}

fn length(seconds: f64) -> TickLen {
    TickLen::try_from(at(seconds).get()).expect("a length")
}
