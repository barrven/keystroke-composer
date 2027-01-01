//! Fermatas: what they stand on, entering them, how long they hold, and drawing them.
//!
//! A fermata is a `StaffItem::Fermata` right after the note, rest or barline it stands on. It
//! takes no place of its own, so the cursor steps over it.

use std::ops::Range;

use crate::arrange::{Part, Tags};
use crate::beaming::item_ticks;
use crate::hairpins::{is_hairpin_mark, is_played};
use crate::layout::{head_center, DrawPrimitive, SMUF_EM, STAFF_LINE_SPACING, STEP_Y};
use crate::lyrics;
use crate::model::StaffItem;
use crate::playback::TICKS_PER_QUARTER;

/// Index of the fermata on the item at `owner`.
pub(crate) fn fermata_on(items: &[StaffItem], owner: usize) -> Option<usize> {
    let can_hold = matches!(items.get(owner)?, StaffItem::Barline(_)) || is_played(&items[owner]);
    let next = (owner + 1..items.len()).find(|&i| !is_hairpin_mark(&items[i]))?;
    (can_hold && items[next] == StaffItem::Fermata).then_some(next)
}

/// Index after an item, its fermata, and the line break that a barline can have.
pub(crate) fn marks_end(items: &[StaffItem], owner: usize) -> usize {
    let end = fermata_on(items, owner).unwrap_or(owner) + 1;
    let breaks = matches!(items.get(owner), Some(StaffItem::Barline(_)))
        && items.get(end) == Some(&StaffItem::LineBreak);
    end + usize::from(breaks)
}

/// Removes an item together with its fermata and line break.
pub(crate) fn remove_with_fermata(items: &mut Vec<StaffItem>, index: usize) {
    let end = marks_end(items, index);
    if items.get(end - 1) == Some(&StaffItem::LineBreak) && end > index + 1 {
        items.remove(end - 1);
    }
    if let Some(fermata) = fermata_on(items, index) {
        items.remove(fermata);
    }
    items.remove(index);
}

/// Puts a fermata on the note or rest at the cursor, or on the last one before it, or takes it
/// away. Returns what to tell the user, if anything.
pub fn toggle(items: &mut Vec<StaffItem>, cursor: &mut usize) -> Option<String> {
    let at = *cursor;
    let holds = |i: usize| item_ticks(&items[i]) > 0;
    let own = (at < items.len() && (holds(at) || fermata_on(items, at).is_some())).then_some(at);
    let Some(owner) = own.or_else(|| (0..at.min(items.len())).rev().find(|&i| holds(i))) else {
        return Some("Enter a note or rest first, then its fermata".into());
    };
    match fermata_on(items, owner) {
        Some(fermata) => {
            items.remove(fermata);
            if *cursor > fermata {
                *cursor -= 1;
            }
        }
        None => {
            items.insert(owner + 1, StaffItem::Fermata);
            if *cursor > owner {
                *cursor += 1;
            }
        }
    }
    None
}

/// A stretch of time that is played slower, by `factor`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Hold {
    pub ticks: Range<u64>,
    pub factor: f64,
}

/// Longest that a fermata adds to a note.
const MAX_EXTRA: u64 = 2 * TICKS_PER_QUARTER;

/// A fermata doubles a note, up to two more beats. Its last beat takes all of that, so that other
/// staves play on until then.
pub(crate) fn hold(start: u64, end: u64) -> Option<Hold> {
    let length = end.saturating_sub(start);
    let held = length.min(TICKS_PER_QUARTER);
    (held > 0).then(|| Hold {
        ticks: end - held..end,
        factor: 1.0 + length.min(MAX_EXTRA) as f64 / held as f64,
    })
}

/// How much longer a fermata makes a note, in 16th notes.
pub(crate) fn extra_sixteenths(length: u64) -> u64 {
    length.min(MAX_EXTRA) / (TICKS_PER_QUARTER / 4)
}

const FERMATA: &str = "\u{E4C0}";
const HALF_WIDTH: f32 = 14.0;

