//! The score's title and composer, and adding, removing, reordering, naming, grouping and
//! transposing staves.
//!
//! Tempo marks, endings and marks such as D.C. are written on one staff but hold for all of them.
//! When their staff goes away or is no longer the top one, they move to another staff.
//!
//! Staves are numbered here as they are drawn. All voices of a staff (see `voices.rs`) are added,
//! removed and moved together.

use std::collections::BTreeSet;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::editor::Cursor;
use crate::endings;
use crate::jumps;
use crate::line_breaks;
use crate::mixer::{with_instrument, Mixer, MixerStaff, DRUM_CHANNEL};
use crate::model::{ClefType, MidiPatch, Score, Staff, StaffItem, StaffJoin, Voice, TempoMark};
use crate::rehearsal;
use crate::selection::opening_end;
use crate::signatures::{self, last_key, last_time, transposed_key};
use crate::staff_groups;
use crate::voices;

/// How many ids one change may hand out.
pub const MAX_NEW_STAVES: u32 = 2;

/// Most semitones that a staff may sound away from what is written.
const MAX_TRANSPOSITION: i8 = 48;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value")]
pub enum SetupChange {
    Title(String),
    Composer(String),
    Lyricist(String),
    Comments(String),
    /// Adds an empty staff below the one with the cursor, and moves the cursor there.
    AddStaff(ClefType),
    /// Adds two staves joined by a brace, below the group with the cursor.
    AddPiano,
    RemoveStaff(usize),
    /// One place up or down; see `staff_groups::moved`.
    MoveStaff { staff: usize, up: bool },
    RenameStaff { staff: usize, name: String },
    /// Renames all staves of the group that this one is in.
    RenameGroup { staff: usize, name: String },
    /// Joins a staff to the one above it, or parts them.
    JoinStaff { staff: usize, joined: bool },
    /// How the group of a staff is joined.
    SetGroupStyle { staff: usize, style: StaffJoin },
    /// How many semitones above the written notes the staff sounds.
    SetTransposition { staff: usize, semitones: i8 },
}

impl SetupChange {
    /// Whether staves come, go or change places.
    fn rearranges(&self) -> bool {
        matches!(
            self,
            SetupChange::AddStaff(_)
                | SetupChange::AddPiano
                | SetupChange::RemoveStaff(_)
                | SetupChange::MoveStaff { .. }
        )
    }

    pub fn changes_sound(&self) -> bool {
        self.rearranges() || matches!(self, SetupChange::SetTransposition { .. })
    }
}

/// What the score setup window shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScoreSetup {
    pub title: String,
    pub composer: String,
    pub lyricist: String,
    pub comments: String,
    pub staves: Vec<SetupStaff>,
    /// Number of the staff with the cursor, from 0.
    pub current: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetupStaff {
    #[serde(flatten)]
    pub sound: MixerStaff,
    /// Stays with the staff when it moves.
    pub id: u32,
    pub clef: ClefType,
    pub transposition: i8,
    /// To the staff above.
    pub joined: StaffJoin,
}

