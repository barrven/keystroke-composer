//! Rehearsal marks: the letters, numbers or names in a box that a rehearsal can start from.
//!
//! Each is a `StaffItem::Rehearsal` at the very start of its bar, before the signatures there, on
//! the top staff. It holds for all staves and takes no place of its own, so the cursor steps over
//! it. Marks that count on from each other keep doing so when one is added or taken away.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::arrange::{Part, Tags};
use crate::editor::Cursor;
use crate::fermatas::ink_top;
use crate::hairpins::is_played;
use crate::layout::DrawPrimitive;
use crate::lyrics;
use crate::model::{BarlineType, Score, Staff, StaffItem};
use crate::signatures::bar_start;

/// The mark of each bar that has one. Bars are counted from 0.
pub(crate) type Marks = BTreeMap<usize, String>;

fn is_barline(item: &StaffItem) -> bool {
    matches!(item, StaffItem::Barline(_))
}

/// The marks on one staff with their bars, and whether each is at the start of its bar.
fn on_staff(items: &[StaffItem]) -> Vec<(usize, &String, bool)> {
    let (mut bar, mut begins) = (0, true);
    let mut found = Vec::new();
    for item in items {
        match item {
            StaffItem::Barline(_) => (bar, begins) = (bar + 1, true),
            StaffItem::Rehearsal(label) => found.push((bar, label, begins)),
            item => begins &= !is_played(item),
        }
    }
    found
}

/// Every mark with its bar, and whether it stays. It doesn't when it lost the start of its bar, or
/// another one came to stand there: the last one belongs to the music that is left.
fn all(staves: &[Staff]) -> Vec<(usize, String, bool)> {
    let mut all: Vec<(usize, String, bool)> = Vec::new();
    for staff in staves {
        let taken: Vec<usize> = all.iter().map(|m| m.0).collect();
        let marks = on_staff(&staff.items);
        for (i, &(bar, label, begins)) in marks.iter().enumerate() {
            if !taken.contains(&bar) {
                let last = !marks[i + 1..].iter().any(|m| m.0 == bar && m.2);
                all.push((bar, label.clone(), begins && last));
            }
        }
    }
    all.sort_by_key(|m| m.0);
    all
}

/// The rehearsal marks of a score, by how many barlines come before each.
pub(crate) fn of(score: &Score) -> Marks {
    all(&score.staves).into_iter().filter(|m| m.2).map(|(bar, label, _)| (bar, label)).collect()
}

/// Replaces the rehearsal marks of a score. They go on the top staff, or on the first one that is
/// long enough.
pub(crate) fn set(score: &mut Score, cursor: &mut Cursor, marks: &Marks) {
    for (index, staff) in score.staves.iter_mut().enumerate() {
        for i in (0..staff.items.len()).rev() {
            if matches!(staff.items[i], StaffItem::Rehearsal(_)) {
                staff.items.remove(i);
                if cursor.staff_index == index && cursor.item_index > i {
                    cursor.item_index -= 1;
                }
            }
        }
    }
    for (&bar, label) in marks {
        if let Some((index, at)) = place(&score.staves, bar) {
            score.staves[index].items.insert(at, StaffItem::Rehearsal(label.clone()));
            if cursor.staff_index == index && cursor.item_index >= at {
                cursor.item_index += 1;
            }
        }
    }
}

/// The staff and index where the mark of a bar goes.
pub(crate) fn place(staves: &[Staff], bar: usize) -> Option<(usize, usize)> {
    staves.iter().enumerate().find_map(|(i, s)| Some((i, bar_start(&s.items, bar)?)))
}

/// Puts the marks back in order after an edit that moved, joined or removed bars.
pub(crate) fn settle(score: &mut Score, cursor: &mut Cursor) {
    let before = all(&score.staves);
    if before.is_empty() {
        return;
    }
    let mut marks: Marks = before.iter().filter(|m| m.2).map(|m| (m.0, m.1.clone())).collect();
    if marks.len() < before.len() {
        let labels: Vec<&str> = before.iter().map(|m| m.1.as_str()).collect();
        let kept = before.iter().zip(counting(&labels)).filter(|(m, _)| m.2);
        let counting: Vec<_> = kept.map(|(m, counted)| (m.0, counted)).collect();
        count_on(&mut marks, &counting, None);
    }
    set(score, cursor, &marks);
}