/// Draws the fermatas in `range` above the staff, clear of `out[drawn..]`, which is what has been
/// drawn of this staff so far.
pub(crate) fn draw_fermatas(
    out: &mut Vec<DrawPrimitive>,
    drawn: usize,
    items: &[StaffItem],
    range: Range<usize>,
    xs: &[f32],
    staff_top: f32,
    tags: &mut Tags,
) {
    for i in range.filter(|&i| fermata_on(items, i).is_some()) {
        let x = match &items[i] {
            StaffItem::Barline(_) => xs[i] + 8.0,
            item => head_center(Some(item), xs[i]),
        };
        // One is enough for several voices.
        let is_there = |p: &DrawPrimitive| match p {
            DrawPrimitive::Text { x: other, text, .. } => text == FERMATA && (x - other).abs() < HALF_WIDTH,
            _ => false,
        };
        if out[drawn..].iter().any(is_there) {
            continue;
        }
        let top = ink_top(&out[drawn..], x - HALF_WIDTH, x + HALF_WIDTH).unwrap_or(staff_top);
        // `i` is what the fermata is on.
        let sign = (i..items.len()).find(|&at| items[at] == StaffItem::Fermata).unwrap_or(i);
        tags.add(Part::Mark, sign, out.len()..out.len() + 1);
        out.push(DrawPrimitive::Text {
            x,
            y: top.min(staff_top) - 6.0,
            text: FERMATA.to_string(),
            size: SMUF_EM,
            color: "ink".to_string(),
            font: "smufl".to_string(),
            align: "center".to_string(),
        });
    }
}

/// Highest and lowest point between `x1` and `x2` of an arc whose control point is halfway along.
pub(crate) fn arc_extent(from: (f32, f32), cy: f32, to: (f32, f32), x1: f32, x2: f32) -> Option<(f32, f32)> {
    if from.0 > x2 || to.0 < x1 {
        return None;
    }
    let width = (to.0 - from.0).max(1.0);
    let (start, end) = (((x1 - from.0) / width).max(0.0), ((x2 - from.0) / width).min(1.0));
    let y = |t: f32| (1.0 - t) * (1.0 - t) * from.1 + 2.0 * t * (1.0 - t) * cy + t * t * to.1;
    let turn = (from.1 - cy) / (from.1 - 2.0 * cy + to.1);
    let turn = if turn > start && turn < end { turn } else { start };
    let ys = [y(start), y(turn), y(end)];
    Some((ys.iter().copied().fold(f32::MAX, f32::min), ys.iter().copied().fold(f32::MIN, f32::max)))
}

