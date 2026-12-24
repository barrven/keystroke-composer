//! Selecting several items at once, on one or more staves, and cutting, copying and pasting them.
//!
//! Staves have their own item streams, so a place on one staff is matched on another by bar and
//! beat. Pasting inserts: it never replaces what stands after the cursor.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::beaming::item_ticks;
use crate::editor::{Cursor, EditorCommand, EditorState, MAX_CURSOR_POS, MIN_CURSOR_POS};
use crate::hairpins::{self, before_starts, is_hairpin_mark, item_before, skip_marks, takes_no_place};
use crate::layout::{first_item_x, first_staff_top, item_span, STAFF_LINE_SPACING, STEP_Y};
use crate::lyrics::StaffRows;
use crate::model::{active_clef_at, ClefType, Duration, DurationBase, Score, Staff, StaffItem};
use crate::signatures::{last_key, last_time, markings_end, transposed_key};
use crate::spacing::system_item_xs;

/// Where to move the end of the selection that has the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Extent {
    Left,
    Right,
    BarLeft,
    BarRight,
    StaffStart,
    StaffEnd,
    StaffUp,
    StaffDown,
}

/// What is selected. Any edit that adds or removes items ends the selection, so its indices are
/// always up to date.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    /// The end that stays put while the cursor moves the other one.
    anchor: Cursor,
    /// Neighbouring staves with the items selected on each, which can be none.
    ranges: Vec<(usize, Range<usize>)>,
}

impl Selection {
    pub fn is_empty(&self) -> bool {
        self.ranges.iter().all(|(_, range)| range.is_empty())
    }

    /// Selected items of a staff.
    pub fn on_staff(&self, staff: usize) -> Option<Range<usize>> {
        let found = self.ranges.iter().find(|(s, range)| *s == staff && !range.is_empty());
        found.map(|(_, range)| range.clone())
    }
}

/// What was copied from one staff.
#[derive(Debug, Clone, PartialEq)]
struct ClipStaff {
    /// The clef in effect where the items start, to keep their pitch under another one.
    clef: ClefType,
    items: Vec<StaffItem>,
}

/// The copied items. They outlive the score they came from, to be pasted into another.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    first_staff: usize,
    staves: Vec<ClipStaff>,
}

impl EditorState {
    /// Handles the commands that make or use a selection. Returns whether `cmd` was one of them;
    /// most others end the selection.
    pub(crate) fn apply_to_selection(&mut self, cmd: &EditorCommand) -> bool {
        if self.changes_selected_notes(cmd) {
            self.change_selected_notes(cmd);
            return true;
        }
        let selection = self.selection.take();
        match *cmd {
            EditorCommand::Extend { to } => {
                let anchor = selection.map_or(self.cursor, |s| s.anchor);
                extend(&self.score, &mut self.cursor, to);
                self.select_from(anchor);
            }
            EditorCommand::SelectAll => self.select_all(),
            EditorCommand::ClearSelection => {}
            EditorCommand::PointAt { x, y, extend } => {
                let (x, y) = (x as f32, y as f32);
                let before = self.cursor;
                let xs = item_xs(&self.score);
                self.cursor = cursor_at(&self.score, &xs, x, y);
                if extend {
                    let anchor = selection.map_or(before, |s| s.anchor);
                    let items = &self.score.staves[self.cursor.staff_index].items;
                    let anchor_x = xs[anchor.staff_index][anchor.item_index];
                    let at = self.cursor.item_index;
                    // Forward, the item pointed at is selected too.
                    if at < items.len() && xs[self.cursor.staff_index][at] >= anchor_x {
                        self.cursor.item_index = skip_marks(items, at + 1);
                    }
                    self.cursor.pos = before.pos;
                    self.select_from(anchor);
                }
            }
            EditorCommand::SelectArea { x1, y1, x2, y2 } => {
                self.select_area((x1 as f32, y1 as f32), (x2 as f32, y2 as f32));
            }
            EditorCommand::Copy => {
                self.selection = selection;
                self.copy();
            }
            EditorCommand::Cut => {
                self.selection = selection;
                if self.copy() {
                    self.delete_selection();
                }
            }
            EditorCommand::DeleteBefore | EditorCommand::DeleteAt
                if selection.as_ref().is_some_and(|s| !s.is_empty()) =>
            {
                self.selection = selection;
                self.delete_selection();
            }
            EditorCommand::Paste => {
                self.selection = selection;
                self.paste();
            }
            EditorCommand::Transpose { .. } => {
                self.selection = selection;
                self.notice = Some("Select the notes to transpose first".into());
            }
            _ => {
                if keeps_selection(cmd) {
                    self.selection = selection;
                }
                return false;
            }
        }
        true
    }

