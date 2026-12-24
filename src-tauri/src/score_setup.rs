//! The score's title and composer, and adding, removing, reordering and naming staves.
//!
//! Tempo marks and endings are written on one staff but hold for all of them. When their staff
//! goes away or is no longer the top one, they move to another staff.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::editor::Cursor;
use crate::endings;
use crate::mixer::{with_instrument, DRUM_CHANNEL};
use crate::model::{ClefType, MidiPatch, Score, Staff, StaffItem, Voice};
use crate::selection::opening_end;
use crate::signatures::{self, last_key, last_time, transposed_key};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value")]
pub enum SetupChange {
    Title(String),
    Composer(String),
    /// Adds an empty staff below the one with the cursor, and moves the cursor there.
    AddStaff(ClefType),
    RemoveStaff(usize),
    /// Takes a staff out and puts it back as number `to` from the top.
    MoveStaff { from: usize, to: usize },
    RenameStaff { staff: usize, name: String },
}

impl SetupChange {
    /// Whether staves come, go or change places, as opposed to changing only a text.
    pub fn rearranges(&self) -> bool {
        matches!(
            self,
            SetupChange::AddStaff(_) | SetupChange::RemoveStaff(_) | SetupChange::MoveStaff { .. }
        )
    }
}

/// What the score setup panel shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScoreSetup {
    pub title: String,
    pub composer: String,
    pub staves: Vec<SetupStaff>,
    /// Index of the staff with the cursor.
    pub current: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetupStaff {
    pub name: String,
    pub clef: ClefType,
}

impl ScoreSetup {
    pub fn of(score: &Score, cursor: &Cursor) -> Self {
        let staves = score.staves.iter().map(|staff| SetupStaff {
            name: staff.name.clone(),
            clef: opening_clef(staff),
        });
        Self {
            title: score.metadata.title.clone(),
            composer: score.metadata.composer.clone(),
            staves: staves.collect(),
            current: cursor.staff_index,
        }
    }
}

fn opening_clef(staff: &Staff) -> ClefType {
    let first = staff.items.iter().find_map(|item| match item {
        StaffItem::Clef(clef) => Some(*clef),
        _ => None,
    });
    first.unwrap_or(ClefType::Treble)
}

/// Makes the change. Where staves are rearranged, `ids` is rearranged with them, and a new staff
/// gets `new_id`. Returns something to tell the user.
pub fn apply(
    score: &mut Score,
    cursor: &mut Cursor,
    ids: &mut Vec<u32>,
    new_id: u32,
    change: SetupChange,
) -> Option<String> {
    let count = score.staves.len();
    match change {
        SetupChange::Title(title) => score.metadata.title = title.trim().to_string(),
        SetupChange::Composer(composer) => score.metadata.composer = composer.trim().to_string(),
        SetupChange::RenameStaff { staff, name } => {
            score.staves.get_mut(staff)?.name = name.trim().to_string();
        }
        SetupChange::AddStaff(clef) => {
            let at = cursor.staff_index + 1;
            let staff = new_staff(score, cursor.staff_index, clef);
            *cursor = Cursor { staff_index: at, item_index: staff.items.len(), pos: 0 };
            score.staves.insert(at, staff);
            ids.insert(at, new_id);
            renumber_tempo_changes(score, |i| Some(i + usize::from(i >= at)));
        }
        SetupChange::RemoveStaff(index) => {
            if index >= count {
                return None;
            }
            if count == 1 {
                return Some("A score needs at least one staff".into());
            }
            let tempos = signatures::tempo_marks(score, index);
            let removed = score.staves.remove(index);
            ids.remove(index);
            renumber_tempo_changes(score, |i| match i {
                _ if i == index => None,
                _ => Some(i - usize::from(i > index)),
            });
            if cursor.staff_index >= index {
                let below = cursor.staff_index > index;
                cursor.staff_index = (cursor.staff_index - usize::from(below)).min(count - 2);
            }
            let end = score.staves[cursor.staff_index].items.len();
            cursor.item_index = cursor.item_index.min(end);
            endings::adopt(score, cursor, &removed);
            signatures::adopt_tempos(score, cursor, &tempos);
            return Some(match removed.name.as_str() {
                "" => "Staff removed. Undo brings it back".into(),
                name => format!("{name} removed. Undo brings it back"),
            });
        }
        SetupChange::MoveStaff { from, to } => {
            if from >= count || to >= count || from == to {
                return None;
            }
            let moved = |i: usize| match i {
                _ if i == from => to,
                _ if from < i && i <= to => i - 1,
                _ if to <= i && i < from => i + 1,
                _ => i,
            };
            let tempos = signatures::tempo_marks(score, 0);
            let staff = score.staves.remove(from);
            score.staves.insert(to, staff);
            let id = ids.remove(from);
            ids.insert(to, id);
            renumber_tempo_changes(score, |i| Some(moved(i)));
            cursor.staff_index = moved(cursor.staff_index);
            let old_top = moved(0);
            if old_top != 0 {
                endings::move_to_top(score, cursor, old_top);
                signatures::adopt_tempos(score, cursor, &tempos);
            }
        }
    }
    None
}