/// Highest point of what is drawn between `x1` and `x2`, apart from the staff lines. Text is
/// measured generously, because the fonts are only known to the frontend.
pub(crate) fn ink_top(drawn: &[DrawPrimitive], x1: f32, x2: f32) -> Option<f32> {
    let over = |from: f32, to: f32| from.min(to) <= x2 && from.max(to) >= x1;
    let tops = drawn.iter().filter_map(|primitive| match primitive {
        DrawPrimitive::Line { x1: a, x2: b, y1, y2, color, .. } if color != "staff" => {
            over(*a, *b).then_some(y1.min(*y2))
        }
        DrawPrimitive::NoteStem { notehead_x, y_start, y_end, up, flag_count, .. } => {
            let flag = if *up && *flag_count > 0 { 13.0 } else { 0.0 };
            over(*notehead_x, notehead_x + 15.0 + flag).then_some(y_start.min(*y_end))
        }
        DrawPrimitive::Beam { x1: a, x2: b, y1, y2, .. } => {
            over(*a, b + 15.0).then_some(y1.min(*y2))
        }
        DrawPrimitive::ArcCurve { x1: a, x2: b, y1, cy, y2, .. } => {
            arc_extent((*a, *y1), *cy, (*b, *y2), x1, x2).map(|(top, _)| top)
        }
        DrawPrimitive::Text { x, y, text, size, font, align, .. } => {
            let (width, height) = match (font.as_str(), text.chars().next()) {
                // Clefs, the segno and the coda, noteheads and signs next to them, then the rest
                ("smufl", Some('\u{E047}' | '\u{E048}')) => (size * 0.7, size * 0.9),
                ("smufl", Some('\u{E05C}'..='\u{E061}')) => (size * 0.7, size * 0.52),
                ("smufl", Some('\u{E062}'..='\u{E068}')) => (size * 0.7, size * 0.27),
                ("smufl", Some('\u{E050}'..='\u{E07F}')) => (size * 0.7, size * 1.1),
                ("smufl", Some('\u{E4C0}')) => (size * 0.6, size * 0.45),
                ("smufl", Some('\u{E0A0}'..='\u{E0FF}' | '\u{E4A0}'..='\u{E4BF}')) => (size * 0.3, STEP_Y),
                // The number of a rest for several bars
                ("smufl", Some('\u{E080}'..='\u{E089}')) => {
                    (text.chars().count() as f32 * size * 0.45, STAFF_LINE_SPACING)
                }
                ("smufl", _) => (size * 0.3, STAFF_LINE_SPACING * 1.5),
                ("italic" | "lyric", _) => (lyrics::text_width(text) * size / lyrics::TEXT_SIZE, size * 0.75),
                _ => (text.chars().count() as f32 * size * 0.58, size * 0.75),
            };
            let left = match align.as_str() {
                "center" => x - width * 0.5,
                "right" => x - width,
                _ => *x,
            };
            over(left, left + width).then_some(y - height)
        }
        _ => None,
    });
    tops.reduce(f32::min)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditorCommand, EditorState};
    use crate::layout::build_layout;
    use crate::model::{BarlineType, NoteEvent};
    use EditorCommand::{DeleteBefore, InsertBarline, InsertNote, InsertRest, MoveLeft, ToggleFermata, Undo};

    const FERMATA_ITEM: StaffItem = StaffItem::Fermata;

    fn editor(commands: &[EditorCommand]) -> EditorState {
        let mut ed = EditorState::new();
        commands.iter().for_each(|c| ed.apply(c.clone()));
        ed
    }

    /// `n` for a note, `r` a rest, `|` a barline and `^` a fermata.
    fn sketch(ed: &EditorState) -> String {
        let items = ed.score.staves[0].items[3..].iter();
        items
            .map(|item| match item {
                StaffItem::Note(_) => 'n',
                StaffItem::Rest(_) => 'r',
                StaffItem::Barline(_) => '|',
                StaffItem::Fermata => '^',
                _ => '?',
            })
            .collect()
    }

    #[test]
    fn goes_on_the_note_just_entered_or_the_one_at_the_cursor() {
        let mut ed = editor(&[InsertNote, ToggleFermata, InsertRest, InsertBarline, ToggleFermata]);
        assert_eq!((sketch(&ed).as_str(), ed.cursor.item_index), ("n^r^|", 8));
        ed.apply(ToggleFermata);
        assert_eq!((sketch(&ed).as_str(), ed.cursor.item_index), ("n^r|", 7));
        // The cursor passes over it
        (0..4).for_each(|_| ed.apply(MoveLeft)); // also through the end of the bar
        assert_eq!(ed.cursor.item_index, 3);
        ed.apply(ToggleFermata);
        assert_eq!((sketch(&ed).as_str(), ed.cursor.item_index), ("nr|", 3));
        ed.apply(Undo);
        assert_eq!(sketch(&ed), "n^r|");

        let mut ed = editor(&[ToggleFermata]);
        assert!(ed.status().notice.is_some() && !ed.dirty);
        ed.apply(InsertNote);
        assert!(ed.status().notice.is_none());
    }

    #[test]
    fn stays_with_its_note() {
        // Notes entered before or after it don't take it over, and it goes when its note goes
        let mut ed = editor(&[InsertNote, InsertRest, MoveLeft, ToggleFermata, InsertNote]);
        assert_eq!(sketch(&ed), "nnr^");
        ed.apply(EditorCommand::MoveRight);
        ed.apply(InsertNote);
        assert_eq!(sketch(&ed), "nnr^n");
        ed.apply(MoveLeft);
        ed.apply(DeleteBefore);
        assert_eq!(sketch(&ed), "nnn");
        ed.apply(EditorCommand::JumpStaffEnd);
        ed.apply(ToggleFermata);
        ed.apply(EditorCommand::Extend { to: crate::selection::Extent::Left });
        ed.apply(EditorCommand::Copy);
        ed.apply(EditorCommand::Paste);
        ed.apply(EditorCommand::Paste);
        assert_eq!(sketch(&ed), "nnn^n^");
    }

    #[test]
    fn a_wedge_ends_after_it() {
        let hairpin = || EditorCommand::ToggleHairpin { kind: crate::hairpins::HairpinKind::Crescendo };
        let ed = editor(&[hairpin(), InsertNote, ToggleFermata, hairpin()]);
        assert_eq!(sketch(&ed), "?n^?");
    }

    #[test]
    fn clears_what_is_above_the_note() {
        let note = |pos| StaffItem::Note(NoteEvent { pos, ..Default::default() });
        let mut ed = EditorState::new();
        let height = |ed: &mut EditorState, item: StaffItem| {
            ed.score.staves[0].items.splice(3.., [item, FERMATA_ITEM]);
            let scene = build_layout(ed);
            let found = scene.primitives.iter().find_map(|p| match p {
                DrawPrimitive::Text { text, y, .. } if text == FERMATA => Some(*y),
                _ => None,
            });
            // Over the staff, which goes down to make room for high notes
            found.unwrap() - crate::layout::first_staff_top(&ed.score)
        };
        let low = height(&mut ed, note(0));
        assert!(height(&mut ed, note(9)) < low - 20.0);
        assert!(height(&mut ed, StaffItem::Barline(BarlineType::Final)) >= low);
    }

    #[test]
    fn long_notes_hold_their_last_beat() {
        let quarter = TICKS_PER_QUARTER;
        assert_eq!(hold(0, quarter / 2), Some(Hold { ticks: 0..quarter / 2, factor: 2.0 }));
        assert_eq!(hold(0, 4 * quarter), Some(Hold { ticks: 3 * quarter..4 * quarter, factor: 3.0 }));
        assert_eq!(hold(5, 5), None);
    }
}