    fn select_from(&mut self, anchor: Cursor) {
        let ranges = ranges_between(&self.score, anchor, self.cursor);
        self.selection = Some(Selection { anchor, ranges });
    }

    fn select_all(&mut self) {
        let staves = self.score.staves.iter().enumerate();
        let ranges: Vec<_> = staves.map(|(i, s)| (i, opening_end(&s.items)..s.items.len())).collect();
        let staff = self.cursor.staff_index;
        let items = &self.score.staves[staff].items;
        self.cursor.item_index = items.len();
        let anchor = Cursor { item_index: skip_marks(items, ranges[staff].1.start), ..self.cursor };
        self.selection = Some(Selection { anchor, ranges });
    }

    /// Selects what a rectangle touches, from where the drag began to where it is now.
    fn select_area(&mut self, from: (f32, f32), to: (f32, f32)) {
        let xs = item_xs(&self.score);
        let (first, last) = (staff_at(&self.score, from.1), staff_at(&self.score, to.1));
        let (left, right) = (from.0.min(to.0), from.0.max(to.0));
        let touched = |staff: usize| {
            let items = &self.score.staves[staff].items;
            let spans = || items.iter().zip(&xs[staff]).map(|(item, x)| item_span(Some(item), *x));
            let first = |test: &dyn Fn((f32, f32)) -> bool| {
                let mut found = spans().enumerate().filter(|(i, s)| !takes_no_place(&items[*i]) && test(*s));
                found.next().map_or(items.len(), |(i, _)| i)
            };
            let start = first(&|s| s.1 >= left).max(skip_marks(items, opening_end(items)));
            start..first(&|s| s.0 > right).max(start)
        };
        let ranges: Vec<_> = (first.min(last)..=first.max(last)).map(|s| (s, with_wedges(&self.score.staves[s].items, touched(s)))).collect();
        let (a, b) = (touched(first), touched(last));
        let (anchor, cursor) = if to.0 < from.0 { (a.end, b.start) } else { (a.start, b.end) };
        let anchor = Cursor { staff_index: first, item_index: anchor, pos: self.cursor.pos };
        self.cursor.staff_index = last;
        self.cursor.item_index = cursor;
        self.selection = Some(Selection { anchor, ranges });
    }

    /// Returns whether there was something to copy.
    fn copy(&mut self) -> bool {
        let Some(selection) = self.selection.as_ref().filter(|s| !s.is_empty()) else {
            self.notice = Some("Nothing is selected. Drag over notes, or hold Shift and press the arrow keys".into());
            return false;
        };
        let copied = |(staff, range): &(usize, Range<usize>)| {
            let staff = &self.score.staves[*staff];
            // Half a wedge would go on over whatever follows it.
            let (whole, _) = hairpins::marks_in(&staff.items, range);
            let copied = |i: &usize| !is_hairpin_mark(&staff.items[*i]) || whole.contains(i);
            ClipStaff {
                clef: active_clef_at(staff, range.start),
                items: range.clone().filter(copied).map(|i| staff.items[i].clone()).collect(),
            }
        };
        self.clipboard = Some(Clip {
            first_staff: selection.ranges[0].0,
            staves: selection.ranges.iter().map(copied).collect(),
        });
        true
    }

    fn delete_selection(&mut self) {
        let Some(selection) = self.selection.take() else { return };
        self.push_undo();
        remove(&mut self.score, &mut self.cursor, &selection);
        self.dirty = true;
    }

    /// Pastes in place of the selection, or at the cursor.
    fn paste(&mut self) {
        let selection = self.selection.take();
        let Some(clip) = &self.clipboard else {
            self.notice = Some("Nothing to paste yet. Select notes and press Ctrl+C or Ctrl+X".into());
            self.selection = selection;
            return;
        };
        if clip.staves.len() > self.score.staves.len() {
            self.notice = Some(format!("Not pasted: the copied notes need {} staves", clip.staves.len()));
            self.selection = selection;
            return;
        }
        let (mut score, mut cursor) = (self.score.clone(), self.cursor);
        if let Some(selection) = &selection {
            remove(&mut score, &mut cursor, selection);
        }
        let filled = paste(&mut score, &mut cursor, clip);
        if !filled.is_empty() {
            self.notice = Some(format!("Added rests on {} up to this place", filled.join(", ")));
        }
        self.push_undo();
        self.score = score;
        self.cursor = cursor;
        self.dirty = true;
    }
}