fn renumber_tempo_changes(score: &mut Score, new_index: impl Fn(usize) -> Option<usize>) {
    score.tempo_map.changes.retain_mut(|change| {
        let index = new_index(change.staff_index);
        change.staff_index = index.unwrap_or(change.staff_index);
        index.is_some()
    });
}

/// An empty staff in the opening key and time of the staff `beside` it.
fn new_staff(score: &Score, beside: usize, clef: ClefType) -> Staff {
    let neighbor = &score.staves[beside];
    let opening = &neighbor.items[..opening_end(&neighbor.items)];
    let key = last_key(opening).unwrap_or(0);
    let (numerator, denominator) = last_time(opening).unwrap_or((4, 4));

    let used: BTreeSet<u8> = score.staves.iter().map(|s| s.instrument.channel).collect();
    let free = (0..16).find(|c| *c != DRUM_CHANNEL && !used.contains(c));
    let piano = MidiPatch { channel: free.unwrap_or(0), ..MidiPatch::default() };
    let drums = clef == ClefType::Percussion;
    Staff {
        name: unused_name(score, clef),
        instrument: with_instrument(&piano, beside + 1, 0, drums),
        transposition: 0,
        voice: Voice::Top,
        items: vec![
            StaffItem::Clef(clef),
            StaffItem::KeySignature(transposed_key(key, neighbor.transposition, 0)),
            StaffItem::TimeSignature { numerator, denominator },
        ],
    }
}

