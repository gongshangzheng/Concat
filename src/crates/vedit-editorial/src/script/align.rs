// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Jareer Abdullah

//! The stretch of the two texts that is the same, and what is left either side
//! of it.
//!
//! The alignment is the **longest common subsequence** of the script's said
//! characters and the transcript's, found by dynamic programming over them. The
//! choice is the honest one for a single take read in order:
//!
//! - it needs no cost model, so there is no weight to tune and nothing hidden
//!   behind a number nobody can defend;
//! - reading order is assumed, which is what a read-aloud is - a speaker who
//!   jumps back a paragraph breaks the assumption and shows up as a skip plus
//!   something said that the script does not have, rather than as something
//!   worse;
//! - the two ways it can fail to match - a character of the script with no
//!   partner, a heard character with no partner - are exactly the two things the
//!   reviewer is looking for, so the leftover is the report.
//!
//! The cost is `O(n·m)` in said characters and four bytes a cell, so the pair is
//! measured before the table is built and refused rather than attempted: see
//! the `max_cells` parameter of the alignment. The common head and tail of the two
//! are
//! matched before anything is allocated, which is what keeps the ordinary case -
//! a long script whose differences are somewhere in the middle - small; a
//! twenty-second spot is a hundred cells and a ten-minute narration of three
//! thousand characters is nine million.

/// A stretch both texts agree on, in their own said positions.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Run {
    /// The script's said characters, `[start, end)`.
    pub ours: (usize, usize),
    /// The transcript's.
    pub heard: (usize, usize),
}

impl Run {
    /// How many characters of the script it covers.
    pub fn len(&self) -> usize {
        self.ours.1 - self.ours.0
    }
}

/// The longest common subsequence of `ours` and `theirs`, as the pairs of
/// positions it keeps, in order.
///
/// `max_cells` is the size of the table this is willing to build - one row per
/// character of `ours` and one column per character of `theirs`, over what the
/// two do not have in common - and it is refused, with the count it would have
/// needed, rather than run: the caller names the refusal instead of the window
/// freezing on it.
pub(crate) fn longest_common(
    ours: &[char],
    theirs: &[char],
    max_cells: usize,
) -> Result<Vec<(usize, usize)>, usize> {
    // What the two open and close with is settled first: those pairs are in
    // every longest subsequence, and taking them out is what keeps the table
    // small when the differences are in the middle of a long script.
    let head = ours
        .iter()
        .zip(theirs)
        .take_while(|(ours, theirs)| ours == theirs)
        .count();
    let tail = ours
        .iter()
        .rev()
        .zip(theirs.iter().rev())
        .take_while(|(ours, theirs)| ours == theirs)
        .count()
        .min(ours.len() - head)
        .min(theirs.len() - head);
    let ours_mid = &ours[head..ours.len() - tail];
    let theirs_mid = &theirs[head..theirs.len() - tail];
    let (n, m) = (ours_mid.len(), theirs_mid.len());

    let cells = (n + 1).saturating_mul(m + 1);
    if cells > max_cells {
        return Err(cells);
    }

    let width = m + 1;
    let mut table = vec![0_u32; cells];
    for i in 1..=n {
        for j in 1..=m {
            table[i * width + j] = if ours_mid[i - 1] == theirs_mid[j - 1] {
                table[(i - 1) * width + j - 1] + 1
            } else {
                table[(i - 1) * width + j].max(table[i * width + j - 1])
            };
        }
    }

    let mut middle = Vec::with_capacity(table[n * width + m] as usize);
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        if ours_mid[i - 1] == theirs_mid[j - 1] {
            middle.push((i - 1 + head, j - 1 + head));
            i -= 1;
            j -= 1;
        } else if table[(i - 1) * width + j] > table[i * width + j - 1] {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    middle.reverse();

    let mut pairs = Vec::with_capacity(head + middle.len() + tail);
    pairs.extend((0..head).map(|at| (at, at)));
    pairs.extend(middle);
    pairs.extend((0..tail).map(|at| (ours.len() - tail + at, theirs.len() - tail + at)));
    Ok(pairs)
}

/// The matched pairs that sit next to each other on both sides, in order.
pub(crate) fn runs_of(pairs: &[(usize, usize)]) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for &(i, j) in pairs {
        match runs.last_mut() {
            Some(last) if last.ours.1 == i && last.heard.1 == j => {
                last.ours.1 = i + 1;
                last.heard.1 = j + 1;
            }
            _ => runs.push(Run {
                ours: (i, i + 1),
                heard: (j, j + 1),
            }),
        }
    }
    runs
}

