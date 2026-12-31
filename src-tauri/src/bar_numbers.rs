//! Counting bars for the reader, and the numbers written over every so many of them.
//!
//! Everything that shows a bar number counts here, so that the page, the print and the toolbar
//! can't disagree.

use std::ops::Range;

use crate::beaming::item_ticks;
use crate::fermatas::ink_top;
use crate::layout::DrawPrimitive;
use crate::lyrics::{self, text_width};
use crate::model::{BarlineType, StaffItem};

/// Numbers further apart than this are taken for a mistake.
pub const MAX_INTERVAL: u16 = 100;
/// Size on screen and on paper, where it is that of the numbers at the start of the lines.
const SCREEN_SIZE: f32 = 14.0;
pub(crate) const PRINT_SIZE: f32 = 20.0;
/// Clear space between a number and what is under it.
const GAP: f32 = 5.0;
/// What a number on screen adds to the height of what is over a staff.
pub(crate) const ROOM: f32 = SCREEN_SIZE + GAP;

/// The barlines that open a new bar, with the number of that bar. A repeat sign right after a
/// barline doesn't open another one.
fn openings(items: &[StaffItem]) -> impl Iterator<Item = (usize, usize)> + '_ {
    let mut number = 1;
    let mut empty = true;
    items.iter().enumerate().filter_map(move |(i, item)| {
        if let StaffItem::Barline(kind) = item {
            let opens = !(empty && *kind == BarlineType::RepeatStart);
            number += usize::from(opens);
            empty = true;
            return opens.then_some((i, number));
        }
        empty &= item_ticks(item) == 0;
        // A multi-measure rest is drawn as one item, but every bar in it counts.
        number += item.multi_rest().map_or(0, |bars| usize::from(bars) - 1);
        None
    })
}

/// Number of the bar that contains `end`.
pub(crate) fn number_at(items: &[StaffItem], end: usize) -> usize {
    openings(&items[..end]).last().map_or(1, |(_, number)| number)
}

/// Writes the number over the start of every `interval`th bar that starts in `range`, clear of
/// `out[drawn..]`. None are written for an interval of 0. The bar at the start of the range is
/// left out: the first bar of a score needs no number, and printed lines begin with theirs.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_bar_numbers(
    out: &mut Vec<DrawPrimitive>,
    drawn: usize,
    items: &[StaffItem],
    range: Range<usize>,
    xs: &[f32],
    staff_top: f32,
    interval: u16,
    on_paper: bool,
) {
    if interval == 0 {
        return;
    }
    let (size, color) = if on_paper { (PRINT_SIZE, "ink") } else { (SCREEN_SIZE, "muted") };
    let is_music = |i: &StaffItem| item_ticks(i) > 0 || matches!(i, StaffItem::Barline(_));
    for (barline, number) in openings(&items[..range.end]) {
        // The bar after the last barline of a line is on the next line, or doesn't exist.
        let starts_here = barline >= range.start && items[barline + 1..range.end].iter().any(is_music);
        if !starts_here || number % usize::from(interval) != 0 {
            continue;
        }
        let text = number.to_string();
        let x = xs[barline] + 8.0;
        let width = text_width(&text) * size / lyrics::TEXT_SIZE;
        let top = ink_top(&out[drawn..], x - 2.0, x + width + 2.0).unwrap_or(staff_top).min(staff_top);
        out.push(DrawPrimitive::Text {
            x,
            y: top - GAP,
            text,
            size,
            color: color.to_string(),
            font: "italic".to_string(),
            align: "left".to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::EditorState;
    use crate::layout::build_layout;
    use crate::model::{Duration, DurationBase, NoteEvent};
    use crate::pagination::layout_systems;

    const BAR: StaffItem = StaffItem::Barline(BarlineType::Single);

    fn editor(bars: usize, interval: u16) -> EditorState {
        let mut ed = EditorState::new();
        ed.bar_number_interval = interval;
        let duration = Duration { base: DurationBase::Whole, ..Duration::default() };
        let note = StaffItem::Note(NoteEvent { duration, ..NoteEvent::default() });
        for staff in &mut ed.score.staves {
            staff.items.extend((0..bars).flat_map(|_| [note.clone(), BAR]));
        }
        ed
    }

    fn numbers(primitives: &[DrawPrimitive]) -> Vec<(usize, f32)> {
        let number = |p: &DrawPrimitive| match p {
            DrawPrimitive::Text { x, text, font, .. } if font == "italic" => Some((text.parse().ok()?, *x)),
            _ => None,
        };
        primitives.iter().filter_map(number).collect()
    }

    fn on_screen(ed: &EditorState) -> Vec<usize> {
        numbers(&build_layout(ed).primitives).into_iter().map(|n| n.0).collect()
    }

    #[test]
    fn every_so_many_bars_get_a_number_once() {
        assert!(on_screen(&editor(12, 0)).is_empty());
        assert_eq!(on_screen(&editor(12, 5)), [5, 10]);
        // Not the first bar, nor one after the last barline
        assert_eq!(on_screen(&editor(4, 1)), [2, 3, 4]);
    }

    #[test]
    fn a_repeat_sign_after_a_barline_is_not_a_bar() {
        let mut ed = editor(4, 1);
        for staff in &mut ed.score.staves {
            staff.items.insert(5, StaffItem::Barline(BarlineType::RepeatStart));
        }
        assert_eq!(on_screen(&ed), [2, 3, 4]);
        ed.cursor.item_index = 6;
        assert_eq!(ed.status().bar_number, 2); // the toolbar agrees
    }

    #[test]
    fn printed_lines_start_with_their_number_and_have_no_other_twice() {
        let ed = editor(60, 5);
        let lines = |interval| -> Vec<Vec<(usize, f32)>> {
            layout_systems(&ed.score, 900.0, interval).iter().map(|l| numbers(&l.primitives)).collect()
        };
        assert!(lines(0).iter().skip(1).all(|line| line.len() == 1));
        let starts: Vec<usize> = lines(0).iter().flatten().map(|n| n.0).collect();
        assert!(starts.len() > 2);
        let mut all: Vec<usize> = lines(5).iter().flatten().map(|n| n.0).collect();
        all.sort_unstable();
        let mut expected: Vec<usize> = (1..=12).map(|n| n * 5).chain(starts).collect();
        expected.sort_unstable();
        expected.dedup();
        assert_eq!(all, expected);
    }

    #[test]
    fn every_bar_of_a_multi_measure_rest_counts() {
        let mut ed = editor(8, 1);
        let duration = Duration { base: DurationBase::Whole, ..Duration::default() };
        for staff in &mut ed.score.staves {
            let bars = staff.items.iter_mut().filter(|i| matches!(i, StaffItem::Note(_)));
            bars.skip(2).take(4).for_each(|bar| *bar = StaffItem::Rest(duration));
        }
        assert_eq!(on_screen(&ed), [2, 3, 7, 8]);
        let mut print: Vec<usize> = (layout_systems(&ed.score, 900.0, 1).iter())
            .flat_map(|line| numbers(&line.primitives))
            .map(|n| n.0)
            .collect();
        print.sort_unstable();
        assert_eq!(print, [2, 3, 7, 8]);
    }
}