/// The clef's name, with a number when there is a staff called that already.
fn unused_name(score: &Score, clef: ClefType) -> String {
    let base = match clef {
        ClefType::Percussion => "Percussion",
        _ => clef.label(),
    };
    let taken = |name: &str| score.staves.iter().any(|s| s.name.eq_ignore_ascii_case(name));
    let numbered = (2..).map(|n| format!("{base} {n}"));
    let mut names = std::iter::once(base.to_string()).chain(numbered);
    names.find(|name| !taken(name)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditorCommand, EditorState};
    use crate::model::BarlineType;
    use crate::playback::build_timeline;
    use crate::signatures::SignatureChange;
    use SetupChange::*;

    fn edit(ed: &mut EditorState, change: SetupChange) {
        ed.apply(EditorCommand::EditSetup { change });
    }

    fn names(ed: &EditorState) -> Vec<&str> {
        ed.score.staves.iter().map(|s| s.name.as_str()).collect()
    }

    /// Two staves with four bars of quarter notes each, and the cursor at the end of the top one.
    fn four_bars() -> EditorState {
        let mut ed = EditorState::new();
        for staff in [1, 0] {
            ed.cursor.staff_index = staff;
            ed.cursor.item_index = 3;
            for _ in 0..4 {
                (0..4).for_each(|_| ed.apply(EditorCommand::InsertNote));
                ed.apply(EditorCommand::InsertBarline);
            }
        }
        ed
    }

    /// Puts the cursor on the first item of a bar, counted from 0.
    fn go_to_bar(ed: &mut EditorState, bar: usize) {
        ed.apply(EditorCommand::JumpStaffStart);
        (0..bar).for_each(|_| ed.apply(EditorCommand::JumpMeasureRight));
    }

    fn set_tempo(ed: &mut EditorState, bpm: u16) {
        let change = SignatureChange::Tempo(bpm);
        ed.apply(EditorCommand::SetSignature { change, at_start: false, all_staves: true });
    }

    #[test]
    fn title_and_composer_are_trimmed_and_can_be_undone() {
        let mut ed = EditorState::new();
        edit(&mut ed, Title("  Minuet ".into()));
        edit(&mut ed, Composer("C. Petzold".into()));
        assert_eq!(ed.score.metadata.title, "Minuet");
        assert_eq!(ed.score.metadata.composer, "C. Petzold");
        assert!(ed.dirty);
        ed.apply(EditorCommand::Undo);
        ed.apply(EditorCommand::Undo);
        assert_eq!(ed.score, Score::new_starter());
        assert!(!ed.status().can_undo);
    }

    #[test]
    fn changing_nothing_is_not_an_undo_step() {
        let mut ed = EditorState::new();
        edit(&mut ed, Title("Untitled Score".into()));
        edit(&mut ed, RenameStaff { staff: 0, name: "Treble ".into() });
        edit(&mut ed, RenameStaff { staff: 9, name: "Nobody".into() });
        edit(&mut ed, MoveStaff { from: 0, to: 2 });
        edit(&mut ed, RemoveStaff(2));
        assert!(!ed.dirty && !ed.status().can_undo);
    }

    #[test]
    fn a_new_staff_goes_below_the_cursor_in_the_opening_key_and_time() {
        let mut ed = EditorState::new();
        ed.score.staves[0].transposition = -2; // written a tone higher than it sounds
        ed.score.staves[0].items[1] = StaffItem::KeySignature(2);
        ed.score.staves[0].items[2] = StaffItem::TimeSignature { numerator: 3, denominator: 4 };
        edit(&mut ed, AddStaff(ClefType::Bass));
        assert_eq!(names(&ed), ["Treble", "Bass 2", "Bass"]);
        assert_eq!((ed.cursor.staff_index, ed.cursor.item_index), (1, 3));
        assert_eq!(
            ed.score.staves[1].items,
            [
                StaffItem::Clef(ClefType::Bass),
                StaffItem::KeySignature(0),
                StaffItem::TimeSignature { numerator: 3, denominator: 4 },
            ]
        );
        edit(&mut ed, AddStaff(ClefType::Percussion));
        assert_eq!(names(&ed), ["Treble", "Bass 2", "Percussion", "Bass"]);
        assert_eq!(ed.score.staves[2].instrument.channel, DRUM_CHANNEL);
        ed.apply(EditorCommand::InsertNote);
        assert_eq!(ed.score.staves[2].items.len(), 4);
        for _ in 0..3 {
            ed.apply(EditorCommand::Undo);
        }
        assert_eq!(names(&ed), ["Treble", "Bass"]);
        assert_eq!(ed.cursor.staff_index, 0);
    }

    #[test]
    fn the_last_staff_stays() {
        let mut ed = EditorState::new();
        ed.cursor.staff_index = 1;
        edit(&mut ed, RemoveStaff(1));
        assert_eq!((names(&ed), ed.cursor.staff_index), (vec!["Treble"], 0));
        edit(&mut ed, RemoveStaff(0));
        assert_eq!(names(&ed), ["Treble"]);
        assert!(ed.status().notice.is_some());
        ed.apply(EditorCommand::Undo);
        assert_eq!(names(&ed), ["Treble", "Bass"]);
    }

    #[test]
    fn the_cursor_stays_on_its_staff() {
        let mut ed = EditorState::new();
        edit(&mut ed, AddStaff(ClefType::Alto));
        edit(&mut ed, AddStaff(ClefType::Tenor)); // Treble, Alto, Tenor, Bass
        for (from, to) in [(2, 0), (0, 3), (0, 2), (3, 1), (2, 3)] {
            edit(&mut ed, MoveStaff { from, to });
            assert_eq!(ed.status().staff_name, "Tenor", "after moving {from} to {to}");
        }
        while ed.cursor.staff_index > 0 {
            edit(&mut ed, RemoveStaff(0));
            assert_eq!(ed.status().staff_name, "Tenor");
        }
    }

    #[test]
    fn ids_follow_their_staves_through_undo_and_redo() {
        let mut ed = EditorState::new();
        let [treble, bass] = ed.staff_ids()[..] else { panic!() };
        edit(&mut ed, AddStaff(ClefType::Alto));
        let alto = ed.staff_ids()[1];
        assert!(alto != treble && alto != bass);
        edit(&mut ed, MoveStaff { from: 2, to: 0 });
        assert_eq!(ed.staff_ids(), [bass, treble, alto]);
        edit(&mut ed, RemoveStaff(1));
        assert_eq!(ed.staff_ids(), [bass, alto]);
        ed.apply(EditorCommand::Undo);
        assert_eq!(ed.staff_ids(), [bass, treble, alto]);
        ed.apply(EditorCommand::Undo);
        ed.apply(EditorCommand::Undo);
        assert_eq!(ed.staff_ids(), [treble, bass]);
        ed.apply(EditorCommand::Redo);
        assert_eq!(ed.staff_ids(), [treble, alto, bass]);
        // An id that was undone is not handed out again.
        ed.apply(EditorCommand::Undo);
        edit(&mut ed, AddStaff(ClefType::Alto));
        assert_ne!(ed.staff_ids()[1], alto);
    }

    #[test]
    fn tempo_and_endings_outlive_their_staff() {
        let mut ed = four_bars();
        go_to_bar(&mut ed, 1);
        ed.apply(EditorCommand::SetEnding { numbers: vec![1] });
        go_to_bar(&mut ed, 2);
        ed.apply(EditorCommand::SetEnding { numbers: vec![2] });
        set_tempo(&mut ed, 60);
        let top = ed.score.staves[0].items.clone();
        let duration = build_timeline(&ed.score).duration;
        assert_ne!(top, ed.score.staves[1].items);

        for change in [RemoveStaff(0), MoveStaff { from: 0, to: 1 }] {
            edit(&mut ed, change);
            let same_but_clef = |a: &[StaffItem], b: &[StaffItem]| a[1..] == b[1..];
            assert!(same_but_clef(&ed.score.staves[0].items, &top));
            let is_shared = |i: &StaffItem| matches!(i, StaffItem::Ending(_) | StaffItem::Tempo(_));
            assert!(!ed.score.staves[1..].iter().any(|s| s.items.iter().any(is_shared)));
            assert!((build_timeline(&ed.score).duration - duration).abs() < 1e-6);
            ed.apply(EditorCommand::Undo);
        }
        assert_eq!(ed.score.staves[0].items, top);
    }

    #[test]
    fn a_tempo_that_falls_inside_a_held_note_moves_to_the_next_one() {
        let mut ed = EditorState::new();
        let whole = |ed: &mut EditorState| {
            ed.apply(EditorCommand::SetDurationBase { base: crate::model::DurationBase::Whole });
            ed.apply(EditorCommand::InsertNote);
            ed.apply(EditorCommand::InsertBarline);
        };
        ed.cursor.staff_index = 1;
        whole(&mut ed);
        whole(&mut ed);
        ed.cursor = Cursor { staff_index: 0, item_index: 3, pos: 0 };
        ed.apply(EditorCommand::SetDurationBase { base: crate::model::DurationBase::Half });
        ed.apply(EditorCommand::InsertNote);
        set_tempo(&mut ed, 50);
        ed.apply(EditorCommand::InsertNote);
        edit(&mut ed, RemoveStaff(0));
        let items = &ed.score.staves[0].items;
        assert_eq!(items[4], StaffItem::Barline(BarlineType::Single));
        assert_eq!(items[5], StaffItem::Tempo(50));
    }
}