/// Choosing an instrument, or what to enter next, leaves the selection alone. Most of these
/// change the selected notes instead when there are any.
fn keeps_selection(cmd: &EditorCommand) -> bool {
    matches!(
        cmd,
        EditorCommand::SetDurationBase { .. }
            | EditorCommand::ToggleShortest
            | EditorCommand::ToggleGrace
            | EditorCommand::ToggleDot
            | EditorCommand::ToggleDoubleDot
            | EditorCommand::ToggleTriplet
            | EditorCommand::ToggleAccidental { .. }
            | EditorCommand::CycleDoubleAccidental
            | EditorCommand::ToggleTie
            | EditorCommand::ToggleSlur
            | EditorCommand::ToggleStaccato
            | EditorCommand::ToggleAccent
            | EditorCommand::ToggleTenuto
            | EditorCommand::SetInstrument { .. }
    )
}

/// Items `range.start..range.end` with the marks of the wedges that go with them.
fn with_wedges(items: &[StaffItem], range: Range<usize>) -> Range<usize> {
    before_starts(items, range.start)..before_starts(items, range.end)
}

fn is_barline(item: &StaffItem) -> bool {
    matches!(item, StaffItem::Barline(_))
}

/// Markings that belong to the bar or the staff rather than to the note after them.
fn is_sign(item: &StaffItem) -> bool {
    matches!(
        item,
        StaffItem::Clef(_)
            | StaffItem::KeySignature(_)
            | StaffItem::TimeSignature { .. }
            | StaffItem::Tempo(_)
            | StaffItem::Ending(_)
            | StaffItem::Flow(_)
    )
}

/// Where the cursor goes at the start of a staff.
pub(crate) fn music_start(items: &[StaffItem]) -> usize {
    skip_marks(items, opening_end(items))
}

/// Where the music of a staff starts: after its first clef, key and time signature. Those are
/// never selected, because everything after them depends on them.
pub(crate) fn opening_end(items: &[StaffItem]) -> usize {
    let is_signature = |i: &StaffItem| {
        matches!(i, StaffItem::Clef(_) | StaffItem::KeySignature(_) | StaffItem::TimeSignature { .. })
    };
    let markings = &items[..markings_end(items, 0)];
    markings.iter().rposition(is_signature).map_or(0, |i| i + 1)
}

/// A place in the music that can be looked up on every staff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    bar: usize,
    /// Musical time since the start of the bar.
    tick: u32,
    /// Before the signatures that stand there, not after them.
    before_signs: bool,
}

impl Place {
    fn of(items: &[StaffItem], at: usize) -> Self {
        let bar_start = items[..at].iter().rposition(is_barline).map_or(0, |i| i + 1);
        Self {
            bar: items[..at].iter().filter(|i| is_barline(i)).count(),
            tick: items[bar_start..at].iter().map(item_ticks).sum(),
            before_signs: items.get(at).is_some_and(is_sign),
        }
    }

    /// The first item that starts here or later; the end of the staff when it is too short.
    fn find(self, items: &[StaffItem]) -> usize {
        let Some(mut at) = bar_start(items, self.bar) else {
            return items.len();
        };
        let mut tick = 0;
        while at < items.len() && tick < self.tick && !is_barline(&items[at]) {
            tick += item_ticks(&items[at]);
            at += 1;
        }
        if !self.before_signs {
            at += items[at..].iter().take_while(|i| is_sign(i) || takes_no_place(i)).count();
        }
        skip_marks(items, at)
    }
}

fn bar_start(items: &[StaffItem], bar: usize) -> Option<usize> {
    match bar {
        0 => Some(0),
        _ => (0..items.len()).filter(|&i| is_barline(&items[i])).nth(bar - 1).map(|i| i + 1),
    }
}

