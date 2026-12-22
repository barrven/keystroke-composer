//! First and second endings: which bars their brackets cover, and the order in which repeats and
//! endings make a staff play.
//!
//! An ending is one `StaffItem::Ending` where it starts. Where it stops follows from the
//! barlines, so inserting or deleting bars never leaves a loose end behind.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::{BarlineType, Staff, StaffItem};

/// The passes through a repeated section on which an ending is played.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct EndingPasses {
    /// Bit 0 is the 1st ending, bit 7 the 8th.
    pub numbers: u8,
    /// Also the one to play after a D.C. or D.S. (NoteWorthy's `D`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub after_jump: bool,
}

impl EndingPasses {
    /// Numbers outside 1 to 8 are ignored.
    pub fn from_numbers(numbers: impl IntoIterator<Item = u8>) -> Self {
        let bits = numbers.into_iter().filter(|n| (1..=8).contains(n));
        Self {
            numbers: bits.fold(0, |all, n| all | 1 << (n - 1)),
            after_jump: false,
        }
    }

    pub fn is_empty(self) -> bool {
        self == Self::default()
    }

    fn includes(self, pass: u8) -> bool {
        (1..=8).contains(&pass) && self.numbers & (1 << (pass - 1)) != 0
    }

    fn last(self) -> u8 {
        8 - self.numbers.leading_zeros() as u8
    }

    /// The numbers as `1, 2`.
    pub fn list(self) -> String {
        let numbers = (1..=8).filter(|&n| self.includes(n));
        numbers.map(|n| n.to_string()).collect::<Vec<_>>().join(", ")
    }

    /// What to print inside the bracket.
    pub fn label(self) -> String {
        match self.numbers {
            0 => "D".to_string(),
            _ => format!("{}.", self.list()),
        }
    }
}

/// The bars under one ending bracket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndingSpan {
    pub passes: EndingPasses,
    /// Index of the `Ending` item.
    pub start: usize,
    /// Index of the barline it reaches, or the number of items when there is none.
    pub end: usize,
    /// Whether the bracket turns down at its end, as it does at a repeat sign.
    pub closed: bool,
}

/// Every ending of a staff. One that leads back covers everything up to its repeat sign; the last
/// one has no sign to end it, so its bracket covers one bar and stays open.
pub fn ending_spans(items: &[StaffItem]) -> Vec<EndingSpan> {
    let mut spans = Vec::new();
    for (start, item) in items.iter().enumerate() {
        let StaffItem::Ending(passes) = item else {
            continue;
        };
        let after = || (start + 1..items.len()).map(|i| (i, &items[i]));
        let repeat = after()
            .find(|(_, item)| match item {
                StaffItem::Barline(kind) => *kind != BarlineType::Single,
                StaffItem::Ending(_) => true,
                _ => false,
            })
            .filter(|(_, item)| **item == StaffItem::Barline(BarlineType::RepeatEnd));
        let first_bar = || {
            after()
                .find(|(_, item)| matches!(item, StaffItem::Barline(_) | StaffItem::Ending(_)))
                .map_or(items.len(), |(i, _)| i)
        };
        spans.push(EndingSpan {
            passes: *passes,
            start,
            end: repeat.map_or_else(first_bar, |(i, _)| i),
            closed: repeat.is_some(),
        });
    }
    spans
}

/// Endings to follow on each staff, by the index of the item they stand before. A staff that has
/// none of its own follows those of another staff with the same repeats, so the two stay together.
pub fn endings_to_follow(staves: &[Staff]) -> Vec<BTreeMap<usize, EndingPasses>> {
    let own: Vec<BTreeMap<usize, EndingPasses>> = staves
        .iter()
        .map(|staff| {
            let items = staff.items.iter().enumerate();
            items
                .filter_map(|(i, item)| match item {
                    StaffItem::Ending(passes) => Some((i, *passes)),
                    _ => None,
                })
                .collect()
        })
        .collect();
    let bars: Vec<Vec<(usize, bool, bool)>> = staves.iter().map(|s| repeat_signs(s)).collect();
    let same_repeats = |a: usize, b: usize| {
        bars[a].len() == bars[b].len()
            && bars[a].iter().zip(&bars[b]).all(|(x, y)| (x.1, x.2) == (y.1, y.2))
    };

    (0..staves.len())
        .map(|staff| {
            let lender = (0..staves.len()).find(|&i| !own[i].is_empty() && same_repeats(i, staff));
            match lender {
                Some(lender) if own[staff].is_empty() => own[lender]
                    .iter()
                    .map(|(&at, &passes)| {
                        let bar = bars[lender].iter().take_while(|b| b.0 < at).count();
                        let start = bar.checked_sub(1).map_or(0, |b| bars[staff][b].0 + 1);
                        (start, passes)
                    })
                    .collect(),
                _ => own[staff].clone(),
            }
        })
        .collect()
}

