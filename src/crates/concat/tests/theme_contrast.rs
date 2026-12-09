// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah and Concat contributors

//! The palettes' promises as assertions, rather than as comments.
//!
//! `ui/theme/dark.slint` used to say, in prose, that `clip-ink` holds against
//! every media kind. It did not: eight of the ten marks sat between 2.11:1 and
//! 4.02:1 against the white ink drawn on them, which is the kind of claim a
//! comment cannot be wrong about and a test can. So the claim lives here now,
//! and the palette files point at it.
//!
//! The palettes are read as text rather than through the compiled `Theme`
//! global: a global's values can only be read off an instantiated component,
//! which needs a window and a renderer, and the question — do these two
//! numbers, written in this file, clear 4.5:1 — is about the source. Reading
//! the source also means a new kind is covered the day it is added: the kind
//! list is derived from what the palettes define, not typed out here a second
//! time.
//!
//! Contrast is WCAG 2.1's: relative luminance, then `(L1 + 0.05) / (L2 + 0.05)`
//! with the lighter of the two on top. 4.5:1 is AA for body text.

/// The smallest contrast a kind's mark may have against the ink drawn on it.
const AA: f64 = 4.5;

/// One palette file, as `(token, rgba)` pairs in the order they are written.
struct Palette {
    /// Which file it was read from, for the failure messages.
    name: &'static str,
    /// Every `out property <color>` the file defines, by token name.
    tokens: Vec<(String, Rgba)>,
}

impl Palette {
    fn parse(name: &'static str, source: &str) -> Palette {
        let mut tokens = Vec::new();
        for line in source.lines() {
            let Some(rest) = line.trim().strip_prefix("out property <color> ") else {
                continue;
            };
            let Some((token, value)) = rest.split_once(':') else {
                continue;
            };
            let value = value.trim();
            // A doc comment may mention a token; only a hex value is a value.
            let Some(hex) = value.strip_prefix('#').and_then(|h| h.get(..6)) else {
                continue;
            };
            let alpha = value
                .strip_prefix('#')
                .and_then(|h| h.get(6..8))
                .and_then(|a| u8::from_str_radix(a, 16).ok());
            tokens.push((token.trim().to_owned(), Rgba::hex(hex, alpha)));
        }
        assert!(
            !tokens.is_empty(),
            "{} defines no `out property <color>` tokens; the parser and the file have parted ways",
            name
        );
        Palette { name, tokens }
    }

    fn color(&self, token: &str) -> Rgba {
        self.tokens
            .iter()
            .find(|(name, _)| name == token)
            .map(|(_, color)| *color)
            .unwrap_or_else(|| panic!("{} does not define `{token}`", self.name))
    }

    /// The kinds this palette gives a mark to: every `kind-*` that is not a
    /// `-well` (the ground a clip's body sits on, not its header).
    fn kinds(&self) -> Vec<String> {
        self.tokens
            .iter()
            .map(|(name, _)| name)
            .filter(|name| name.starts_with("kind-") && !name.ends_with("-well"))
            .cloned()
            .collect()
    }
}

/// A colour as the renderer would see it: 8-bit channels and an alpha.
#[derive(Clone, Copy, Debug)]
struct Rgba {
    red: u8,
    green: u8,
    blue: u8,
    alpha: u8,
}

impl Rgba {
    fn hex(six: &str, alpha: Option<u8>) -> Rgba {
        let channel = |at: usize| {
            u8::from_str_radix(&six[at..at + 2], 16)
                .unwrap_or_else(|_| panic!("`#{six}` is not a colour"))
        };
        Rgba {
            red: channel(0),
            green: channel(2),
            blue: channel(4),
            alpha: alpha.unwrap_or(0xff),
        }
    }