/// Moves the cursor for a growing or shrinking selection. Bars are taken with the barline that
/// closes them, in both directions.
fn extend(score: &Score, cursor: &mut Cursor, to: Extent) {
    let items = &score.staves[cursor.staff_index].items;
    let at = cursor.item_index;
    let opening = opening_end(items);
    let staff = match to {
        Extent::StaffUp => cursor.staff_index.checked_sub(1),
        Extent::StaffDown => Some(cursor.staff_index + 1).filter(|&s| s < score.staves.len()),
        _ => None,
    };
    if let Some(staff) = staff {
        cursor.staff_index = staff;
        cursor.item_index = Place::of(items, at).find(&score.staves[staff].items);
        return;
    }
    cursor.item_index = match to {
        Extent::Left => item_before(items, at).unwrap_or(0).max(opening.min(at)),
        Extent::Right => skip_marks(items, at) + 1,
        Extent::BarLeft => {
            let before = &items[..item_before(items, at).unwrap_or(0)];
            before.iter().rposition(is_barline).map_or(opening.min(at), |i| i + 1)
        }
        Extent::BarRight => {
            items[at..].iter().position(is_barline).map_or(items.len(), |i| at + i + 1)
        }
        Extent::StaffStart => opening.min(at),
        Extent::StaffEnd => items.len(),
        Extent::StaffUp | Extent::StaffDown => at,
    };
    cursor.item_index = skip_marks(items, cursor.item_index);
}

fn ranges_between(score: &Score, a: Cursor, b: Cursor) -> Vec<(usize, Range<usize>)> {
    let first = a.staff_index.min(b.staff_index);
    let last = a.staff_index.max(b.staff_index);
    let on_staff = |end: Cursor, staff: usize| {
        if end.staff_index == staff {
            return end.item_index;
        }
        let place = Place::of(&score.staves[end.staff_index].items, end.item_index);
        place.find(&score.staves[staff].items)
    };
    (first..=last)
        .map(|staff| {
            let opening = opening_end(&score.staves[staff].items);
            let (a, b) = (on_staff(a, staff).max(opening), on_staff(b, staff).max(opening));
            (staff, with_wedges(&score.staves[staff].items, a.min(b)..a.max(b)))
        })
        .collect()
}

fn item_xs(score: &Score) -> Vec<Vec<f32>> {
    system_item_xs(&score.staves, first_item_x(score))
}

/// The staff nearest to a height on the page.
fn staff_at(score: &Score, y: f32) -> usize {
    let tops = StaffRows::new(&score.staves).tops;
    let distance = |top: &f32| {
        let top = first_staff_top(score) + top;
        (top - y).max(y - top - 4.0 * STAFF_LINE_SPACING).max(0.0)
    };
    let nearest = tops.iter().enumerate().min_by(|a, b| distance(a.1).total_cmp(&distance(b.1)));
    nearest.map_or(0, |(i, _)| i)
}

/// The item, line or space nearest to a point on the page.
fn cursor_at(score: &Score, xs: &[Vec<f32>], x: f32, y: f32) -> Cursor {
    let staff_index = staff_at(score, y);
    let items = &score.staves[staff_index].items;
    let distance = |i: usize| {
        let (left, right) = item_span(items.get(i), xs[staff_index][i]);
        ((left + right) * 0.5 - x).abs()
    };
    let places = (0..=items.len()).filter(|&i| !items.get(i).is_some_and(takes_no_place));
    let nearest = places.min_by(|&a, &b| distance(a).total_cmp(&distance(b)));
    let top = first_staff_top(score) + StaffRows::new(&score.staves).tops[staff_index];
    let pos = ((top + 2.0 * STAFF_LINE_SPACING - y) / STEP_Y).round() as i32;
    Cursor {
        staff_index,
        item_index: nearest.unwrap_or(0),
        pos: pos.clamp(MIN_CURSOR_POS, MAX_CURSOR_POS),
    }
}

/// Takes the selected items out and puts the cursor where they were.
fn remove(score: &mut Score, cursor: &mut Cursor, selection: &Selection) {
    for (index, range) in &selection.ranges {
        let staff = &mut score.staves[*index];
        let old = active_clef_at(staff, range.end);
        // What is left of a wedge keeps its mark.
        let (_, partial) = hairpins::marks_in(&staff.items, range);
        let kept: Vec<_> = partial.iter().map(|&i| staff.items[i].clone()).collect();
        let mut start = range.start + kept.len();
        staff.items.splice(range.clone(), kept);
        let new = active_clef_at(staff, range.start);
        keep_pitch(&mut staff.items[range.start..], old, new);
        hairpins::remove_empty(&mut staff.items, &mut start);
        if *index == cursor.staff_index {
            cursor.item_index = skip_marks(&staff.items, start);
        }
    }
}

/// Moves notes, up to the next clef, to where `new` gives them the pitch they had under `old`.
fn keep_pitch(items: &mut [StaffItem], old: ClefType, new: ClefType) {
    let shift = old.center_diatonic_step() - new.center_diatonic_step();
    for item in items {
        match item {
            StaffItem::Clef(_) => break,
            StaffItem::Note(note) => note.pos += shift,
            StaffItem::Chord(notes) => notes.iter_mut().for_each(|n| n.pos += shift),
            _ => {}
        }
    }
}