/// The runs, with two that differ by no more than `tolerance` characters on
/// *both* sides made one.
///
/// A character the voice got wrong - a misread, a name said with the wrong
/// syllable - leaves a character of the script unmatched and a character of the
/// transcript unmatched, side by side. Read on its own that is a skip and an
/// addition, and the reviewer gets two findings for one word read slightly off.
/// Where the small remainder is on both sides at once, it is a difference of
/// reading and not of words, and it is kept inside the stretch it happened in.
///
/// What this deliberately does not do is absorb a remainder on one side only: an
/// extra word the script does not have, or a word of the script left out, has
/// nothing on the other side to pair with, and that is exactly what the reviewer
/// is being shown. `tolerance` is one in the default reading: two characters out
/// on both sides is a different word, not the same one read off, and the
/// 4.1 `zh-transcribe` take shows how quickly that stops being a detail - a
/// script's `的三个要点` against a voice's `那个` is one character of remainder
/// on the heard side and two on the script's, and at two it disappeared.
pub(crate) fn merge_close(runs: Vec<Run>, tolerance: usize) -> Vec<Run> {
    let mut merged: Vec<Run> = Vec::with_capacity(runs.len());
    for run in runs {
        match merged.last_mut() {
            Some(last) => {
                let ours_gap = run.ours.0 - last.ours.1;
                let heard_gap = run.heard.0 - last.heard.1;
                if ours_gap > 0 && heard_gap > 0 && ours_gap <= tolerance && heard_gap <= tolerance
                {
                    last.ours.1 = run.ours.1;
                    last.heard.1 = run.heard.1;
                    continue;
                }
                merged.push(run);
            }
            None => merged.push(run),
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    fn pairs(ours: &str, theirs: &str) -> Vec<(usize, usize)> {
        longest_common(&chars(ours), &chars(theirs), 1_000_000).expect("small enough")
    }

    #[test]
    fn the_same_text_matches_every_character_in_one_run() {
        let runs = runs_of(&pairs("今天聊剪辑", "今天聊剪辑"));
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].ours, (0, 5));
        assert_eq!(runs[0].heard, (0, 5));
    }

    #[test]
    fn what_only_one_side_has_is_left_between_the_runs() {
        let runs = runs_of(&pairs("今天聊剪辑", "今天那个聊剪辑"));
        assert_eq!(runs.len(), 2);
        assert_eq!(runs[0].ours, (0, 2));
        // The transcript's 那个 sits between them.
        assert_eq!(runs[1].heard, (4, 7));
    }

    #[test]
    fn a_character_read_wrongly_is_still_one_stretch() {
        // 顿 said as 慢: one character out on each side, which is a word read
        // slightly off and not two findings.
        let runs = runs_of(&pairs("我们先把停顿找出来", "我们先把停慢找出来"));
        assert_eq!(runs.len(), 2);
        let merged = merge_close(runs, 1);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].ours, (0, 9));
        assert_eq!(merged[0].heard, (0, 9));
    }

    #[test]
    fn two_characters_out_is_a_different_word_and_stays_two_findings() {
        // 的三个要点 against 那个: two characters of the script and one of the
        // voice, which is not the same word read off.
        let runs = runs_of(&pairs("剪辑的三个要点", "剪辑那个"));
        let merged = merge_close(runs, 1);
        assert!(merged.len() > 1, "not absorbed: {merged:?}");
    }

    #[test]
    fn a_word_one_side_does_not_have_is_not_swallowed() {
        // 呃 said and not written: nothing on the other side to pair it with.
        let runs = runs_of(&pairs("大家好今天聊剪辑", "大家好呃今天聊剪辑"));
        let merged = merge_close(runs, 2);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[1].heard.0 - merged[0].heard.1, 1);
        assert_eq!(merged[1].ours.0 - merged[0].ours.1, 0);
    }

    #[test]
    fn a_pair_too_long_to_align_is_refused_with_the_size_it_would_have_been() {
        let ours = chars(&"甲".repeat(3_000));
        let theirs = chars(&"乙".repeat(3_000));
        let refused = longest_common(&ours, &theirs, 1_000_000).expect_err("too big");
        assert_eq!(refused, 3_001 * 3_001);
    }

    #[test]
    fn a_pair_that_is_the_same_all_the_way_through_is_answered_without_the_table() {
        // A hundred thousand characters a side, but nothing to align: the head
        // is all of it, and no table is ever built.
        let ours = chars(&"甲".repeat(100_000));
        let pairs = longest_common(&ours, &ours, 16).expect("no table needed");
        assert_eq!(pairs.len(), 100_000);
    }
}