    /// WCAG 2.1 relative luminance, after compositing over `ground`.
    fn luminance_over(self, ground: Rgba) -> f64 {
        let over = |channel: u8, under: u8| {
            let a = f64::from(self.alpha) / 255.0;
            f64::from(channel) * a + f64::from(under) * (1.0 - a)
        };
        let linear = |value: f64| {
            let v = value / 255.0;
            if v <= 0.040_45 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(over(self.red, ground.red))
            + 0.7152 * linear(over(self.green, ground.green))
            + 0.0722 * linear(over(self.blue, ground.blue))
    }
}

/// WCAG 2.1 contrast: the lighter luminance plus 0.05 over the darker plus
/// 0.05. `ground` is only ever read for the alpha case.
fn contrast(one: Rgba, other: Rgba, ground: Rgba) -> f64 {
    let (a, b) = (one.luminance_over(ground), other.luminance_over(ground));
    let (lighter, darker) = if a > b { (a, b) } else { (b, a) };
    (lighter + 0.05) / (darker + 0.05)
}

/// The two palettes, as the files this test guards.
fn palettes() -> [Palette; 2] {
    [
        Palette::parse("dark.slint", include_str!("../ui/theme/dark.slint")),
        Palette::parse("light.slint", include_str!("../ui/theme/light.slint")),
    ]
}

/// Every kind's mark is the ground the clip's own label is drawn on, so the
/// white ink in `clip-ink` has to clear 4.5:1 on all ten of them, in both
/// palettes. One failing kind is one kind of clip nobody can read.
#[test]
fn every_kind_mark_clears_aa_against_the_ink_drawn_on_it() {
    let mut failures = Vec::new();
    for palette in palettes() {
        let ink = palette.color("clip-ink");
        for kind in palette.kinds() {
            let mark = palette.color(&kind);
            let ratio = contrast(mark, ink, palette.color("lane"));
            if ratio < AA {
                failures.push(format!(
                    "{}: {kind} is {ratio:.2}:1 against clip-ink, under the {AA}:1 needed",
                    palette.name
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} kind mark(s) cannot carry their own label:\n  {}",
        failures.len(),
        failures.join("\n  ")
    );
}

/// A kind is not a kind until both palettes and the switch have it: a token
/// added to one file alone is a colour the window does not have, and a kind
/// the switch does not name is a palette entry nothing reads.
#[test]
fn the_kind_table_agrees_across_both_palettes_and_the_switch() {
    let [dark, light] = palettes();
    let mut dark_kinds = dark.kinds();
    let mut light_kinds = light.kinds();
    dark_kinds.sort();
    light_kinds.sort();
    assert_eq!(
        dark_kinds, light_kinds,
        "the two palettes name different kinds"
    );

    let switch: Vec<String> = include_str!("../ui/theme/theme.slint")
        .lines()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("out property <color> ")?;
            let (token, _) = rest.split_once(':')?;
            let token = token.trim();
            (token.starts_with("kind-") && !token.ends_with("-well")).then(|| token.to_owned())
        })
        .collect();
    let mut switch_sorted = switch.clone();
    switch_sorted.sort();
    assert_eq!(
        dark_kinds, switch_sorted,
        "theme.slint's switch and the palettes disagree on the kind table"
    );

    for palette in [&dark, &light] {
        for kind in palette.kinds() {
            let well = format!("{kind}-well");
            assert!(
                palette.tokens.iter().any(|(name, _)| *name == well),
                "{} gives {kind} a mark but no `{well}` for the body of its clip",
                palette.name
            );
        }
    }
}

/// The prose `fg-muted` is the one the type scale says a sentence takes, and
/// the two grounds a sentence lands on are the panel and the page. `fg-dim` is
/// decoration — a hairline, a placeholder glyph — and stays the dimmer of the
/// two, which is what keeps it from being reached for as body copy again.
#[test]
fn body_copy_clears_aa_where_prose_sits() {
    let mut failures = Vec::new();
    for palette in palettes() {
        for surface in ["panel", "page"] {
            let ground = palette.color(surface);
            let ratio = contrast(palette.color("fg-muted"), ground, ground);
            if ratio < AA {
                failures.push(format!(
                    "{}: fg-muted on {surface} is {ratio:.2}:1, under the {AA}:1 needed",
                    palette.name
                ));
            }
        }
        let dim = contrast(
            palette.color("fg-dim"),
            palette.color("panel"),
            palette.color("panel"),
        );
        let muted = contrast(
            palette.color("fg-muted"),
            palette.color("panel"),
            palette.color("panel"),
        );
        assert!(
            dim < muted,
            "{}: fg-dim ({dim:.2}:1) is no dimmer than fg-muted ({muted:.2}:1) on panel",
            palette.name
        );
    }
    assert!(
        failures.is_empty(),
        "body copy is not readable:\n  {}",
        failures.join("\n  ")
    );
}