/// Inserts the copied items and leaves the cursor after them. They go back to the staves they
/// came from when the cursor is on one of those, and otherwise to the cursor's staff and the ones
/// below it. Returns the names of staves that had to be filled up with rests first.
fn paste(score: &mut Score, cursor: &mut Cursor, clip: &Clip) -> Vec<String> {
    let count = clip.staves.len();
    let own = clip.first_staff..clip.first_staff + count;
    let top = if own.contains(&cursor.staff_index) && own.end <= score.staves.len() {
        own.start
    } else {
        cursor.staff_index.min(score.staves.len() - count)
    };

    let reference = score.staves[cursor.staff_index].clone();
    let at = skip_marks(&reference.items, cursor.item_index.max(opening_end(&reference.items)));
    cursor.item_index = at;
    let place = Place::of(&reference.items, at);
    let mut filled = Vec::new();
    let mut ends = Vec::new();
    for (index, copied) in (top..).zip(&clip.staves).filter(|(_, c)| !c.items.is_empty()) {
        let staff = &mut score.staves[index];
        let at = if index == cursor.staff_index {
            at
        } else {
            if fill_up(staff, &reference, at) {
                filled.push(staff.name.clone());
            }
            skip_marks(&staff.items, place.find(&staff.items).max(opening_end(&staff.items)))
        };
        ends.push((index, insert(staff, at, copied)));
    }
    let end = ends.iter().find(|(index, _)| *index == cursor.staff_index).or(ends.first());
    if let Some(&(index, end)) = end {
        cursor.staff_index = index;
        cursor.item_index = end;
    }
    filled
}

/// Inserts items without changing how they or the notes after them sound. Signatures that only
/// repeat what is in effect are left out. Returns the index after the last one.
fn insert(staff: &mut Staff, at: usize, copied: &ClipStaff) -> usize {
    let before = &staff.items[..at];
    let (mut key, mut time) = (last_key(before), last_time(before));
    let old_clef = active_clef_at(staff, at);
    let mut clef = old_clef;

    let mut items = copied.items.clone();
    keep_pitch(&mut items, copied.clef, old_clef);
    items.retain(|item| match *item {
        StaffItem::Clef(new) => std::mem::replace(&mut clef, new) != new,
        StaffItem::KeySignature(new) => key.replace(new) != Some(new),
        StaffItem::TimeSignature { numerator, denominator } => {
            time.replace((numerator, denominator)) != Some((numerator, denominator))
        }
        _ => true,
    });
    keep_pitch(&mut staff.items[at..], old_clef, clef);
    let end = at + items.len();
    staff.items.splice(at..at, items);
    end
}

/// Extends a staff that ends before `at` on `reference` with rests, barlines and signatures, so
/// that both reach the same place. Returns whether it was too short.
fn fill_up(staff: &mut Staff, reference: &Staff, at: usize) -> bool {
    let end = Place::of(&staff.items, staff.items.len());
    let Some(start) = bar_start(&reference.items, end.bar).filter(|&start| start < at) else {
        return false;
    };
    let length = staff.items.len();
    let mut there = end.tick;
    let mut wanted = 0;
    let mut first_bar = true;
    for item in &reference.items[start..at] {
        match *item {
            StaffItem::Barline(_) => {
                staff.items.extend(rests(wanted.max(there) - there));
                staff.items.push(item.clone());
                (there, wanted, first_bar) = (0, 0, false);
            }
            StaffItem::KeySignature(fifths) if !first_bar => {
                let fifths = transposed_key(fifths, reference.transposition, staff.transposition);
                if last_key(&staff.items) != Some(fifths) {
                    staff.items.push(StaffItem::KeySignature(fifths));
                }
            }
            StaffItem::TimeSignature { numerator, denominator } if !first_bar => {
                if last_time(&staff.items) != Some((numerator, denominator)) {
                    staff.items.push(item.clone());
                }
            }
            _ => wanted += item_ticks(item),
        }
    }
    staff.items.extend(rests(wanted.max(there) - there));
    staff.items.len() > length
}

