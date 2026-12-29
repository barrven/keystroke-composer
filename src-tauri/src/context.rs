//! What the keyboard acts on right now, for the shortcuts at the bottom of the window. Which keys
//! are shown for each is in `src/hints.ts`.

use serde::{Deserialize, Serialize};

use crate::caret::is_sign;
use crate::editor::EditorState;
use crate::hairpins::{is_played, item_before};
use crate::model::StaffItem;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputContext {
    /// The cursor is between two items, and the one before it is none of the next two.
    Entry,
    AfterNote,
    AfterBarline,
    /// One of these is highlighted.
    Barline,
    Clef,
    Key,
    Time,
    Tempo,
    OtherSign,
    /// Only one of these is selected.
    Note,
    Chord,
    Rest,
    /// One note of the selected chord.
    PickedNote,
    /// A line or space of the selected note or chord where a note can be added.
    GhostNote,
    /// Anything else is selected.
    Selection,
}

impl EditorState {
    pub(crate) fn input_context(&self) -> InputContext {
        if self.selection.as_ref().is_some_and(|s| !s.is_empty()) {
            return self.selected_context();
        }
        let items = &self.score.staves[self.cursor.staff_index].items;
        let at = self.cursor.item_index;
        if self.on_sign {
            return match items.get(at) {
                Some(StaffItem::Barline(_)) => InputContext::Barline,
                Some(StaffItem::Clef(_)) => InputContext::Clef,
                Some(StaffItem::KeySignature(_)) => InputContext::Key,
                Some(StaffItem::TimeSignature { .. }) => InputContext::Time,
                Some(StaffItem::Tempo(_)) => InputContext::Tempo,
                _ => InputContext::OtherSign,
            };
        }
        match item_before(items, at).map(|i| &items[i]) {
            Some(StaffItem::Note(_) | StaffItem::Chord(_)) => InputContext::AfterNote,
            Some(StaffItem::Barline(_)) => InputContext::AfterBarline,
            _ => InputContext::Entry,
        }
    }

    fn selected_context(&self) -> InputContext {
        if self.ghost_in_chord().is_some() {
            return InputContext::GhostNote;
        }
        let picked = self.picked_note().is_some();
        let ranges = self.selection.iter().flat_map(|s| s.ranges());
        let mut items = ranges
            .flat_map(|(staff, range)| &self.score.staves[staff].items[range])
            .filter(|item| is_played(item) || is_sign(item));
        match (items.next(), items.next()) {
            (Some(StaffItem::Note(_)), None) => InputContext::Note,
            (Some(StaffItem::Chord(_)), None) if picked => InputContext::PickedNote,
            (Some(StaffItem::Chord(_)), None) => InputContext::Chord,
            (Some(StaffItem::Rest(_)), None) => InputContext::Rest,
            _ => InputContext::Selection,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::EditorCommand::{self, *};
    use crate::selection::Extent;

    fn after(ed: &mut EditorState, commands: impl IntoIterator<Item = EditorCommand>) -> InputContext {
        commands.into_iter().for_each(|cmd| ed.apply(cmd));
        ed.status().context
    }

    #[test]
    fn follows_the_cursor() {
        let mut ed = EditorState::new();
        assert_eq!(after(&mut ed, []), InputContext::Entry);
        assert_eq!(after(&mut ed, [InsertNote]), InputContext::AfterNote);
        assert_eq!(after(&mut ed, [InsertRest]), InputContext::Entry);
        assert_eq!(after(&mut ed, [InsertBarline]), InputContext::AfterBarline);
        assert_eq!(after(&mut ed, [MoveLeft]), InputContext::Barline);
        assert_eq!(after(&mut ed, [MoveLeft]), InputContext::Entry);

        let mut signs = Vec::new();
        ed.apply(JumpStaffStart);
        for _ in 0..10 {
            signs.push(after(&mut ed, [MoveLeft]));
        }
        for sign in [InputContext::Time, InputContext::Key, InputContext::Clef] {
            assert!(signs.contains(&sign), "{sign:?} not in {signs:?}");
        }
    }

    #[test]
    fn follows_the_selection() {
        let mut ed = EditorState::new();
        let select = || Extend { to: Extent::Left };
        assert_eq!(after(&mut ed, [InsertNote, select()]), InputContext::Note);
        assert_eq!(after(&mut ed, [ClearSelection, MoveRight, MoveUp, MoveUp, AddChordNote]), InputContext::AfterNote);
        assert_eq!(after(&mut ed, [select()]), InputContext::Chord);
        assert_eq!(after(&mut ed, [MoveUp]), InputContext::PickedNote);
        assert_eq!(after(&mut ed, [MoveUp]), InputContext::GhostNote);
        assert_eq!(after(&mut ed, [AddChordNote]), InputContext::PickedNote);
        assert_eq!(after(&mut ed, [ClearSelection, MoveRight, InsertRest, select()]), InputContext::Rest);
        assert_eq!(after(&mut ed, [select()]), InputContext::Selection);
    }
}
