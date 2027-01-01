//! Going up and down inside a selected note or chord, to add a note to it, or to pick one of its
//! notes and move it or delete it on its own. The chord stays selected as a whole, and with
//! `Selection::stepping` the cursor's line or space counts: the note there is the picked one, and
//! where there is none, a ghost note shows what Ctrl+Enter would add.

use std::ops::Range;

use crate::caret;
use crate::editor::{Cursor, EditorState, MAX_CURSOR_POS, MIN_CURSOR_POS};
use crate::hairpins::{is_played, skip_marks};
use crate::layout::{head_center, NOTEHEAD_HALF_WIDTH};
use crate::model::StaffItem;
use crate::page_view::MusicLine;
use crate::selected_notes::{notes_mut, transpose, Interval};
use crate::selection::Selection;

/// Notes above each other that a picked note may have to jump over
const MAX_JUMP: i32 = 24;

impl EditorState {
    /// Staff and item of the note or chord that is selected, when nothing else is.
    pub(crate) fn selected_note(&self) -> Option<(usize, usize)> {
        let (staff, range) = self.selection.as_ref()?.only_range()?;
        let items = &self.score.staves[staff].items;
        let mut placed = range.filter(|&i| is_played(&items[i]) || caret::is_sign(&items[i]));
        let (item, None) = (placed.next()?, placed.next()) else { return None };
        (staff == self.cursor.staff_index && !items[item].notes().is_empty()).then_some((staff, item))
    }

    /// Staff, item and, when there is one at the cursor's line or space, the number of the note.
    fn stepped_to(&self) -> Option<(usize, usize, Option<usize>)> {
        self.selection.as_ref().filter(|s| s.stepping)?;
        let (staff, item) = self.selected_note()?;
        let notes = self.score.staves[staff].items[item].notes();
        Some((staff, item, notes.iter().position(|n| n.pos == self.cursor.pos)))
    }

    /// Staff, item and number of the picked note.
    pub(crate) fn picked_note(&self) -> Option<(usize, usize, usize)> {
        let (staff, item, head) = self.stepped_to()?;
        Some((staff, item, head?))
    }

    /// Item that Ctrl+Enter would add a note to at the cursor's line or space.
    pub(crate) fn ghost_in_chord(&self) -> Option<usize> {
        self.stepped_to().filter(|(_, _, head)| head.is_none()).map(|(_, item, _)| item)
    }

    /// Up and Down in a selected note or chord go through the lines and spaces, starting at the
    /// bottom or the top note of a chord. Returns whether a note or chord is selected.
    pub(crate) fn step_in_chord(&mut self, up: bool) -> bool {
        let Some((staff, item)) = self.selected_note() else { return false };
        let by = if up { 1 } else { -1 };
        let all = || self.score.staves[staff].items[item].notes().iter().map(|n| n.pos);
        let count = all().count();
        let end = if up { all().min() } else { all().max() };
        let pos = match end {
            Some(end) if self.stepped_to().is_none() => if count > 1 { end } else { end + by },
            _ => self.cursor.pos + by,
        };
        self.step_to(pos.clamp(MIN_CURSOR_POS, MAX_CURSOR_POS));
        true
    }

    fn step_to(&mut self, pos: i32) {
        self.cursor.pos = pos;
        if let Some(selection) = &mut self.selection {
            selection.stepping = true;
        }
    }

    /// Adds a note to the selected note or chord, which stays selected to go on from there.
    /// Returns whether a note or chord is selected.
    pub(crate) fn add_to_selected(&mut self) -> bool {
        let Some((staff, item)) = self.selected_note() else { return false };
        let notes = self.score.staves[staff].items[item].notes();
        if notes.iter().all(|n| n.pos != self.cursor.pos) {
            let duration = notes[0].duration;
            self.push_undo();
            self.stack_note(item, Some(duration));
        }
        self.step_to(self.cursor.pos);
        true
    }

    /// Picks the note of a chord that was clicked on, if any.
    pub(crate) fn pick_at(&mut self, line: &MusicLine, x: f32) {
        let Cursor { staff_index: staff, pos, .. } = self.cursor;
        let items = &self.score.staves[staff].items;
        let xs = &line.xs[staff];
        let Some(item) = caret::item_at(items, xs, &line.ranges[staff], x) else { return };
        let on_head = (head_center(Some(&items[item]), xs[item]) - x).abs() <= NOTEHEAD_HALF_WIDTH + 1.0;
        let notes = items[item].notes();
        if on_head && notes.len() > 1 && notes.iter().any(|n| n.pos == pos) {
            let anchor = Cursor { item_index: item, ..self.cursor };
            self.cursor.item_index = skip_marks(items, item + 1);
            self.select_from(anchor);
            self.step_to(pos);
        }
    }

