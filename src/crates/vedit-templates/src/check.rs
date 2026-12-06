// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! What a bundled template must satisfy before it ships, and why.
//!
//! The rules here are the ones a person would only find on their screen: a
//! title in a face the bundle does not carry is drawn in whatever the
//! machine has; a character the face lacks becomes a box; a font shipped
//! without its licence cannot be redistributed. None of that is visible in
//! a diff, so each bundle is checked against its own files - the document,
//! the face, the licence - at seed time and in this crate's tests.
//!
//! The conventions a bundle keeps:
//!
//! - `template.concat` is the document, and every font it declares lives
//!   under `assets/`, inside the bundle.
//! - Every title names a family the document declares, and the face behind
//!   that family draws every character the title sets.
//! - Beside every bundled face sits a licence whose name carries the face's
//!   name - `LICENSE-<face>.txt` beside `<face>.otf` or a longer stem - so
//!   that a licence cannot be present but belong to something else.
//! - Every title sits within the frame: its distance from the centre, its
//!   size and its text box are held to what fits 1920 by 1080.

use std::path::{Path, PathBuf};

use concat_doc::model::{Content, Item, TextAlign, Title};

use crate::sfnt;

/// One file of a template bundle, by its path inside the bundle.
pub struct BundleFile<'a> {
    /// The path, with `/` separators and no leading folder name.
    pub path: &'a str,
    /// The bytes.
    pub bytes: &'a [u8],
}

/// What a bundle that passed holds, for a test or a report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    /// The families the document declares.
    pub families: Vec<String>,
    /// The licence files the bundle carries.
    pub licences: Vec<String>,
    /// How many titles it sets.
    pub titles: usize,
    /// How many characters those titles set.
    pub characters: usize,
}

/// How far from the centre a title may sit, as a share of the frame.
const OFFSET_LIMIT: f64 = 0.45;
/// The smallest and largest cap height a bundled title sets, as a share of
/// the frame's height: below it the words are unreadable, above it they
/// leave the frame.
const SIZE: (f64, f64) = (0.02, 0.20);
/// The smallest a licence file may be, in bytes: a line that says "see the
/// site" is not the licence that covers a redistributed face.
const LICENCE_FLOOR: usize = 256;