impl ScoreSetup {
    pub fn of(score: &Score, cursor: &Cursor, ids: &[u32], mixer: &Mixer) -> Self {
        let groups = voices::groups(&score.staves);
        let staves = mixer.staves(&score.staves).into_iter().map(|sound| {
            let staff = &score.staves[sound.staff_index];
            SetupStaff {
                id: ids[sound.staff_index],
                clef: opening_clef(staff),
                transposition: staff.transposition,
                joined: staff.joined,
                sound,
            }
        });
        Self {
            title: score.metadata.title.clone(),
            composer: score.metadata.composer.clone(),
            lyricist: score.metadata.lyricist.clone(),
            comments: score.metadata.comments.clone(),
            staves: staves.collect(),
            current: groups.iter().position(|g| g.contains(&cursor.staff_index)).unwrap_or(0),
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
/// gets `new_id`, or the one after it. Returns something to tell the user.
pub fn apply(
    score: &mut Score,
    cursor: &mut Cursor,
    ids: &mut Vec<u32>,
    new_id: u32,
    change: SetupChange,
) -> Option<String> {
    if change.rearranges() {
        lead_with_top_voice(score);
    }
    let mut groups = voices::groups(&score.staves);
    let mut joins = staff_groups::joins(&score.staves);
    let count = groups.len();
    match change {
        SetupChange::Title(title) => score.metadata.title = title.trim().to_string(),
        SetupChange::Composer(composer) => score.metadata.composer = composer.trim().to_string(),
        SetupChange::Lyricist(lyricist) => score.metadata.lyricist = lyricist.trim().to_string(),
        SetupChange::Comments(comments) => score.metadata.comments = comments.trim().to_string(),
        SetupChange::RenameStaff { staff, name } => {
            score.staves[groups.get(staff)?.start].name = name.trim().to_string();
            voices::sync(score, cursor);
        }
        SetupChange::RenameGroup { staff, name } => {
            let joined = staff_groups::groups(&staff_groups::joins(&score.staves));
            for row in joined.into_iter().find(|g| g.contains(&staff))? {
                score.staves[groups[row].start].name = name.trim().to_string();
            }
            voices::sync(score, cursor);
        }
        SetupChange::AddStaff(clef) => {
            let beside = voices::group(&score.staves, cursor.staff_index);
            let at = beside.end;
            let mut staff = new_staff(score, beside.start, clef);
            staff.name = unused_name(score, clef_name(clef));
            // Between two joined staves, it is joined to them.
            staff.joined = score.staves.get(at).map_or(StaffJoin::Apart, |below| below.joined);
            insert_staff(score, ids, new_id, at, staff);
            *cursor = Cursor { staff_index: at, item_index: score.staves[at].items.len(), pos: 0 };
        }
        SetupChange::AddPiano => {
            let current = groups.iter().position(|g| g.contains(&cursor.staff_index))?;
            let all = staff_groups::groups(&joins);
            let last = all.iter().find(|g| g.contains(&current))?.end - 1;
            let at = groups[last].end;
            let mut upper = new_staff(score, groups[last].start, ClefType::Treble);
            upper.name = unused_name(score, "Piano");
            let mut lower = new_staff(score, groups[last].start, ClefType::Bass);
            lower.name.clone_from(&upper.name);
            lower.joined = StaffJoin::Brace;
            insert_staff(score, ids, new_id, at, upper);
            insert_staff(score, ids, new_id + 1, at + 1, lower);
            *cursor = Cursor { staff_index: at, item_index: score.staves[at].items.len(), pos: 0 };
        }
        SetupChange::JoinStaff { staff, joined } => {
            staff_groups::join(&mut joins, staff, joined);
            staff_groups::set_joins(&mut score.staves, &joins);
        }
        SetupChange::SetGroupStyle { staff, style } => {
            staff_groups::set_style(&mut joins, staff, style);
            staff_groups::set_joins(&mut score.staves, &joins);
        }
        SetupChange::SetTransposition { staff, semitones } => {
            let group = groups.get(staff)?.clone();
            let first = group.start;
            let from = score.staves[first].transposition;
            let to = semitones.clamp(-MAX_TRANSPOSITION, MAX_TRANSPOSITION);
            score.staves[first].transposition = to;
            // Written notes stay as they are, and so does their key. Before there are any, the
            // key follows, to match the other staves.
            let empty = score.staves[group].iter().all(|s| s.items.iter().all(|i| i.notes().is_empty()));
            for item in &mut score.staves[first].items {
                if let (true, StaffItem::KeySignature(fifths)) = (empty, item) {
                    *fifths = transposed_key(*fifths, from, to);
                }
            }
            voices::sync(score, cursor);
        }
        SetupChange::RemoveStaff(index) => {
            if index >= count {
                return None;
            }
            if count == 1 {
                return Some("A score needs at least one staff".into());
            }
            let group = groups.remove(index);
            let tempos = tempo_marks(score, group.clone());
            let breaks = line_breaks::of(score);
            let rehearsals = rehearsal::of(score);
            let removed = score.staves[group.clone()].to_vec();
            if group.contains(&cursor.staff_index) {
                // To the staff that takes its place, or the one above at the bottom.
                cursor.staff_index = groups[index.min(count - 2)].start;
                let end = score.staves[cursor.staff_index].items.len();
                cursor.item_index = cursor.item_index.min(end);
            }
            rearrange(score, cursor, ids, &groups.into_iter().flatten().collect::<Vec<_>>());
            let left: Vec<usize> = (0..count).filter(|&i| i != index).collect();
            staff_groups::set_joins(&mut score.staves, &staff_groups::reordered(&joins, &left));
            for staff in &removed {
                endings::adopt(score, cursor, staff);
                jumps::adopt(score, cursor, staff);
            }
            signatures::adopt_tempos(score, cursor, &tempos);
            line_breaks::set(score, cursor, &breaks);
            rehearsal::set(score, cursor, &rehearsals);
            return Some(match removed[0].name.as_str() {
                "" => "Staff removed. Undo brings it back".into(),
                name => format!("{name} removed. Undo brings it back"),
            });
        }
        SetupChange::MoveStaff { staff, up } => {
            let places = staff_groups::moved(&joins, staff, up)?;
            let old_top = groups[0].clone();
            let tempos = tempo_marks(score, old_top.clone());
            let breaks = line_breaks::of(score);
            let order: Vec<usize> = places.iter().flat_map(|&i| groups[i].clone()).collect();
            rearrange(score, cursor, ids, &order);
            staff_groups::set_joins(&mut score.staves, &staff_groups::reordered(&joins, &places));
            if order[0] != 0 {
                for staff in old_top {
                    let now = order.iter().position(|&i| i == staff).unwrap_or(staff);
                    endings::move_to_top(score, cursor, now);
                    jumps::move_to_top(score, cursor, now);
                }
                signatures::adopt_tempos(score, cursor, &tempos);
                line_breaks::set(score, cursor, &breaks);
            }
        }
    }
    None
}

/// A staff whose first voice was removed starts with a lower one, which would join the staff
/// that comes to stand above it.
fn lead_with_top_voice(score: &mut Score) {
    for group in voices::groups(&score.staves) {
        score.staves[group.start].voice = Voice::Top;
    }
}

fn tempo_marks(score: &Score, group: Range<usize>) -> Vec<(u32, TempoMark)> {
    group.flat_map(|staff| signatures::tempo_marks(score, staff)).collect()
}

/// Puts the entries of `score.staves` in a new order, given by their old indices, and drops those
/// that are not in it. The cursor stays on its entry, which has to be kept.
fn rearrange(score: &mut Score, cursor: &mut Cursor, ids: &mut Vec<u32>, order: &[usize]) {
    score.staves = order.iter().map(|&i| score.staves[i].clone()).collect();
    *ids = order.iter().map(|&i| ids[i]).collect();
    let new_index = |old: usize| order.iter().position(|&i| i == old);
    cursor.staff_index = new_index(cursor.staff_index).unwrap_or(0);
    renumber_tempo_changes(score, new_index);
}

fn renumber_tempo_changes(score: &mut Score, new_index: impl Fn(usize) -> Option<usize>) {
    score.tempo_map.changes.retain_mut(|change| {
        let index = new_index(change.staff_index);
        change.staff_index = index.unwrap_or(change.staff_index);
        index.is_some()
    });
}

fn insert_staff(score: &mut Score, ids: &mut Vec<u32>, id: u32, at: usize, staff: Staff) {
    score.staves.insert(at, staff);
    ids.insert(at, id);
    renumber_tempo_changes(score, |i| Some(i + usize::from(i >= at)));
}

/// An empty staff without a name, in the opening key and time of the staff `beside` it.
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
        name: String::new(),
        instrument: with_instrument(&piano, beside + 1, 0, drums),
        transposition: 0,
        voice: Voice::Top,
        joined: StaffJoin::Apart,
        layout: Default::default(),
        items: vec![
            StaffItem::Clef(clef),
            StaffItem::KeySignature(transposed_key(key, neighbor.transposition, 0)),
            StaffItem::TimeSignature { numerator, denominator },
        ],
    }
}

fn clef_name(clef: ClefType) -> &'static str {
    match clef {
        ClefType::Percussion => "Percussion",
        _ => clef.label(),
    }
}

