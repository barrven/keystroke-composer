//! Picking one note of a chord, to move it or delete it on its own. The chord stays selected as a
//! whole, and `Selection::head` tells which of its notes was picked, counted from the lowest.

use std::ops::Range;

use crate::caret;
use crate::editor::{Cursor, EditorState};
use crate::hairpins::{is_played, skip_marks};
use crate::layout::{head_center, NOTEHEAD_HALF_WIDTH};
use crate::model::{NoteEvent, Score, StaffItem};
use crate::selected_notes::{transpose, Interval};
use crate::selection::Selection;

/// Notes above each other that a picked note may have to jump over
const MAX_JUMP: i32 = 24;

fn chord_at(score: &Score, staff: usize, item: usize) -> Option<&Vec<NoteEvent>> {
    match score.staves.get(staff)?.items.get(item)? {
        StaffItem::Chord(notes) if notes.len() > 1 => Some(notes),
        _ => None,
    }
}

impl EditorState {
    /// Staff and item of the chord that is selected, when nothing else is.
    fn selected_chord(&self) -> Option<(usize, usize)> {
        let (staff, range) = self.selection.as_ref()?.only_range()?;
        let items = &self.score.staves[staff].items;
        let mut played = range.filter(|&i| is_played(&items[i]) || caret::is_sign(&items[i]));
        let (item, None) = (played.next()?, played.next()) else { return None };
        chord_at(&self.score, staff, item).map(|_| (staff, item))
    }

    /// Staff, item and number of the picked note.
    pub(crate) fn picked_note(&self) -> Option<(usize, usize, usize)> {
        let head = self.selection.as_ref()?.head?;
        let (staff, item) = self.selected_chord()?;
        Some((staff, item, head))
    }

    /// Up and Down in a selected chord go through its notes, from the bottom or the top. After the
    /// last one, the whole chord is selected again. Returns whether a chord is selected.
    pub(crate) fn pick_next(&mut self, up: bool) -> bool {
        let Some((staff, item)) = self.selected_chord() else { return false };
        let count = self.score.staves[staff].items[item].notes().len();
        let head = self.selection.as_ref().and_then(|s| s.head);
        let next = match (head, up) {
            (None, true) => Some(0),
            (None, false) => Some(count - 1),
            (Some(head), true) => Some(head + 1).filter(|&h| h < count),
            (Some(head), false) => head.checked_sub(1),
        };
        self.pick(next);
        true
    }

    fn pick(&mut self, head: Option<usize>) {
        let Some((staff, item)) = self.selected_chord() else { return };
        if let Some(head) = head {
            self.cursor.pos = self.score.staves[staff].items[item].notes()[head].pos;
        }
        if let Some(selection) = &mut self.selection {
            selection.head = head;
        }
    }

    /// Picks the note of a chord that was clicked on, if any.
    pub(crate) fn pick_at(&mut self, xs: &[Vec<f32>], x: f32) {
        let Cursor { staff_index: staff, pos, .. } = self.cursor;
        let items = &self.score.staves[staff].items;
        let Some(item) = caret::item_at(items, &xs[staff], x) else { return };
        let on_head = (head_center(Some(&items[item]), xs[staff][item]) - x).abs() <= NOTEHEAD_HALF_WIDTH + 1.0;
        let head = chord_at(&self.score, staff, item).and_then(|notes| notes.iter().position(|n| n.pos == pos));
        if let (true, Some(head)) = (on_head, head) {
            let anchor = Cursor { item_index: item, ..self.cursor };
            self.cursor.item_index = skip_marks(items, item + 1);
            self.select_from(anchor);
            self.pick(Some(head));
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
            let StaffItem::Chord(notes) = &mut score.staves[staff].items[item] else { return };
            let pos = notes[head].pos;
            if notes.iter().filter(|n| n.pos == pos).count() > 1 {
                continue;
            }
            notes.sort_by_key(|n| n.pos);
            let head = notes.iter().position(|n| n.pos == pos);
            if score != self.score {
                self.push_undo();
                self.score = score;
                self.dirty = true;
            }
            self.pick(head);
            return;
        }
    }

    /// Deletes the picked note and picks the one below it, or the new lowest one.
    pub(crate) fn delete_picked(&mut self) {
        let Some((staff, item, head)) = self.picked_note() else {
            self.notice = Some("Select a chord with Shift+Left or Right, then pick a note of it with Up or Down".into());
            return;
        };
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
        if notes.len() == 1 {
            *chord = StaffItem::Note(notes.remove(0));
            if let Some(selection) = &mut self.selection {
                selection.head = None;
            }
        } else {
            self.pick(Some(head.saturating_sub(1)));
        }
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
    fn up_and_down_go_through_the_notes_of_a_chord() {
        let (mut ed, chord) = with_chord();
        let picked = |ed: &EditorState| ed.picked_note().map(|(_, _, head)| head);
        for expected in [Some(0), Some(1), Some(2), None, Some(0)] {
            ed.apply(EditorCommand::MoveUp);
            assert_eq!(picked(&ed), expected);
        }
        for expected in [None, Some(2), Some(1)] {
            ed.apply(EditorCommand::MoveDown);
            assert_eq!(picked(&ed), expected);
        }
        assert_eq!(ed.cursor.pos, 2);
        // Backspace still deletes the chord.
        ed.apply(EditorCommand::DeleteBefore);
        assert_eq!(heads(&ed, chord), [0]);

        // With nothing or more selected, they move the cursor.
        let pos = ed.cursor.pos;
        ed.apply(EditorCommand::MoveUp);
        assert_eq!(ed.cursor.pos, pos + 1);
        let (mut ed, _) = with_chord();
        ed.apply(EditorCommand::Extend { to: Extent::Right });
        ed.apply(EditorCommand::MoveUp);
        assert!(ed.selection.is_none());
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
        assert!(ed.selection.is_some() && ed.picked_note().is_none());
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