/// Rests that last `ticks` together, longest first.
fn rests(mut ticks: u32) -> Vec<StaffItem> {
    use DurationBase::*;
    let mut lengths = Vec::new();
    for base in [Whole, Half, Quarter, Eighth, Sixteenth, ThirtySecond, SixtyFourth] {
        for (dots, triplet) in [(0, false), (1, false), (0, true)] {
            let rest = StaffItem::Rest(Duration { base, dots, triplet });
            lengths.push((item_ticks(&rest), rest));
        }
    }
    lengths.sort_by_key(|(length, _)| std::cmp::Reverse(*length));
    let mut out = Vec::new();
    for (length, rest) in lengths {
        while ticks >= length {
            ticks -= length;
            out.push(rest.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BarlineType, DynamicMarking, NoteEvent};
    use DurationBase::{Half, Quarter, Whole};

    const BAR: StaffItem = StaffItem::Barline(BarlineType::Single);

    fn note(pos: i32, base: DurationBase) -> StaffItem {
        let duration = Duration { base, ..Duration::default() };
        StaffItem::Note(NoteEvent { pos, duration, ..NoteEvent::default() })
    }

    fn rest(base: DurationBase) -> StaffItem {
        StaffItem::Rest(Duration { base, ..Duration::default() })
    }

    /// The starter score with `items` after the signatures of its staves; the cursor is on the
    /// first of them.
    fn editor(treble: Vec<StaffItem>, bass: Vec<StaffItem>) -> EditorState {
        let mut score = Score::new_starter();
        score.staves[0].items.extend(treble);
        score.staves[1].items.extend(bass);
        let mut ed = EditorState::new();
        ed.load_score(score, None);
        assert_eq!(ed.cursor.item_index, music_start(&ed.score.staves[0].items));
        ed
    }

    /// Two bars: quarters 0 to 3 and a whole 4 over a half 10, a half 11 and a whole 12.
    fn two_bars() -> EditorState {
        let mut treble: Vec<_> = (0..4).map(|p| note(p, Quarter)).collect();
        treble.extend([BAR, note(4, Whole)]);
        editor(treble, vec![note(10, Half), note(11, Half), BAR, note(12, Whole)])
    }

    fn music(ed: &EditorState, staff: usize) -> &[StaffItem] {
        &ed.score.staves[staff].items[3..]
    }

    fn run(ed: &mut EditorState, cmds: &[EditorCommand]) {
        cmds.iter().for_each(|c| ed.apply(c.clone()));
    }

    fn grow(ed: &mut EditorState, to: &[Extent]) {
        to.iter().for_each(|&to| ed.apply(EditorCommand::Extend { to }));
    }

    #[test]
    fn copies_and_pastes_on_one_staff() {
        let mut ed = two_bars();
        grow(&mut ed, &[Extent::Right, Extent::Right]);
        assert!(ed.status().has_selection);
        run(&mut ed, &[EditorCommand::Copy, EditorCommand::MoveRight, EditorCommand::MoveRight]);
        assert!(!ed.status().has_selection);
        run(&mut ed, &[EditorCommand::Paste]);
        let expected = [0, 1, 2, 3, 0, 1].map(|p| note(p, Quarter));
        assert_eq!(music(&ed, 0)[..6], expected);
        assert_eq!(ed.cursor.item_index, 3 + 6);
        // Pasting again goes on after it, and each paste is one undo step.
        run(&mut ed, &[EditorCommand::Paste, EditorCommand::Undo, EditorCommand::Undo]);
        assert_eq!(music(&ed, 0), music(&two_bars(), 0));
        assert_eq!(music(&ed, 1), music(&two_bars(), 1));
    }

    #[test]
    fn cut_and_paste_in_place_restores_the_score() {
        let mut ed = two_bars();
        let original = ed.score.clone();
        // From beat 3 of the first bar to the end of the bar, on both staves.
        run(&mut ed, &[EditorCommand::MoveRight, EditorCommand::MoveRight]);
        grow(&mut ed, &[Extent::BarRight, Extent::StaffDown]);
        run(&mut ed, &[EditorCommand::Cut]);
        assert_eq!(music(&ed, 0), [note(0, Quarter), note(1, Quarter), note(4, Whole)]);
        assert_eq!(music(&ed, 1), [note(10, Half), note(12, Whole)]);
        run(&mut ed, &[EditorCommand::Paste]);
        assert_eq!(ed.score, original);
        run(&mut ed, &[EditorCommand::Undo, EditorCommand::Undo]);
        assert_eq!(ed.score, original);
    }

    #[test]
    fn delete_and_paste_take_the_place_of_the_selection() {
        for key in [EditorCommand::DeleteBefore, EditorCommand::DeleteAt] {
            let mut ed = two_bars();
            grow(&mut ed, &[Extent::BarRight]);
            run(&mut ed, &[key]);
            assert_eq!(music(&ed, 0), [note(4, Whole)]);
            assert_eq!(ed.cursor.item_index, 3);
        }
        let mut ed = two_bars();
        grow(&mut ed, &[Extent::Right]);
        run(&mut ed, &[EditorCommand::Copy, EditorCommand::MoveRight]);
        grow(&mut ed, &[Extent::Right]);
        run(&mut ed, &[EditorCommand::Paste]);
        let expected = [0, 1, 0, 3].map(|p| note(p, Quarter));
        assert_eq!(music(&ed, 0)[..4], expected);
    }

    #[test]
    fn a_selection_can_shrink_back_and_turn_around() {
        let mut ed = two_bars();
        run(&mut ed, &[EditorCommand::MoveRight, EditorCommand::MoveRight]);
        grow(&mut ed, &[Extent::Right, Extent::Left]);
        assert!(!ed.status().has_selection);
        grow(&mut ed, &[Extent::Left]);
        assert_eq!(ed.selection.as_ref().unwrap().on_staff(0), Some(4..5));
        // The signatures at the start are left out.
        grow(&mut ed, &[Extent::Left, Extent::Left, Extent::Left]);
        assert_eq!(ed.selection.as_ref().unwrap().on_staff(0), Some(3..5));
        run(&mut ed, &[EditorCommand::SelectAll, EditorCommand::DeleteAt]);
        assert_eq!(ed.score, Score::new_starter());
    }

    #[test]
    fn nothing_to_copy_or_paste_is_not_an_edit() {
        let mut ed = two_bars();
        for cmd in [EditorCommand::Copy, EditorCommand::Cut, EditorCommand::Paste] {
            run(&mut ed, &[cmd]);
            assert!(ed.status().notice.is_some());
        }
        assert!(!ed.dirty && !ed.status().can_undo);
    }

    #[test]
    fn pitches_survive_another_clef() {
        let mut ed = two_bars();
        grow(&mut ed, &[Extent::Right]);
        run(&mut ed, &[EditorCommand::Copy, EditorCommand::StaffDown, EditorCommand::Paste]);
        // B4 is 12 steps over the D3 in the middle of the bass staff.
        let inserted = ed.cursor.item_index - 1;
        assert_eq!(ed.score.staves[1].items[inserted], note(12, Quarter));

        // Taking a clef change out, or putting it back, leaves the notes after it at their pitch.
        let clef = StaffItem::Clef(ClefType::Bass);
        let mut ed = editor(vec![note(0, Quarter), clef.clone(), note(0, Quarter), note(1, Quarter)], vec![]);
        let original = ed.score.clone();
        run(&mut ed, &[EditorCommand::MoveRight]);
        grow(&mut ed, &[Extent::Right, Extent::Right]);
        run(&mut ed, &[EditorCommand::Cut]);
        assert_eq!(music(&ed, 0), [note(0, Quarter), note(-11, Quarter)]);
        run(&mut ed, &[EditorCommand::Paste]);
        assert_eq!(ed.score, original);
        // Once more under the same clef, it is not repeated.
        run(&mut ed, &[EditorCommand::Paste]);
        let expected = [note(0, Quarter), clef, note(0, Quarter), note(0, Quarter), note(1, Quarter)];
        assert_eq!(music(&ed, 0), expected);
    }

    #[test]
    fn a_staff_that_is_too_short_is_filled_with_rests() {
        let mut ed = two_bars();
        grow(&mut ed, &[Extent::BarRight, Extent::StaffDown]);
        run(&mut ed, &[EditorCommand::Copy, EditorCommand::StaffUp]);
        ed.score.staves[1].items.truncate(4); // only the first half note is left
        ed.score.staves[0].items.push(BAR);
        ed.cursor.item_index = ed.score.staves[0].items.len();
        run(&mut ed, &[EditorCommand::Paste]);
        assert!(ed.status().notice.unwrap().contains("Bass"));
        let expected =
            [note(10, Half), rest(Half), BAR, rest(Whole), BAR, note(10, Half), note(11, Half), BAR];
        assert_eq!(music(&ed, 1), expected);
    }

    #[test]
    fn dynamics_go_with_their_note_on_every_staff() {
        let forte = StaffItem::Dynamic(DynamicMarking::F);
        let bass = vec![note(10, Half), forte.clone(), note(11, Half)];
        let mut ed = editor((0..4).map(|p| note(p, Quarter)).collect(), bass);
        grow(&mut ed, &[Extent::Right, Extent::Right, Extent::StaffDown]);
        run(&mut ed, &[EditorCommand::Cut]);
        assert_eq!(music(&ed, 1), [forte, note(11, Half)]);
    }

    #[test]
    fn wedges_go_with_their_notes() {
        let start = StaffItem::Dynamic(DynamicMarking::CrescendoStart);
        let end = StaffItem::Dynamic(DynamicMarking::CrescendoEnd);
        let n = |p| note(p, Quarter);
        let wedge = vec![start.clone(), n(0), n(1), n(2), end.clone(), n(3)];
        let fresh = || {
            let mut ed = editor(wedge.clone(), vec![]);
            assert_eq!(ed.cursor.item_index, 4); // on the first note
            ed.apply(EditorCommand::MoveLeft);
            ed.apply(EditorCommand::MoveRight);
            ed
        };

        // All of it is copied with both marks, and cut without leaving any.
        let mut ed = fresh();
        grow(&mut ed, &[Extent::Right, Extent::Right, Extent::Right]);
        run(&mut ed, &[EditorCommand::Cut]);
        assert_eq!(music(&ed, 0), [n(3)]);
        run(&mut ed, &[EditorCommand::JumpStaffEnd, EditorCommand::Paste]);
        assert_eq!(music(&ed, 0), [n(3), start.clone(), n(0), n(1), n(2), end.clone()]);

        // Part of it is copied without marks, and the wedge stays over the other notes.
        let mut ed = fresh();
        grow(&mut ed, &[Extent::Right, Extent::Right]);
        run(&mut ed, &[EditorCommand::Cut]);
        assert_eq!(music(&ed, 0), [start.clone(), n(2), end.clone(), n(3)]);
        run(&mut ed, &[EditorCommand::Paste]);
        assert_eq!(music(&ed, 0), wedge);
        let mut ed = fresh();
        run(&mut ed, &[EditorCommand::JumpStaffEnd]);
        grow(&mut ed, &[Extent::Left, Extent::Left]);
        run(&mut ed, &[EditorCommand::Cut]);
        assert_eq!(music(&ed, 0), [start, n(0), n(1), end]);
        run(&mut ed, &[EditorCommand::Undo]);
        assert_eq!(music(&ed, 0), wedge);
    }

    #[test]
    fn a_drag_selects_what_it_touches() {
        let mut ed = two_bars();
        let xs = item_xs(&ed.score);
        let top = first_staff_top(&ed.score) as i32;
        let bass = top + StaffRows::new(&ed.score.staves).tops[1] as i32;
        let head = |staff: usize, item: usize| {
            let (left, right) = item_span(ed.score.staves[staff].items.get(3 + item), xs[staff][3 + item]);
            ((left + right) * 0.5) as i32
        };
        let (second, third, barline) = (head(0, 1), head(0, 2), head(0, 4));
        let drag = |x1, y1, x2, y2| EditorCommand::SelectArea { x1, y1, x2, y2 };
        let picked = |ed: &EditorState, staff| ed.selection.as_ref().unwrap().on_staff(staff);

        // Either way, also when starting in the middle of a note.
        run(&mut ed, &[drag(second, top, third, top)]);
        assert_eq!((picked(&ed, 0), picked(&ed, 1)), (Some(4..6), None));
        assert_eq!(ed.cursor.item_index, 6);
        run(&mut ed, &[drag(third, top, second, top)]);
        assert_eq!((picked(&ed, 0), ed.cursor.item_index), (Some(4..6), 4));
        grow(&mut ed, &[Extent::Left]);
        assert_eq!(picked(&ed, 0), Some(3..6));
        // Over both staves, from the very left
        run(&mut ed, &[drag(0, top, barline, bass)]);
        assert_eq!((picked(&ed, 0), picked(&ed, 1)), (Some(3..8), Some(3..6)));

        // A click goes to the note and the line, and Shift+click selects up to it.
        run(&mut ed, &[EditorCommand::PointAt { x: second + 3, y: top + 12, extend: false }]);
        assert_eq!(ed.cursor, Cursor { staff_index: 0, item_index: 4, pos: 2 });
        assert!(!ed.status().has_selection);
        run(&mut ed, &[EditorCommand::PointAt { x: third, y: top, extend: true }]);
        assert_eq!(picked(&ed, 0), Some(4..6));
        run(&mut ed, &[EditorCommand::PointAt { x: 9999, y: 9999, extend: false }]);
        assert_eq!((ed.cursor.staff_index, ed.cursor.item_index), (1, ed.score.staves[1].items.len()));
    }
}