    /// Moves the picked note, past the places that other notes of the chord have.
    pub(crate) fn move_picked(&mut self, by: Interval) {
        let Some((staff, item, head)) = self.picked_note() else { return };
        for times in 1..=MAX_JUMP {
            let by = match by {
                Interval::Semitones(n) => Interval::Semitones(n * times),
                Interval::Steps(n) => Interval::Steps(n * times),
            };
            let mut score = self.score.clone();
            let ranges: Vec<(usize, Range<usize>)> = vec![(staff, item..item + 1)];
            if let Err(why) = transpose(&mut score, &ranges, by, Some(head)) {
                self.notice = Some(why.into());
                return;
            }
            let notes = notes_mut(&mut score.staves[staff].items[item]);
            let pos = notes[head].pos;
            if notes.iter().filter(|n| n.pos == pos).count() > 1 {
                continue;
            }
            notes.sort_by_key(|n| n.pos);
            if score != self.score {
                self.push_undo();
                self.score = score;
                self.dirty = true;
            }
            self.step_to(pos);
            return;
        }
    }

    /// Deletes the picked note and picks the one below it, or the new lowest one.
    pub(crate) fn delete_picked(&mut self) {
        let Some((staff, item, head)) = self.picked_note() else {
            self.notice = Some("Select a chord with Shift+Left or Right, then go to one of its notes with Up or Down".into());
            return;
        };
        if self.score.staves[staff].items[item].notes().len() == 1 {
            self.delete_selection();
            return;
        }
        self.push_undo();
        let chord = &mut self.score.staves[staff].items[item];
        let StaffItem::Chord(notes) = chord else { return };
        let gone = notes.remove(head);
        // What the chord as a whole had is kept on one of its notes.
        let holder = &mut notes[0];
        holder.slur |= gone.slur;
        holder.articulations.staccato |= gone.articulations.staccato;
        holder.articulations.accent |= gone.articulations.accent;
        holder.articulations.tenuto |= gone.articulations.tenuto;
        if !gone.lyrics.is_empty() {
            holder.lyrics = gone.lyrics;
        }
        let pos = notes[head.saturating_sub(1)].pos;
        if notes.len() == 1 {
            *chord = StaffItem::Note(notes.remove(0));
        }
        self.step_to(pos);
        self.dirty = true;
    }
}

impl Selection {
    /// The only staff something is selected on, with its items.
    fn only_range(&self) -> Option<(usize, Range<usize>)> {
        let mut ranges = self.ranges().filter(|(_, range)| !range.is_empty());
        let only = ranges.next()?;
        ranges.next().is_none().then_some(only)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::EditorCommand;
    use crate::selection::Extent;

    /// C, then the chord C E G of which the highest is sung, then C
    fn with_chord() -> (EditorState, usize) {
        let mut ed = EditorState::new();
        let first = ed.cursor.item_index;
        ed.cursor.pos = 0;
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::InsertNote);
        for pos in [2, 4] {
            ed.cursor.pos = pos;
            ed.apply(EditorCommand::AddChordNote);
        }
        ed.cursor.pos = 0;
        ed.apply(EditorCommand::InsertNote);
        ed.cursor.item_index = first + 1;
        ed.apply(EditorCommand::Extend { to: Extent::Right });
        (ed, first + 1)
    }

    fn heads(ed: &EditorState, item: usize) -> Vec<i32> {
        ed.score.staves[0].items[item].notes().iter().map(|n| n.pos).collect()
    }

    fn step(ed: &mut EditorState, by: i32) {
        ed.apply(EditorCommand::Transpose { by: Interval::Steps(by) });
    }

    #[test]
    fn up_and_down_go_through_the_places_in_a_chord() {
        let (mut ed, chord) = with_chord();
        let at = |ed: &EditorState| (ed.cursor.pos, ed.picked_note().map(|(_, _, head)| head));
        for expected in [(0, Some(0)), (1, None), (2, Some(1)), (3, None), (4, Some(2)), (5, None)] {
            ed.apply(EditorCommand::MoveUp);
            assert_eq!(at(&ed), expected);
            assert_eq!(ed.ghost_in_chord(), expected.1.is_none().then_some(chord));
        }
        ed.apply(EditorCommand::MoveDown);
        assert_eq!(at(&ed), (4, Some(2)));
        // Backspace still deletes the chord.
        ed.apply(EditorCommand::DeleteBefore);
        assert_eq!(heads(&ed, chord), [0]);

        // With nothing or more selected, they move the cursor.
        let pos = ed.cursor.pos;
        ed.apply(EditorCommand::MoveUp);
        assert_eq!(ed.cursor.pos, pos + 1);
        let (mut ed, _) = with_chord();
        ed.apply(EditorCommand::MoveDown);
        assert_eq!(at(&ed), (4, Some(2))); // from the top
        ed.apply(EditorCommand::Extend { to: Extent::Right });
        ed.apply(EditorCommand::MoveUp);
        assert!(ed.selection.is_none());
    }