/// What marks count in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Series {
    Capitals,
    Letters,
    Numbers,
}

impl Series {
    fn label(self, number: u32) -> String {
        let letters = |first: u8| {
            let index = number.max(1) - 1;
            let letter = char::from(first + (index % 26) as u8);
            String::from(letter).repeat(index as usize / 26 + 1)
        };
        match self {
            Series::Capitals => letters(b'A'),
            Series::Letters => letters(b'a'),
            Series::Numbers => number.to_string(),
        }
    }
}

/// `C` is the third of the capitals, and `CC`, which comes after `BB`, the 29th.
fn parse(label: &str) -> Option<(Series, u32)> {
    let first = label.bytes().next()?;
    if label.bytes().all(|b| b.is_ascii_digit()) {
        let number = label.parse().ok().filter(|&n| n > 0 && n < 100_000)?;
        return Some((Series::Numbers, number)).filter(|(series, n)| series.label(*n) == label);
    }
    let repeated = label.bytes().all(|b| b == first) && label.len() <= 4;
    let (series, start) = match first {
        b'A'..=b'Z' => (Series::Capitals, b'A'),
        b'a'..=b'z' => (Series::Letters, b'a'),
        _ => return None,
    };
    repeated.then(|| (series, 26 * (label.len() as u32 - 1) + u32::from(first - start) + 1))
}

/// For every label its series, if it counts on from the one before it in that series, or is the
/// first and starts it.
fn counting(labels: &[&str]) -> Vec<Option<Series>> {
    let parsed: Vec<_> = labels.iter().map(|l| parse(l)).collect();
    let counts = |i: usize| {
        let (series, number) = parsed[i]?;
        let before = parsed[..i].iter().rev().flatten().find(|(s, _)| *s == series);
        (number == before.map_or(1, |(_, n)| n + 1)).then_some(series)
    };
    (0..labels.len()).map(counts).collect()
}

/// Gives the marks in `counting` the labels that come next in their series. `changed` is a series
/// that now counts in another one.
fn count_on(marks: &mut Marks, counting: &[(usize, Option<Series>)], changed: Option<(usize, Series, Series)>) {
    for &(bar, series) in counting {
        let Some(mut series) = series else { continue };
        if let Some((from, old, new)) = changed {
            if bar > from && series == old {
                series = new;
            }
        }
        let label = next_in(marks, bar, series);
        marks.insert(bar, label);
    }
}

fn next_in(marks: &Marks, bar: usize, series: Series) -> String {
    let mut before = marks.range(..bar).rev().filter_map(|(_, label)| parse(label));
    series.label(before.find(|(s, _)| *s == series).map_or(1, |(_, n)| n + 1))
}

/// The label a new mark on `bar` would have: it counts on from the marks before it, or else starts
/// what those after it count in.
pub(crate) fn suggestion(marks: &Marks, bar: usize) -> String {
    let before = marks.range(..bar).rev().find_map(|(_, label)| parse(label));
    let after = || marks.range(bar + 1..).find_map(|(_, label)| parse(label));
    let series = before.or_else(after).map_or(Series::Capitals, |(series, _)| series);
    next_in(marks, bar, series)
}

/// Bar of the cursor. On a barline, that is the bar after it, which is where the mark is.
pub(crate) fn cursor_bar(score: &Score, cursor: &Cursor, on_sign: bool) -> usize {
    let items = &score.staves[cursor.staff_index].items;
    let end = (cursor.item_index + usize::from(on_sign)).min(items.len());
    items[..end].iter().filter(|i| is_barline(i)).count()
}

