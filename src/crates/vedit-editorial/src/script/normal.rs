// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! What the two texts are compared in: the same characters, written the same
//! way - and never anything else.
//!
//! Normalisation here is deliberately narrow. It does three things and refuses
//! to do a fourth:
//!
//! - **whitespace goes**, because a paragraph break is not something anybody
//!   said: the script's numbering counts the characters that carry a sound and
//!   the punctuation that shapes them, and no spaces;
//! - **widths are unified**: the full-width forms of ASCII (`！` to `～`, the
//!   full-width digits and letters included) become their half-width selves,
//!   the ideographic full stop `。` becomes `.` and the enumeration comma `、`
//!   becomes `,`. A script typed with a Chinese input method and a transcript
//!   from a model that emits half-width punctuation are the same text, and
//!   reporting a difference between them would be reporting the input method.
//! - **nothing else.**
//!
//! The fourth thing it refuses is the one worth arguing about: **no
//! traditional-to-simplified conversion, no homophone substitution, no repair
//! of a misrecognised character.** Those are the tools of proofreading, and
//! proofreading is 4.3's word list - a mapping a person wrote down and can
//! audit, applied to what the subtitles say. Doing it here would be guessing,
//! and a guess made during the comparison cannot be undone afterwards: the
//! report would no longer say what was heard, and the person reviewing it would
//! have no way to see that a character had been swapped. Everything this module
//! changes is a difference of *writing*, never a difference of *words*.
//!
//! The text itself is never rewritten: [`chars_of`] gives the characters as
//! they were written, and [`comparable`] is a *second* character that is only
//! ever compared and never shown. Every span a report carries counts the first.

/// The characters of `text` that a script span counts: the text's own, with the
/// whitespace left out.
///
/// Position `n` of this list is character `n` of the script as every span and
/// every report quotes it, which is what makes a span quotable
/// ([`Span::text`](crate::script::Item::script_text)).
pub fn chars_of(text: &str) -> Vec<char> {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

/// The character `ch` is compared as.
///
/// The same glyph written the other way round - a full-width exclamation mark
/// against a half-width one, `１` against `1` - is the same character, and this
/// is the only thing that is unified: nothing here changes which word was said.
pub fn comparable(ch: char) -> char {
    match ch {
        // `！` to `～`: the full-width block's first cell is `！`, which is the
        // same glyph as `!`, and the block runs to `～` against `~`.
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
        // The two full stops and the enumeration comma write a Chinese
        // sentence; they are the half-width marks in everything but shape.
        '。' => '.',
        '、' => ',',
        _ => ch,
    }
}

/// Whether `ch` carries a sound: what was said, as against the punctuation that
/// shapes it and the spaces that are not there at all.
///
/// The comparison keeps the punctuation in its spans - a reviewer wants to see
/// `最后呢，` as it was written - but it does not align it: see
/// [`compare`](crate::script::compare) for why a comma the writer typed is not a
/// comma the voice made.
pub fn said(ch: char) -> bool {
    comparable(ch).is_alphanumeric()
}

/// Where a character sits in the text as it was typed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Place {
    /// Which paragraph, counting from zero: the text is cut at its newlines.
    pub paragraph: usize,
    /// How far into that paragraph, counting characters from zero, whitespace
    /// left out.
    pub column: usize,
}

/// Where the character at `at` of [`chars_of`] sits in `text`.
///
/// `None` past the end, which is what a span that another run built - or a
/// script edited since the comparison - can be.
pub fn place(text: &str, at: usize) -> Option<Place> {
    let (mut paragraph, mut column, mut seen) = (0, 0, 0);
    for ch in text.chars() {
        if ch.is_whitespace() {
            if ch == '\n' && column > 0 {
                paragraph += 1;
                column = 0;
            }
            continue;
        }
        if seen == at {
            return Some(Place { paragraph, column });
        }
        seen += 1;
        column += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_characters_a_span_counts_are_the_ones_written_and_not_the_spaces() {
        let text = "大家 好，\n\n今天 聊剪辑。";
        assert_eq!(
            chars_of(text).iter().collect::<String>(),
            "大家好，今天聊剪辑。"
        );
    }

    #[test]
    fn a_full_width_letter_figure_or_mark_is_the_half_width_one() {
        assert_eq!(comparable('１'), '1');
        assert_eq!(comparable('Ａ'), 'A');
        assert_eq!(comparable('，'), ',');
        assert_eq!(comparable('？'), '?');
        assert_eq!(comparable('。'), '.');
        assert_eq!(comparable('、'), ',');
        // And what is already half-width is left alone.
        assert_eq!(comparable('1'), '1');
        assert_eq!(comparable('大'), '大');
    }

    #[test]
    fn a_character_carries_a_sound_whether_it_was_typed_wide_or_narrow() {
        assert!(said('大'));
        assert!(said('１'));
        assert!(said('A'));
        assert!(!said('，'));
        assert!(!said('。'));
    }

    #[test]
    fn a_place_is_its_paragraph_and_how_far_into_it_it_is() {
        let text = "第一段的一句。\n\n第二段，另起。";
        assert_eq!(
            place(text, 0),
            Some(Place {
                paragraph: 0,
                column: 0
            })
        );
        // 第二 paragraph's third character (第, 二, 段).
        assert_eq!(
            place(text, 9),
            Some(Place {
                paragraph: 1,
                column: 2
            })
        );
        assert_eq!(place(text, 99), None);
    }
}
