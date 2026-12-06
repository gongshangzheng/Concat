// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! What a template's font check reads out of a face: the names it answers
//! to, and the characters it draws.
//!
//! Two tables carry that answer: `name`, whose family records say what a
//! title calls the face, and `cmap`, whose character map says whether a
//! glyph exists for a character. Nothing here parses outlines or metrics;
//! the checks run against the bytes a bundle carries, so a face that lost
//! a family name or a character is caught in this repository rather than on
//! a person's screen, where the renderer would quietly lay the words out in
//! some other face.
//!
//! Only an sfnt container is read: TrueType and OpenType. A collection or a
//! WOFF wrapper is refused by name, because a bundle that carried one would
//! hide which face it means.

/// The names a face answers to: its families, as `name` records them, and
/// its full name last as a courtesy. Sorted and deduplicated, so two runs
/// over one file agree.
pub fn families(bytes: &[u8]) -> Result<Vec<String>, String> {
    let (offset, length) = table(bytes, b"name")?;
    let table = bounds(bytes, offset, length)?;
    let count = u16_at(table, 2).ok_or_else(|| not_a_face("its name table is short"))?;
    let strings = u16_at(table, 4).ok_or_else(|| not_a_face("its name table is short"))?;
    let strings = usize::from(strings);
    let mut family: Vec<String> = Vec::new();
    let mut full: Vec<String> = Vec::new();
    for index in 0..usize::from(count) {
        let record = 6 + 12 * index;
        let Some(platform) = u16_at(table, record) else {
            break;
        };
        let Some(identifier) = u16_at(table, record + 6) else {
            break;
        };
        let Some(length) = u16_at(table, record + 8) else {
            break;
        };
        let Some(offset) = u16_at(table, record + 10) else {
            break;
        };
        // Windows names are UTF-16BE, Unicode platform names too; a Mac
        // Roman record is a single-byte encoding, read as Latin-1. A name
        // in a language this build cannot read still says its family, so
        // the language is kept rather than filtered.
        let start = strings + usize::from(offset);
        let Some(text) = bounds(table, start, usize::from(length))
            .ok()
            .map(|slice| decode(slice, platform))
        else {
            continue;
        };
        let text = text.trim().to_owned();
        if text.is_empty() {
            continue;
        }
        match identifier {
            // Family, and the typographic family a multi-weight face
            // groups its weights under.
            1 | 16 => family.push(text),
            4 => full.push(text),
            _ => {}
        }
    }
    let mut names = if family.is_empty() { full } else { family };
    names.sort();
    names.dedup();
    if names.is_empty() {
        return Err(not_a_face("it names no family"));
    }
    Ok(names)
}

/// Whether the face draws `character`: a cmap entry with a glyph behind it.
///
/// A character the face has no entry for, or one whose entry maps to glyph
/// zero, is not drawn: the renderer would borrow another face for it, and a
/// template must not depend on what a person happens to have installed.
pub fn draws(bytes: &[u8], character: char) -> Result<bool, String> {
    let codepoint = u32::from(character);
    let (offset, length) = table(bytes, b"cmap")?;
    let table = bounds(bytes, offset, length)?;
    let count = u16_at(table, 2).ok_or_else(|| not_a_face("its cmap is short"))?;
    // The widest map first: a format 12 subtable covers beyond the
    // basic plane, a format 4 one the rest.
    let mut chosen: Option<(usize, usize)> = None;
    for index in 0..usize::from(count) {
        let record = 4 + 8 * index;
        let Some(platform) = u16_at(table, record) else {
            break;
        };
        let Some(encoding) = u16_at(table, record + 2) else {
            break;
        };
        let Some(offset) = u32_at(table, record + 4) else {
            break;
        };
        let offset = offset as usize;
        let Some(format) = u16_at(table, offset) else {
            continue;
        };
        let rank = match (format, platform, encoding) {
            (12, 3, 10) => 5,
            (12, 0, _) => 4,
            (4, 3, 1) => 3,
            (4, 0, _) => 2,
            (6, _, _) => 1,
            (0, _, _) => 0,
            _ => continue,
        };
        if chosen.is_none_or(|(best, _)| rank > best) {
            chosen = Some((rank, offset));
        }
    }
    let Some((_, offset)) = chosen else {
        return Err(not_a_face("it has no character map this build reads"));
    };
    let format = u16_at(table, offset).ok_or_else(|| not_a_face("its cmap is short"))?;
    let glyph = match format {
        0 => {
            if codepoint >= 256 {
                0
            } else {
                u8_at(table, offset + 6 + codepoint as usize)
                    .unwrap_or(0)
                    .into()
            }
        }
        4 => glyph_in_format_4(table, offset, codepoint).unwrap_or(0),
        6 => glyph_in_format_6(table, offset, codepoint).unwrap_or(0),
        12 => glyph_in_format_12(table, offset, codepoint).unwrap_or(0),
        _ => {
            return Err(not_a_face(
                "its character map is a format this build does not read",
            ));
        }
    };
    Ok(glyph != 0)
}