/// Gives a bar this mark, or none when `label` is empty. The marks that counted on from each other
/// still do afterwards. Returns what to tell the user, if anything.
pub fn put(score: &mut Score, cursor: &mut Cursor, bar: usize, label: &str) -> Option<String> {
    // One line, whatever was pasted
    let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
    place(&score.staves, bar)?;
    let mut marks = of(score);
    let labels: Vec<&str> = marks.values().map(String::as_str).collect();
    let mut counting: Vec<_> = marks.keys().copied().zip(counting(&labels)).collect();
    counting.retain(|(b, _)| *b != bar);
    let old = if label.is_empty() { marks.remove(&bar) } else { marks.insert(bar, label.clone()) };
    let series = |label: &str| parse(label).map(|(series, _)| series);
    let changed = old.as_deref().and_then(series).zip(series(&label)).filter(|(old, new)| old != new);
    count_on(&mut marks, &counting, changed.map(|(old, new)| (bar, old, new)));
    set(score, cursor, &marks);
    old.filter(|_| label.is_empty()).map(|old| format!("Rehearsal mark {old} removed"))
}

/// Adds the next mark to a bar, or takes away the one it has.
pub fn toggle(score: &mut Score, cursor: &mut Cursor, bar: usize) -> Option<String> {
    let marks = of(score);
    let label = if marks.contains_key(&bar) { String::new() } else { suggestion(&marks, bar) };
    put(score, cursor, bar, &label)
}

/// Font role of the text, which nothing else has.
pub(crate) const FONT: &str = "rehearsal";
pub(crate) const TEXT_SIZE: f32 = 23.0;
const BOX_HEIGHT: f32 = 31.0;
const PADDING: f32 = 6.0;
const LINE: f32 = 1.5;
const GAP: f32 = 6.0;
/// From the baseline of the text down to the edge of its box, and up to it.
pub(crate) const BOX_BELOW: f32 = 7.5;
pub(crate) const BOX_ABOVE: f32 = BOX_HEIGHT - BOX_BELOW;

/// Height that marks take over a staff. One at the start has a clef under it, and the name of the
/// staff goes over it.
pub(crate) fn room(items: &[StaffItem]) -> f32 {
    const CLEF: f32 = 17.0;
    const NAME: f32 = 16.0;
    match on_staff(items).first() {
        None => 0.0,
        Some((0, ..)) => BOX_HEIGHT + GAP + CLEF + NAME,
        Some(_) => BOX_HEIGHT + GAP,
    }
}

/// Estimated on the generous side, for bold letters.
fn text_width(label: &str) -> f32 {
    lyrics::text_width(label) * 1.2 * TEXT_SIZE / lyrics::TEXT_SIZE
}

fn box_width(label: &str) -> f32 {
    (text_width(label) + 2.0 * PADDING).max(BOX_HEIGHT)
}

/// Where the text of a mark is.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DrawnMark {
    /// Index of its item.
    pub index: usize,
    pub bar: usize,
    pub label: String,
    /// Center of the text.
    pub x: f32,
    /// Baseline of the text.
    pub y: f32,
}

impl DrawnMark {
    pub fn left(&self) -> f32 {
        self.x - text_width(&self.label) * 0.5
    }
}

/// What it takes to put marks over one staff of a system.
pub(crate) struct Lane<'a> {
    /// Everything else that is drawn of this staff.
    pub drawn: &'a [DrawPrimitive],
    pub items: &'a [StaffItem],
    /// The items of this system.
    pub range: Range<usize>,
    pub xs: &'a [f32],
    /// Left and right end of the staff lines.
    pub edges: (f32, f32),
    pub staff_top: f32,
}