/// Index of each barline, and whether it opens or closes a repeat.
fn repeat_signs(staff: &Staff) -> Vec<(usize, bool, bool)> {
    let items = staff.items.iter().enumerate();
    items
        .filter_map(|(i, item)| match item {
            StaffItem::Barline(kind) => Some((
                i,
                *kind == BarlineType::RepeatStart,
                *kind == BarlineType::RepeatEnd,
            )),
            _ => None,
        })
        .collect()
}

/// Item indices in the order they are performed. A repeated section plays twice, or as often as
/// its endings ask for; on each pass only the endings meant for it are played.
pub fn performance_order(
    items: &[StaffItem],
    endings: &BTreeMap<usize, EndingPasses>,
) -> Vec<usize> {
    let mut order = Vec::with_capacity(items.len());
    let mut section_start = 0;
    let mut pass = 1;
    let mut in_last_ending = false;
    let mut i = 0;
    while i < items.len() {
        if let Some(passes) = endings.get(&i) {
            if !passes.includes(pass) {
                i = skip_ending(items, endings, i);
                // The next ending may start right here
                if endings.contains_key(&i) {
                    continue;
                }
                in_last_ending = false;
                if i >= items.len() {
                    break;
                }
            } else {
                in_last_ending = pass > 1 && pass >= pass_count(items, endings, section_start);
            }
        }
        order.push(i);
        match items[i] {
            StaffItem::Barline(BarlineType::RepeatStart) => {
                section_start = i + 1;
                pass = 1;
                in_last_ending = false;
            }
            StaffItem::Barline(BarlineType::RepeatEnd) => {
                if pass < pass_count(items, endings, section_start) {
                    pass += 1;
                    i = section_start;
                    continue;
                }
                section_start = i + 1;
                pass = 1;
                in_last_ending = false;
            }
            StaffItem::Barline(BarlineType::Double | BarlineType::Final) if in_last_ending => {
                section_start = i + 1;
                pass = 1;
                in_last_ending = false;
            }
            _ => {}
        }
        i += 1;
    }
    order
}

/// Where play goes on when the ending at `start` is not for this pass. As with its bracket, an
/// ending that nothing closes is one bar long.
fn skip_ending(
    items: &[StaffItem],
    endings: &BTreeMap<usize, EndingPasses>,
    start: usize,
) -> usize {
    let mut first_barline = None;
    for i in start + 1..items.len() {
        if endings.contains_key(&i) {
            return i;
        }
        match items[i] {
            StaffItem::Barline(BarlineType::RepeatEnd) => return i + 1,
            StaffItem::Barline(kind) => {
                first_barline = first_barline.or(Some(i));
                if kind != BarlineType::Single {
                    break;
                }
            }
            _ => {}
        }
    }
    first_barline.unwrap_or(items.len())
}