/// The `cmap` segment map: 16-bit characters, in runs, with glyphs either
/// counted off a delta or looked up in an array after the runs.
fn glyph_in_format_4(table: &[u8], offset: usize, codepoint: u32) -> Option<u16> {
    if codepoint > 0xffff {
        return None;
    }
    let codepoint = codepoint as u16;
    let count = usize::from(u16_at(table, offset + 6)?) / 2;
    let ends = offset + 14;
    let starts = ends + 2 * count + 2;
    let deltas = starts + 2 * count;
    let ranges = deltas + 2 * count;
    for index in 0..count {
        let end = u16_at(table, ends + 2 * index)?;
        if codepoint > end {
            continue;
        }
        let start = u16_at(table, starts + 2 * index)?;
        if codepoint < start {
            return None;
        }
        let delta = u16_at(table, deltas + 2 * index)?;
        let range = u16_at(table, ranges + 2 * index)?;
        if range == 0 {
            return Some(codepoint.wrapping_add(delta));
        }
        // The array's offsets are from the range word's own position.
        let at = ranges + 2 * index + usize::from(range) + 2 * usize::from(codepoint - start);
        let glyph = u16_at(table, at)?;
        if glyph == 0 {
            return None;
        }
        return Some(glyph.wrapping_add(delta));
    }
    None
}

/// The trimmed array map: a first character and one glyph per character
/// from it.
fn glyph_in_format_6(table: &[u8], offset: usize, codepoint: u32) -> Option<u16> {
    let first = u16_at(table, offset + 6)?;
    let count = u16_at(table, offset + 8)?;
    let index = codepoint.checked_sub(u32::from(first))?;
    if index >= u32::from(count) {
        return None;
    }
    u16_at(table, offset + 10 + 2 * index as usize)
}

/// The segmented map: runs of characters with their first glyph.
fn glyph_in_format_12(table: &[u8], offset: usize, codepoint: u32) -> Option<u16> {
    let count = u32_at(table, offset + 12)? as usize;
    for index in 0..count {
        let group = offset + 16 + 12 * index;
        let start = u32_at(table, group)?;
        let end = u32_at(table, group + 4)?;
        if codepoint < start || codepoint > end {
            continue;
        }
        let first = u32_at(table, group + 8)?;
        let glyph = first.checked_add(codepoint - start)?;
        return u16::try_from(glyph).ok();
    }
    None
}

/// One table's offset and length, from the container's directory.
fn table(bytes: &[u8], wanted: &[u8; 4]) -> Result<(usize, usize), String> {
    let tag = bounds(bytes, 0, 4).map_err(|_| not_a_face("the file is empty"))?;
    if tag == b"ttcf" {
        return Err(not_a_face("it is a collection of faces, not one face"));
    }
    if tag == b"wOFF" || tag == b"wOF2" {
        return Err(not_a_face("it is a web font wrapper, not a face"));
    }
    if tag != b"OTTO" && tag != b"\x00\x01\x00\x00" && tag != b"true" {
        return Err(not_a_face("it is not an sfnt file"));
    }
    let count = u16_at(bytes, 4).ok_or_else(|| not_a_face("its header is short"))?;
    for index in 0..usize::from(count) {
        let record = 12 + 16 * index;
        let Some(tag) = bounds(bytes, record, 4).ok() else {
            break;
        };
        if tag == wanted {
            let offset =
                u32_at(bytes, record + 8).ok_or_else(|| not_a_face("its directory is short"))?;
            let length =
                u32_at(bytes, record + 12).ok_or_else(|| not_a_face("its directory is short"))?;
            return Ok((offset as usize, length as usize));
        }
    }
    Err(not_a_face(match wanted {
        b"name" => "it has no name table",
        b"cmap" => "it has no character map",
        _ => "it lacks a table a check reads",
    }))
}

fn not_a_face(reason: &str) -> String {
    format!("the file is not a face this build reads: {reason}")
}

/// A slice of the file, or the reason it runs past the end.
fn bounds(bytes: &[u8], offset: usize, length: usize) -> Result<&[u8], String> {
    offset
        .checked_add(length)
        .and_then(|end| bytes.get(offset..end))
        .ok_or_else(|| not_a_face("a table runs past the end of the file"))
}

fn u8_at(bytes: &[u8], at: usize) -> Option<u8> {
    bytes.get(at).copied()
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    let end = at.checked_add(2)?;
    let slice = bytes.get(at..end)?;
    Some(u16::from_be_bytes([slice[0], slice[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    let slice = bytes.get(at..end)?;
    Some(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

/// A name record's bytes as text: UTF-16BE on the Windows and Unicode
/// platforms, Latin-1 on a Mac Roman record.
fn decode(bytes: &[u8], platform: u16) -> String {
    if platform == 0 || platform == 3 {
        let units: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        bytes.iter().map(|&byte| char::from(byte)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The face every bundled template carries.
    fn face() -> Vec<u8> {
        crate::bundled_file("dashi-explainer-zh", "assets/NotoSansCJKsc-Concat.otf")
            .expect("the bundled face")
            .to_vec()
    }

    #[test]
    fn a_face_names_its_family() {
        let families = families(&face()).expect("reads the name table");
        assert!(
            families.iter().any(|family| family == "Noto Sans CJK SC"),
            "{families:?}"
        );
    }

    #[test]
    fn a_face_draws_the_characters_a_chinese_template_sets() {
        let face = face();
        for character in "三个要点，一次讲清第一章中文字体与版式".chars() {
            assert!(
                draws(&face, character).expect("reads the map"),
                "{character}"
            );
        }
    }

    #[test]
    fn a_face_says_what_it_does_not_draw() {
        // The bundled face is a subset: it sets Chinese, not Latin digits.
        let face = face();
        assert!(!draws(&face, '1').expect("reads the map"));
    }

    #[test]
    fn something_that_is_not_a_face_is_refused_by_name() {
        let error = families(b"not a font at all").expect_err("refused");
        assert!(error.contains("not an sfnt file"), "{error}");
        let collection = [b"ttcf".as_slice(), &[0, 0, 0, 0]].concat();
        let error = families(&collection).expect_err("refused");
        assert!(error.contains("collection"), "{error}");
    }
}