/// This name, with a number when there is a staff called that already.
fn unused_name(score: &Score, base: &str) -> String {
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
        let change = SignatureChange::Tempo(TempoMark { bpm, words: String::new() });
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
        edit(&mut ed, MoveStaff { staff: 0, up: true });
        edit(&mut ed, MoveStaff { staff: 2, up: false });
        edit(&mut ed, JoinStaff { staff: 0, joined: true });
        edit(&mut ed, JoinStaff { staff: 1, joined: false });
        edit(&mut ed, SetGroupStyle { staff: 1, style: StaffJoin::Bracket });
        edit(&mut ed, SetTransposition { staff: 2, semitones: 3 });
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
        for (staff, up) in [(2, true), (0, false), (1, false), (3, true), (2, false)] {
            edit(&mut ed, MoveStaff { staff, up });
            assert_eq!(ed.status().staff_name, "Tenor", "after moving {staff}, up: {up}");
        }
        while ed.cursor.staff_index > 0 {
            edit(&mut ed, RemoveStaff(0));
            assert_eq!(ed.status().staff_name, "Tenor");
        }
    }

    #[test]
    fn the_voices_of_a_staff_stay_together() {
        let mut ed = EditorState::new();
        let mut lower = ed.score.staves[0].clone();
        lower.voice = Voice::Bottom;
        ed.score.staves.insert(1, lower);
        ed.load_score(ed.score.clone(), None); // Treble in two voices, Bass
        let ids = ed.staff_ids().to_vec();
        ed.cursor.staff_index = 1;

        let setup = ScoreSetup::of(&ed.score, &ed.cursor, ed.staff_ids(), &Mixer::default());
        assert_eq!((setup.staves.len(), setup.current), (2, 0));
        edit(&mut ed, RenameStaff { staff: 0, name: "Choir".into() });
        assert_eq!(names(&ed), ["Choir", "Choir", "Bass"]);
        edit(&mut ed, MoveStaff { staff: 0, up: false });
        assert_eq!(names(&ed), ["Bass", "Choir", "Choir"]);
        assert_eq!(ed.staff_ids(), [ids[2], ids[0], ids[1]]);
        assert_eq!(ed.cursor.staff_index, 2);
        ed.apply(EditorCommand::Undo);

        edit(&mut ed, AddStaff(ClefType::Alto));
        assert_eq!(names(&ed), ["Choir", "Choir", "Alto", "Bass"]);
        edit(&mut ed, RemoveStaff(0));
        assert_eq!(names(&ed), ["Alto", "Bass"]);
        assert_eq!(ed.status().staff_name, "Alto");
    }

    #[test]
    fn a_staff_left_with_its_lower_voice_does_not_join_the_one_above() {
        let mut ed = EditorState::new();
        ed.score.staves[0].voice = Voice::Bottom;
        edit(&mut ed, MoveStaff { staff: 0, up: false });
        assert_eq!(voices::groups(&ed.score.staves), [0..1, 1..2]);
        assert_eq!(names(&ed), ["Bass", "Treble"]);
    }

    #[test]
    fn ids_follow_their_staves_through_undo_and_redo() {
        let mut ed = EditorState::new();
        let [treble, bass] = ed.staff_ids()[..] else { panic!() };
        edit(&mut ed, AddStaff(ClefType::Alto));
        let alto = ed.staff_ids()[1];
        assert!(alto != treble && alto != bass);
        edit(&mut ed, MoveStaff { staff: 2, up: true });
        edit(&mut ed, MoveStaff { staff: 1, up: true });
        assert_eq!(ed.staff_ids(), [bass, treble, alto]);
        edit(&mut ed, RemoveStaff(1));
        assert_eq!(ed.staff_ids(), [bass, alto]);
        ed.apply(EditorCommand::Undo);
        assert_eq!(ed.staff_ids(), [bass, treble, alto]);
        (0..3).for_each(|_| ed.apply(EditorCommand::Undo));
        assert_eq!(ed.staff_ids(), [treble, bass]);
        ed.apply(EditorCommand::Redo);
        assert_eq!(ed.staff_ids(), [treble, alto, bass]);
        // An id that was undone is not handed out again.
        ed.apply(EditorCommand::Undo);
        edit(&mut ed, AddStaff(ClefType::Alto));
        assert_ne!(ed.staff_ids()[1], alto);
    }

    fn joins(ed: &EditorState) -> Vec<StaffJoin> {
        staff_groups::joins(&ed.score.staves)
    }

    #[test]
    fn a_piano_is_two_staves_joined_by_a_brace() {
        use StaffJoin::*;
        let mut ed = EditorState::new();
        edit(&mut ed, AddPiano);
        assert_eq!(names(&ed), ["Treble", "Piano", "Piano", "Bass"]);
        assert_eq!(joins(&ed), [Apart, Apart, Brace, Apart]);
        assert_eq!(ed.cursor.staff_index, 1);
        let clefs: Vec<_> = ed.score.staves.iter().map(opening_clef).collect();
        assert_eq!(clefs[1..3], [ClefType::Treble, ClefType::Bass]);
        let ids: BTreeSet<u32> = ed.staff_ids().iter().copied().collect();
        assert_eq!(ids.len(), 4);
        // The next one goes below this one, not between its staves, and other staves do.
        edit(&mut ed, AddPiano);
        assert_eq!(names(&ed), ["Treble", "Piano", "Piano", "Piano 2", "Piano 2", "Bass"]);
        edit(&mut ed, AddStaff(ClefType::Alto));
        assert_eq!(joins(&ed), [Apart, Apart, Brace, Apart, Brace, Brace, Apart]);
        assert_eq!(ed.staff_ids().iter().collect::<BTreeSet<_>>().len(), 7);
        (0..3).for_each(|_| ed.apply(EditorCommand::Undo));
        assert_eq!(names(&ed), ["Treble", "Bass"]);
    }

    #[test]
    fn grouping_can_be_undone_and_outlives_other_changes() {
        use StaffJoin::*;
        let mut ed = EditorState::new();
        edit(&mut ed, JoinStaff { staff: 1, joined: true });
        assert_eq!(joins(&ed), [Apart, Brace]);
        edit(&mut ed, SetGroupStyle { staff: 0, style: Choir });
        edit(&mut ed, MoveStaff { staff: 1, up: true });
        assert_eq!((names(&ed), joins(&ed)), (vec!["Bass", "Treble"], vec![Apart, Choir]));
        ed.apply(EditorCommand::SelectVoice { voice: Voice::Bottom });
        assert_eq!(joins(&ed), [Apart, Choir]);
        edit(&mut ed, RemoveStaff(0));
        assert_eq!(joins(&ed), [Apart]);
        (0..4).for_each(|_| ed.apply(EditorCommand::Undo));
        assert_eq!(joins(&ed), [Apart, Brace]);
        ed.apply(EditorCommand::Undo);
        assert_eq!(joins(&ed), [Apart, Apart]);
    }

    #[test]
    fn transposing_a_staff_keeps_what_is_written() {
        let mut ed = EditorState::new();
        let clarinet = |ed: &mut EditorState| edit(ed, SetTransposition { staff: 0, semitones: -2 });
        clarinet(&mut ed);
        assert_eq!(ed.score.staves[0].transposition, -2);
        // Still empty, so its key now matches the C major of the other staff.
        assert_eq!(ed.score.staves[0].items[1], StaffItem::KeySignature(2));
        ed.apply(EditorCommand::Undo);

        ed.apply(EditorCommand::InsertNote);
        let written = ed.score.staves[0].items.clone();
        let pitch = |ed: &EditorState| build_timeline(&ed.score).events[0].key;
        let before = pitch(&ed);
        clarinet(&mut ed);
        assert_eq!(ed.score.staves[0].items, written);
        assert_eq!(pitch(&ed) + 2, before);
        edit(&mut ed, SetTransposition { staff: 0, semitones: 127 });
        assert_eq!(ed.score.staves[0].transposition, MAX_TRANSPOSITION);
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

        for change in [RemoveStaff(0), MoveStaff { staff: 0, up: false }] {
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
        assert_eq!(items[5], StaffItem::tempo(50));
    }

    #[test]
    fn stems_turn_and_line_breaks_come_and_go() {
        use crate::model::StemMode::{Auto, Down};
        let mut ed = four_bars();
        go_to_bar(&mut ed, 1);
        ed.apply(EditorCommand::MoveRight);
        let at = ed.cursor;
        // The note that the cursor is after
        let stem = |ed: &EditorState| ed.score.staves[0].items[ed.cursor.item_index - 1].stem_mode();
        let before = ed.score.clone();
        ed.apply(EditorCommand::ToggleStem);
        assert_ne!(stem(&ed), Auto);
        let turned = stem(&ed);
        ed.apply(EditorCommand::ToggleStem);
        assert_eq!(stem(&ed), Auto);
        assert_eq!(ed.score, before);
        ed.apply(EditorCommand::Undo);
        assert_eq!(stem(&ed), turned);
        assert!(turned == Down || turned.up() == Some(true));

        assert_eq!(ed.cursor, at);
        ed.cursor.staff_index = 1; // it goes on the top staff all the same
        ed.apply(EditorCommand::ToggleLineBreak);
        assert_eq!(crate::line_breaks::of(&ed.score), [1].into());
        assert!(ed.score.staves[0].items.contains(&StaffItem::LineBreak));
        edit(&mut ed, RemoveStaff(0));
        assert_eq!(crate::line_breaks::of(&ed.score), [1].into());
        ed.apply(EditorCommand::ToggleLineBreak);
        assert!(crate::line_breaks::of(&ed.score).is_empty());
    }

    #[test]
    fn lyricist_and_comments_can_be_undone() {
        let mut ed = EditorState::new();
        edit(&mut ed, Lyricist(" A Poet ".into()));
        edit(&mut ed, Comments("One\ntwo".into()));
        let shown = &ed.score.metadata;
        assert_eq!((&*shown.lyricist, &*shown.comments), ("A Poet", "One\ntwo"));
        ed.apply(EditorCommand::Undo);
        ed.apply(EditorCommand::Undo);
        assert!(ed.score.metadata.lyricist.is_empty() && ed.score.metadata.comments.is_empty());
    }
}