impl Lane<'_> {
    /// Finds the place for a mark that is, or would be, at `index`: over the barline before it, or
    /// at the left edge when the line starts there.
    pub fn locate(&self, index: usize, label: &str) -> DrawnMark {
        let Self { items, range, edges: (left, right), .. } = self;
        let width = box_width(label);
        let barline = (range.start..index).rev().find(|&i| is_barline(&items[i]));
        // A repeat sign that opens the line comes after its clef.
        let opens = |i: usize| {
            items[i] == StaffItem::Barline(BarlineType::RepeatStart)
                && !items[range.start..i].iter().any(|i| is_barline(i) || is_played(i))
        };
        let x = barline.filter(|&i| !opens(i)).map_or(*left, |i| self.xs[i] + 8.0 - width * 0.5);
        let x = x.min(right - width).max(*left);
        let top = ink_top(self.drawn, x - LINE, x + width + LINE).unwrap_or(self.staff_top);
        let bottom = top.min(self.staff_top) - GAP;
        let bar = items[..index].iter().filter(|i| is_barline(i)).count();
        DrawnMark { index, bar, label: label.to_string(), x: x + width * 0.5, y: bottom - BOX_BELOW }
    }

    /// Draws the marks of this system above everything else.
    pub fn draw(&self, out: &mut Vec<DrawPrimitive>, tags: &mut Tags) -> Vec<DrawnMark> {
        let mut marks: Vec<DrawnMark> = Vec::new();
        for index in self.range.clone() {
            let StaffItem::Rehearsal(label) = &self.items[index] else { continue };
            let mut mark = self.locate(index, label);
            let half_width = box_width(label) * 0.5;
            // Long names over short bars go on top of each other.
            for before in &marks {
                let apart = before.x + box_width(&before.label) * 0.5 + GAP <= mark.x - half_width;
                if !apart && (before.y - mark.y).abs() < BOX_HEIGHT + GAP {
                    mark.y = before.y - BOX_HEIGHT - GAP;
                }
            }
            let (x1, x2) = (mark.x - half_width, mark.x + half_width);
            let (top, bottom) = (mark.y - BOX_ABOVE, mark.y + BOX_BELOW);
            let end = LINE * 0.25;
            let from = out.len();
            for (x1, y1, x2, y2) in [
                (x1 - end, top, x2 + end, top),
                (x1 - end, bottom, x2 + end, bottom),
                (x1, top, x1, bottom),
                (x2, top, x2, bottom),
            ] {
                out.push(DrawPrimitive::Line { x1, y1, x2, y2, color: "ink".to_string(), width: LINE });
            }
            out.push(DrawPrimitive::Text {
                x: mark.x,
                y: mark.y,
                text: label.clone(),
                size: TEXT_SIZE,
                color: "ink".to_string(),
                font: FONT.to_string(),
                align: "center".to_string(),
            });
            tags.add(Part::Mark, index, from..out.len());
            marks.push(mark);
        }
        marks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditorCommand, EditorState};
    use crate::layout::{build_layout, Labeled, LayoutScene};
    use crate::selection::Extent;
    use EditorCommand::*;

    /// Bars with a note each and a barline after it, on both staves; the cursor is at the start.
    fn editor(bars: usize) -> EditorState {
        let mut ed = EditorState::new();
        for command in [StaffDown, StaffUp] {
            ed.apply(command);
            ed.apply(JumpStaffEnd);
            for _ in 0..bars {
                ed.apply(InsertNote);
                ed.apply(InsertBarline);
            }
        }
        ed.apply(JumpStaffStart);
        ed
    }

    fn go_to(ed: &mut EditorState, bar: usize) {
        ed.apply(JumpStaffStart);
        (0..bar).for_each(|_| ed.apply(JumpMeasureRight));
        assert_eq!(ed.status().bar_number, bar + 1);
    }

    /// Toggles the marks of these bars.
    fn press(ed: &mut EditorState, bars: &[usize]) {
        for &bar in bars {
            go_to(ed, bar);
            ed.apply(ToggleRehearsalMark);
        }
    }

    fn type_mark(ed: &mut EditorState, bar: usize, text: &str) {
        ed.apply(SetRehearsalMark { bar, text: text.into() });
    }

    fn marks(ed: &EditorState) -> Vec<(usize, String)> {
        of(&ed.score).into_iter().collect()
    }

    fn expect(ed: &EditorState, expected: &[(usize, &str)]) {
        let expected: Vec<_> = expected.iter().map(|(bar, label)| (*bar, label.to_string())).collect();
        assert_eq!(marks(ed), expected);
    }

    #[test]
    fn letters_and_numbers_go_on() {
        let next = |label: &str| parse(label).map(|(series, n)| series.label(n + 1));
        for (label, expected) in [("A", "B"), ("Z", "AA"), ("ZZ", "AAA"), ("c", "d"), ("9", "10"), ("125", "126")] {
            assert_eq!(next(label).as_deref(), Some(expected));
        }
        for label in ["Intro", "AB", "A1", "0", "007", "", "é", "99999999999"] {
            assert_eq!(next(label), None, "{label}");
        }
    }

    #[test]
    fn the_others_count_on_when_one_is_added_or_removed() {
        let mut ed = editor(6);
        press(&mut ed, &[1, 4]);
        expect(&ed, &[(1, "A"), (4, "B")]);
        press(&mut ed, &[3]);
        expect(&ed, &[(1, "A"), (3, "B"), (4, "C")]);
        press(&mut ed, &[0]);
        expect(&ed, &[(0, "A"), (1, "B"), (3, "C"), (4, "D")]);
        press(&mut ed, &[1]);
        assert_eq!(ed.status().notice.as_deref(), Some("Rehearsal mark B removed"));
        expect(&ed, &[(0, "A"), (3, "B"), (4, "C")]);
        for _ in 0..5 {
            ed.apply(Undo);
        }
        expect(&ed, &[]);
    }

    #[test]
    fn typing_a_number_makes_the_series_count_in_numbers() {
        let mut ed = editor(6);
        press(&mut ed, &[1, 2, 4]);
        type_mark(&mut ed, 1, " 1 ");
        expect(&ed, &[(1, "1"), (2, "2"), (4, "3")]);
        // The rest go on from where a typed one leaves off
        type_mark(&mut ed, 2, "10");
        expect(&ed, &[(1, "1"), (2, "10"), (4, "11")]);
        press(&mut ed, &[5]);
        expect(&ed, &[(1, "1"), (2, "10"), (4, "11"), (5, "12")]);
        // Names are not counted, and neither are marks that skip some
        type_mark(&mut ed, 0, "Intro  and\nverse");
        type_mark(&mut ed, 4, "20");
        press(&mut ed, &[3]);
        expect(&ed, &[(0, "Intro and verse"), (1, "1"), (2, "10"), (3, "11"), (4, "20"), (5, "21")]);
        type_mark(&mut ed, 0, "");
        type_mark(&mut ed, 40, "A"); // no such bar
        assert_eq!(marks(&ed).len(), 5);
    }

    #[test]
    fn it_goes_on_the_top_staff_and_leaves_the_cursor_alone() {
        let mut ed = editor(3);
        go_to(&mut ed, 1);
        let top = ed.cursor.item_index;
        ed.apply(StaffDown);
        let cursor = ed.cursor;
        ed.apply(ToggleRehearsalMark);
        assert_eq!(ed.cursor, cursor);
        assert_eq!(ed.score.staves[0].items[top], StaffItem::Rehearsal("A".into()));
        ed.apply(StaffUp);
        // The cursor steps over it, and what is entered goes after it.
        go_to(&mut ed, 1);
        assert_eq!(ed.cursor.item_index, top + 1);
        ed.apply(MoveLeft);
        assert!(ed.on_sign);
        ed.apply(MoveRight);
        ed.apply(InsertNote);
        ed.apply(SetSignature { change: crate::signatures::SignatureChange::Key(2), at_start: false, all_staves: true });
        ed.apply(ToggleLineBreak);
        ed.apply(SetEnding { numbers: vec![1] });
        expect(&ed, &[(1, "A")]);
        assert_eq!(ed.score.staves[0].items[top], StaffItem::LineBreak);
        assert_eq!(ed.score.staves[0].items[top + 1], StaffItem::Rehearsal("A".into()));
    }

    #[test]
    fn on_a_barline_it_is_for_the_bar_after_it() {
        let mut ed = editor(3);
        ed.apply(MoveRight);
        ed.apply(MoveRight);
        assert!(ed.on_sign);
        ed.apply(ToggleRehearsalMark);
        expect(&ed, &[(1, "A")]);
        assert!(ed.on_sign);
        ed.apply(ToggleRehearsalMark);
        expect(&ed, &[]);
    }

    #[test]
    fn marks_follow_their_bars() {
        let mut ed = editor(5);
        press(&mut ed, &[1, 2, 4]);
        // Entering a bar before one, and deleting notes
        go_to(&mut ed, 0);
        ed.apply(InsertBarline);
        expect(&ed, &[(2, "A"), (3, "B"), (5, "C")]);
        go_to(&mut ed, 3);
        ed.apply(DeleteAt);
        expect(&ed, &[(2, "A"), (3, "B"), (5, "C")]);
        // Deleting a barline joins two bars, and the second one's mark has no bar any more
        go_to(&mut ed, 2);
        ed.apply(DeleteBefore);
        expect(&ed, &[(2, "A"), (4, "B")]);
        ed.apply(Undo);
        expect(&ed, &[(2, "A"), (3, "B"), (5, "C")]);
    }

    #[test]
    fn cutting_a_bar_keeps_the_mark_of_the_next_one_and_copies_have_none() {
        let mut ed = editor(4);
        press(&mut ed, &[1]);
        type_mark(&mut ed, 2, "Solo");
        go_to(&mut ed, 1);
        ed.apply(Extend { to: Extent::BarRight });
        ed.apply(Cut);
        expect(&ed, &[(1, "Solo")]);
        go_to(&mut ed, 2);
        ed.apply(Paste);
        expect(&ed, &[(1, "Solo")]);
    }

    #[test]
    fn it_outlives_its_staff_and_is_on_every_part() {
        use crate::score_setup::SetupChange;
        let mut ed = editor(3);
        press(&mut ed, &[0, 2]);
        let parts = [crate::parts::extract(&ed.score, &[1]), crate::parts::extract(&ed.score, &[0, 1])];
        assert!(parts.iter().all(|part| of(part) == of(&ed.score)));
        ed.apply(EditSetup { change: SetupChange::MoveStaff { staff: 0, up: false } });
        assert_eq!(on_staff(&ed.score.staves[0].items).len(), 2);
        assert_eq!(on_staff(&ed.score.staves[1].items).len(), 0);
        ed.apply(EditSetup { change: SetupChange::RemoveStaff(0) });
        expect(&ed, &[(0, "A"), (2, "B")]);
    }

    fn boxed(scene: &LayoutScene, label: &str) -> (f32, f32) {
        let found = scene.primitives.iter().find_map(|p| match p {
            DrawPrimitive::Text { x, y, text, font, .. } if font == FONT && text == label => Some((*x, *y)),
            _ => None,
        });
        found.expect("the mark is drawn")
    }

    #[test]
    fn is_drawn_over_its_barline_and_can_be_edited_there() {
        let mut ed = editor(3);
        press(&mut ed, &[0, 1]);
        let scene = build_layout(&ed);
        let xs = crate::spacing::system_item_xs(&ed.score.staves, crate::layout::first_item_x(&ed.score));
        let items = &ed.score.staves[0].items;
        let barline = items.iter().position(is_barline).unwrap();
        assert_eq!(boxed(&scene, "B").0, xs[0][barline] + 8.0);
        assert_eq!(boxed(&scene, "A").0, ed.score.metadata.margin_left + box_width("A") * 0.5);
        let label = scene.names.iter().find(|n| n.what == Labeled::Rehearsal { bar: 1 }).unwrap();
        assert_eq!((label.text.as_str(), label.y), ("B", boxed(&scene, "B").1));
        assert_eq!(scene.rehearsal_at_cursor.as_ref(), Some(label));

        // Where there is none yet, the field opens where the new one will be.
        go_to(&mut ed, 2);
        let new = build_layout(&ed).rehearsal_at_cursor.unwrap();
        assert_eq!((new.what, new.text.as_str()), (Labeled::Rehearsal { bar: 2 }, ""));
        assert_eq!(ed.status().next_rehearsal, "C");
        ed.apply(ToggleRehearsalMark);
        let there = build_layout(&ed).rehearsal_at_cursor.unwrap();
        assert_eq!((there.x, there.y), (new.x, new.y));
    }
}