    #[test]
    fn ctrl_enter_adds_the_ghost_note_to_the_selected_chord() {
        // Whichever side of it the cursor is on, and with the length of the chord
        for to in [Extent::Right, Extent::Left] {
            let (mut ed, chord) = with_chord();
            ed.apply(EditorCommand::ClearSelection);
            ed.cursor.item_index = if to == Extent::Right { chord - 1 } else { chord };
            ed.apply(EditorCommand::SetDurationBase { base: crate::model::DurationBase::Half });
            ed.apply(EditorCommand::Extend { to });
            ed.apply(EditorCommand::MoveUp); // a single note, so to the place above it
            assert_eq!((ed.cursor.pos, ed.ghost_in_chord()), (1, Some(chord - 1)));
            ed.apply(EditorCommand::MoveUp);
            ed.apply(EditorCommand::AddChordNote);
            assert_eq!(ed.entered_item(&EditorCommand::AddChordNote), Some(chord - 1));
            assert_eq!((heads(&ed, chord - 1), ed.picked_note().unwrap().2), (vec![0, 2], 1));
            let notes = ed.score.staves[0].items[chord - 1].notes();
            assert_eq!(notes[0].duration, notes[1].duration);
            // Nothing happens where there is a note, and it goes on from there.
            let score = ed.score.clone();
            ed.apply(EditorCommand::AddChordNote);
            assert_eq!(ed.score, score);
            ed.apply(EditorCommand::MoveUp);
            ed.apply(EditorCommand::AddChordNote);
            assert_eq!(heads(&ed, chord - 1), [0, 2, 3]);
            assert_eq!(heads(&ed, chord), [0, 2, 4]);
            ed.apply(EditorCommand::Undo);
            assert_eq!(heads(&ed, chord - 1), [0, 2]);
        }
    }

    #[test]
    fn a_picked_note_moves_alone_and_past_the_others() {
        let (mut ed, chord) = with_chord();
        ed.apply(EditorCommand::MoveUp);
        step(&mut ed, 1);
        assert_eq!(heads(&ed, chord), [1, 2, 4]);
        step(&mut ed, 1); // over the one on 2
        assert_eq!((heads(&ed, chord), ed.picked_note().unwrap().2), (vec![2, 3, 4], 1));
        step(&mut ed, -1);
        assert_eq!(heads(&ed, chord), [1, 2, 4]);
        assert_eq!((heads(&ed, chord - 1), heads(&ed, chord + 1)), (vec![0], vec![0]));
        ed.apply(EditorCommand::Undo);
        assert_eq!(heads(&ed, chord), [2, 3, 4]);

        // By half steps, the others keep their signs, too.
        let (mut ed, chord) = with_chord();
        ed.apply(EditorCommand::MoveDown);
        ed.apply(EditorCommand::Transpose { by: Interval::Semitones(1) });
        let signs: Vec<_> = ed.score.staves[0].items[chord].notes().iter().map(|n| n.accidental.is_some()).collect();
        assert_eq!(signs[..2], [false, false]);
        assert_eq!(heads(&ed, chord)[..2], [0, 2]);
    }

    #[test]
    fn a_picked_note_can_be_deleted() {
        let (mut ed, chord) = with_chord();
        ed.apply(EditorCommand::DeleteChordNote);
        assert!(ed.notice.is_some());
        assert_eq!(heads(&ed, chord), [0, 2, 4]);

        if let StaffItem::Chord(notes) = &mut ed.score.staves[0].items[chord] {
            notes[2].slur = true;
        }
        ed.apply(EditorCommand::MoveDown);
        ed.apply(EditorCommand::DeleteChordNote);
        assert_eq!((heads(&ed, chord), ed.picked_note().unwrap().2), (vec![0, 2], 1));
        assert!(crate::slurs::is_slurred(&ed.score.staves[0].items[chord]));
        ed.apply(EditorCommand::DeleteChordNote);
        assert!(matches!(ed.score.staves[0].items[chord], StaffItem::Note(_)));
        assert_eq!(ed.picked_note(), Some((0, chord, 0)));
        ed.apply(EditorCommand::Undo);
        assert_eq!(heads(&ed, chord), [0, 2]);
    }

    #[test]
    fn a_click_picks_a_note_of_a_chord() {
        let (mut ed, chord) = with_chord();
        let xs = crate::selection::item_xs(&ed.score);
        let x = head_center(None, xs[0][chord]) as i32;
        let y = |pos: i32| {
            let center = crate::layout::first_staff_top(&ed.score) + 2.0 * crate::layout::STAFF_LINE_SPACING;
            (center - pos as f32 * crate::layout::STEP_Y) as i32
        };
        let (on, between) = (y(2), y(3));
        ed.apply(EditorCommand::PointAt { x, y: on, extend: false });
        assert_eq!(ed.picked_note(), Some((0, chord, 1)));
        ed.apply(EditorCommand::PointAt { x, y: between, extend: false });
        assert!(ed.selection.is_none());
    }
}