/// How often the section from `section_start` is played, going by all endings that belong to it.
fn pass_count(
    items: &[StaffItem],
    endings: &BTreeMap<usize, EndingPasses>,
    section_start: usize,
) -> u8 {
    let mut count = 2;
    // Past a repeat sign, only an ending standing right there still belongs to the section.
    let mut after_repeat = false;
    for (i, item) in items.iter().enumerate().skip(section_start) {
        if let Some(passes) = endings.get(&i) {
            count = count.max(passes.last());
            after_repeat = false;
        }
        match item {
            StaffItem::Barline(BarlineType::RepeatStart) => break,
            StaffItem::Barline(BarlineType::RepeatEnd) => after_repeat = true,
            StaffItem::Barline(_) | StaffItem::Rest(_) if after_repeat => break,
            StaffItem::Note(_) | StaffItem::Chord(_) if after_repeat => break,
            _ => {}
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Duration, Score};

    /// Builds items from a sketch: letters are rests, `|` a barline, `[` and `]` start and end a
    /// repeat, `!` a double barline, and `1`, `2`, ... an ending, `12` one for two passes.
    fn items(sketch: &str) -> Vec<StaffItem> {
        let mut out = Vec::new();
        let mut chars = sketch.chars().peekable();
        while let Some(c) = chars.next() {
            out.push(match c {
                '|' => StaffItem::Barline(BarlineType::Single),
                '[' => StaffItem::Barline(BarlineType::RepeatStart),
                ']' => StaffItem::Barline(BarlineType::RepeatEnd),
                '!' => StaffItem::Barline(BarlineType::Double),
                '1'..='8' => {
                    let mut numbers = vec![c as u8 - b'0'];
                    while let Some(d) = chars.next_if(char::is_ascii_digit) {
                        numbers.push(d as u8 - b'0');
                    }
                    StaffItem::Ending(EndingPasses::from_numbers(numbers))
                }
                _ => StaffItem::Rest(Duration::default()),
            });
        }
        out
    }

    /// The letters of a sketch in the order they are played.
    fn played(sketches: &[&str], staff: usize) -> String {
        let staves: Vec<Staff> = sketches
            .iter()
            .map(|sketch| Staff { items: items(sketch), ..Score::new_starter().staves.remove(0) })
            .collect();
        // One character per item, as `items` made them
        let mut names: Vec<char> = Vec::new();
        for c in sketches[staff].chars() {
            if !(c.is_ascii_digit() && names.last().is_some_and(char::is_ascii_digit)) {
                names.push(c);
            }
        }
        performance_order(&staves[staff].items, &endings_to_follow(&staves)[staff])
            .into_iter()
            .map(|i| names[i])
            .filter(char::is_ascii_alphabetic)
            .collect()
    }

    #[test]
    fn plays_each_ending_on_its_pass() {
        assert_eq!(played(&["a|1b]2c!d"], 0), "abacd");
        assert_eq!(played(&["a[b|12c|d|e]3f|g"], 0), "abcdebcdebfg");
        assert_eq!(played(&["[a|1b]2c]3d|e"], 0), "abacade");
        // Two sections in a row, as in NoteWorthy's own sample
        assert_eq!(played(&["a|1b]2c!d[e|12f]3g|h"], 0), "abacdefefegh");
    }

    #[test]
    fn plays_incomplete_endings_sensibly() {
        assert_eq!(played(&["a]b]c"], 0), "aabbc"); // no endings at all
        assert_eq!(played(&["a|1b]c"], 0), "abac"); // no second ending
        assert_eq!(played(&["a|12b]c"], 0), "ababc"); // both on one
        assert_eq!(played(&["a|1b]2c]d"], 0), "abacd"); // a stray sign after the last one
        assert_eq!(played(&["a|1b]2c!d]e"], 0), "abacdde"); // a new section
        assert_eq!(played(&["a|1b|2c|d"], 0), "abd"); // no repeat sign
        assert_eq!(played(&["3a|b"], 0), "b");
    }

    #[test]
    fn a_staff_without_endings_follows_the_others() {
        assert_eq!(played(&["a|1b]2c!d", "e|f]g|h"], 1), "efegh");
        // Different repeats: each staff goes its own way
        assert_eq!(played(&["a|1b]2c!d", "e|f|g|h"], 1), "efgh");
    }

    #[test]
    fn brackets_reach_the_repeat_sign_or_one_bar() {
        let spans: Vec<_> = ending_spans(&items("a|12b|c]3d|e|f"))
            .iter()
            .map(|s| (s.start, s.end, s.closed, s.passes.label()))
            .collect();
        assert_eq!(spans, [(2, 6, true, "1, 2.".to_string()), (7, 9, false, "3.".to_string())]);
        assert_eq!(ending_spans(&items("1a"))[0].end, 2);
    }
}