/// Checks one bundle from its own files, and says what the first fault is.
pub fn check(files: &[BundleFile<'_>]) -> Result<Checked, String> {
    let document = files
        .iter()
        .find(|file| file.path == "template.concat")
        .ok_or_else(|| "the bundle has no template.concat".to_owned())?;
    let document = concat_doc::file::read(document.bytes)
        .map(|opened| opened.document)
        .map_err(|error| format!("template.concat is not a document: {error}"))?;

    // Every declared font is the bundle's own, and the face answers to the
    // name the titles call it by.
    let mut faces: Vec<(&str, &[u8])> = Vec::new();
    for font in &document.fonts {
        let path = font
            .path
            .strip_prefix("assets/")
            .ok_or_else(|| {
                format!(
                    "the template's font {:?} is not one the bundle carries: {}",
                    font.family, font.path
                )
            })?
            .to_owned();
        let file = files
            .iter()
            .find(|file| file.path == format!("assets/{path}"))
            .ok_or_else(|| {
                format!(
                    "the template's font {:?} is missing: assets/{path}",
                    font.family
                )
            })?;
        let names = sfnt::families(file.bytes).map_err(|error| {
            format!(
                "the template's font {:?} at {}: {error}",
                font.family, file.path
            )
        })?;
        if !names
            .iter()
            .any(|name| normalised(name) == normalised(&font.family))
        {
            return Err(format!(
                "the template's font {:?} is a file that calls itself {:?}: {}",
                font.family, names, file.path
            ));
        }
        faces.push((font.family.as_str(), file.bytes));
    }

    // Everything else the document points at inside the bundle is there
    // too: a template that cannot find its own picture would open on a clip
    // with no file behind it.
    for (_, item) in document.media.iter() {
        if item.path.is_empty() || !item.path.starts_with("assets/") {
            continue;
        }
        if files.iter().all(|file| file.path != item.path) {
            return Err(format!(
                "the template's media {:?} is missing: {}",
                item.name, item.path
            ));
        }
    }

    let licences = licences_of(files)?;

    let mut titles = 0;
    let mut characters = 0;
    for (_, item) in document.items.iter() {
        let Content::Title(title) = &item.content else {
            continue;
        };
        titles += 1;
        let family = document
            .fonts
            .iter()
            .find(|font| normalised(&font.family) == normalised(&title.font_family));
        let Some(family) = family else {
            return Err(format!(
                "the title {:?} names the font {:?}, which the template does not declare",
                title.content, title.font_family
            ));
        };
        let Some((_, face)) = faces
            .iter()
            .find(|(name, _)| normalised(name) == normalised(&family.family))
        else {
            return Err(format!(
                "the template's font {:?} is not one the bundle carries",
                family.family
            ));
        };
        within_the_frame(title, item)?;
        for character in title.content.chars().filter(|c| !c.is_whitespace()) {
            characters += 1;
            let drawn = sfnt::draws(face, character).map_err(|error| {
                format!(
                    "the template's font {:?} at {}: {error}",
                    family.family, family.path
                )
            })?;
            if !drawn {
                return Err(format!(
                    "the template's font {:?} has no glyph for {character:?}, which the title {:?} sets",
                    family.family, title.content
                ));
            }
        }
    }
    if titles == 0 {
        return Err("the bundle sets no title, so it carries no layout".to_owned());
    }

    Ok(Checked {
        families: document
            .fonts
            .iter()
            .map(|font| font.family.clone())
            .collect(),
        licences,
        titles,
        characters,
    })
}

/// Checks the bundle in `folder` from the files on disk.
pub fn verify_dir(folder: &Path) -> Result<Checked, String> {
    let owned = of_dir(folder)?;
    let files: Vec<BundleFile<'_>> = owned
        .iter()
        .map(|(path, bytes)| BundleFile { path, bytes })
        .collect();
    check(&files)
}

/// Every file of `folder`, by its path inside it and its bytes, in path
/// order: what [`check`] reads, for a caller that has a bundle on disk.
pub fn of_dir(folder: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut paths: Vec<(String, PathBuf)> = Vec::new();
    walk(folder, folder, &mut paths)?;
    paths.sort();
    paths
        .into_iter()
        .map(|(path, absolute)| {
            std::fs::read(&absolute)
                .map(|bytes| (path, bytes))
                .map_err(|error| format!("could not read {}: {error}", absolute.display()))
        })
        .collect()
}

fn walk(root: &Path, folder: &Path, files: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
    let entries = std::fs::read_dir(folder)
        .map_err(|error| format!("could not read {}: {error}", folder.display()))?;
    for entry in entries.filter_map(|entry| entry.ok()) {
        let path = entry.path();
        if path.is_dir() {
            walk(root, &path, files)?;
        } else if path.is_file() {
            let relative = path
                .strip_prefix(root)
                .map_err(|error| format!("{} is outside the bundle: {error}", path.display()))?
                .to_string_lossy()
                .replace('\\', "/");
            files.push((relative, path));
        }
    }
    Ok(())
}

/// The licence files the bundle carries, one per face, and the face each
/// belongs to.
fn licences_of(files: &[BundleFile<'_>]) -> Result<Vec<String>, String> {
    let mut licences: Vec<String> = Vec::new();
    for file in files {
        let Some(stem) = face_stem(file.path) else {
            continue;
        };
        let licence = files
            .iter()
            .find(|candidate| licensed_by(candidate, stem))
            .ok_or_else(|| {
                format!(
                    "the face {} ships without its licence: put a LICENSE-<name>.txt beside it in assets/, named for the face",
                    file.path
                )
            })?;
        let text = String::from_utf8_lossy(licence.bytes);
        if licence.bytes.len() < LICENCE_FLOOR || !text.to_lowercase().contains("license") {
            return Err(format!(
                "the licence {} of the face {} is not a licence: it is {} bytes and names no licence",
                licence.path,
                file.path,
                licence.bytes.len()
            ));
        }
        if !licences.iter().any(|kept| kept == licence.path) {
            licences.push(licence.path.to_owned());
        }
    }
    Ok(licences)
}

/// A bundled face's file stem, or None for a file that is not a face under
/// `assets/`.
fn face_stem(path: &str) -> Option<&str> {
    let name = path.strip_prefix("assets/")?;
    if name.contains('/') {
        return None;
    }
    let (stem, extension) = name.rsplit_once('.')?;
    let extension = extension.to_lowercase();
    matches!(extension.as_str(), "otf" | "ttf" | "otc" | "ttc").then_some(stem)
}

/// Whether `candidate` is the licence of the face `stem`: a file under
/// `assets/` whose name starts with `LICENSE`, then names the face.
fn licensed_by(candidate: &BundleFile<'_>, stem: &str) -> bool {
    let Some(name) = candidate.path.strip_prefix("assets/") else {
        return false;
    };
    if name.contains('/') {
        return false;
    }
    let Some((name, extension)) = name.rsplit_once('.') else {
        return false;
    };
    if !matches!(
        extension.to_lowercase().as_str(),
        "txt" | "md" | "license" | "licence"
    ) {
        return false;
    }
    let Some(rest) = strip_prefix_ignore_case(name, "licence")
        .or_else(|| strip_prefix_ignore_case(name, "license"))
    else {
        return false;
    };
    let rest = rest.trim_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace());
    !rest.is_empty() && stem.to_lowercase().starts_with(&rest.to_lowercase())
}

fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// Held to the frame: a title that sits outside it, or too large for it, is
/// text a person paid for and cannot see.
fn within_the_frame(title: &Title, item: &Item) -> Result<(), String> {
    let across = item.picture.offset_x.value;
    let down = item.picture.offset_y.value;
    if across.abs() > OFFSET_LIMIT || down.abs() > OFFSET_LIMIT {
        return Err(format!(
            "the title {:?} sits at ({across}, {down}) of the frame's centre, past its {:?} limit",
            title.content, OFFSET_LIMIT
        ));
    }
    if !(SIZE.0..=SIZE.1).contains(&title.font_size) {
        return Err(format!(
            "the title {:?} is set at {:?} of the frame's height, outside {:?}",
            title.content, title.font_size, SIZE
        ));
    }
    if !(0.0..=1.0).contains(&title.max_width) {
        return Err(format!(
            "the title {:?} asks for a text box {:?} of the frame's width, which is not 0 to 1",
            title.content, title.max_width
        ));
    }
    if matches!(title.align, TextAlign::Unknown(_)) {
        return Err(format!(
            "the title {:?} is aligned a way this build does not know",
            title.content
        ));
    }
    Ok(())
}

/// A family as both sides compare it: trimmed, without the quotes CSS and a
/// person both like to add, in one case.
fn normalised(family: &str) -> String {
    family
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .to_lowercase()
}
