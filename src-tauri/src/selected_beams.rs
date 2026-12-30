//! Beaming all selected notes at once. The notes keep manual `BeamMode`s only where automatic
//! beaming would not do the same.

use std::collections::HashSet;

use crate::beaming::beamed_items;
use crate::editor::EditorState;
use crate::model::{BeamMode, Score, Staff, StaffItem};
use crate::selected_notes::Ranges;

const NO_NOTES: &str = "Only eighth notes and shorter ones have beams";
const NO_PARTNER: &str = "No notes next to each other here that can share a beam";

/// For the beam buttons and menu.
pub(crate) struct BeamStatus {
    /// The mode of all chosen notes, when they have the same.
    pub mode: Option<BeamMode>,
    pub can_beam: bool,
    pub beamed: bool,
}

impl EditorState {
    /// Beams of the selected notes, or of the note before the cursor.
    pub(crate) fn beam_status(&self) -> BeamStatus {
        let staves = &self.score.staves;
        let mut chosen = self.chosen_items();
        chosen.retain(|&(staff, i)| staves[staff].items[i].is_beamable());
        let mut modes = chosen.iter().map(|&(staff, i)| staves[staff].items[i].beam_mode());
        let mode = modes.next().filter(|first| modes.all(|m| m == *first));
        let mut beamed = false;
        for notes in chosen.chunk_by(|a, b| a.0 == b.0) {
            let in_beams = in_beams(&staves[notes[0].0]);
            beamed |= notes.iter().any(|(_, i)| in_beams.contains(i));
        }
        BeamStatus { mode, can_beam: !chosen.is_empty(), beamed }
    }
}

fn in_beams(staff: &Staff) -> HashSet<usize> {
    beamed_items(staff).into_iter().flatten().collect()
}

/// Selected notes that can have a beam, by staff.
fn beamable(score: &Score, ranges: &Ranges) -> Vec<(usize, Vec<usize>)> {
    let on_staff = |(staff, range): &(usize, std::ops::Range<usize>)| {
        let items = &score.staves[*staff].items;
        (*staff, range.clone().filter(|&i| items[i].is_beamable()).collect::<Vec<_>>())
    };
    ranges.iter().map(on_staff).filter(|(_, notes)| !notes.is_empty()).collect()
}

/// Takes the beams away when any selected note has one, and otherwise beams all that can be.
pub(crate) fn toggle(score: &mut Score, ranges: &Ranges) -> Result<(), &'static str> {
    let chosen = beamable(score, ranges);
    let beamed = chosen.iter().any(|(staff, notes)| {
        let in_beams = in_beams(&score.staves[*staff]);
        notes.iter().any(|i| in_beams.contains(i))
    });
    if beamed {
        return set(score, ranges, BeamMode::Flag);
    }
    if chosen.is_empty() {
        return Err(NO_NOTES);
    }
    let mut done = false;
    for (staff, notes) in chosen {
        done |= beam(&mut score.staves[staff], &notes);
    }
    if done { Ok(()) } else { Err(NO_PARTNER) }
}

/// `Join` puts the selected notes of a bar under one beam, `Break` starts a new beam at the first
/// one, and the others hold for every note.
pub(crate) fn set(score: &mut Score, ranges: &Ranges, mode: BeamMode) -> Result<(), &'static str> {
    let chosen = beamable(score, ranges);
    if chosen.is_empty() {
        return Err(NO_NOTES);
    }
    for (staff, notes) in chosen {
        let staff = &mut score.staves[staff];
        match mode {
            BeamMode::Auto | BeamMode::Flag => set_all(staff, &notes, mode),
            BeamMode::Break => set_all(staff, &notes[..1], mode),
            BeamMode::Join if notes.len() == 1 => set_all(staff, &notes, mode),
            BeamMode::Join => {
                set_all(staff, &notes, BeamMode::Auto);
                let pairs = pairs(&staff.items, &notes);
                let in_bar = |p: &&Pair| matches!(p.between, Between::Nothing | Between::Rests);
                let any_in_bar = pairs.iter().any(|p| in_bar(&p));
                for pair in pairs.iter().filter(|p| in_bar(p) || !any_in_bar) {
                    staff.items[pair.second].set_beam_mode(BeamMode::Join);
                }
            }
        }
    }
    Ok(())
}

fn set_all(staff: &mut Staff, notes: &[usize], mode: BeamMode) {
    notes.iter().for_each(|&i| staff.items[i].set_beam_mode(mode));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Between {
    Nothing,
    Rests,
    Barline,
}

struct Pair {
    first: usize,
    second: usize,
    between: Between,
}

/// Neighbouring notes that a beam can join. Grace notes are left out: they beam by themselves.
fn pairs(items: &[StaffItem], notes: &[usize]) -> Vec<Pair> {
    let main: Vec<usize> = notes.iter().copied().filter(|&i| !items[i].is_grace()).collect();
    main.windows(2).filter_map(|w| Some(Pair { first: w[0], second: w[1], between: between(items, w[0], w[1])? })).collect()
}

fn between(items: &[StaffItem], first: usize, second: usize) -> Option<Between> {
    let mut found = Between::Nothing;
    for item in &items[first + 1..second] {
        match item {
            StaffItem::Barline(_) | StaffItem::TimeSignature { .. } => found = Between::Barline,
            StaffItem::Rest(_) | StaffItem::Space(_) if found == Between::Nothing => found = Between::Rests,
            _ if !item.notes().is_empty() && !item.is_grace() => return None, // a longer note
            _ => {}
        }
    }
    Some(found)
}

/// Beams the notes, none of which has a beam. They go by the time signature first; a note that
/// is left over joins its neighbour in the bar. Only when that gives no beam at all, one goes over
/// rests and barlines. Returns whether there is a beam now.
fn beam(staff: &mut Staff, notes: &[usize]) -> bool {
    set_all(staff, notes, BeamMode::Auto);
    let mut done = in_beams(staff);
    let pairs = pairs(&staff.items, notes);
    for pair in pairs.iter().filter(|p| p.between == Between::Nothing) {
        if !(done.contains(&pair.first) && done.contains(&pair.second)) {
            staff.items[pair.second].set_beam_mode(BeamMode::Join);
            done.extend([pair.first, pair.second]);
        }
    }
    if notes.iter().any(|i| done.contains(i)) {
        return true;
    }
    for pair in &pairs {
        staff.items[pair.second].set_beam_mode(BeamMode::Join);
    }
    if let &[only] = notes {
        // It can still join the note before it, which isn't selected.
        let items = &staff.items;
        let before = (0..only).rev().find(|&i| !items[i].notes().is_empty() && !items[i].is_grace());
        let joins = before.is_some_and(|i| items[i].is_beamable() && between(items, i, only) == Some(Between::Nothing));
        if joins && !items[only].is_grace() {
            staff.items[only].set_beam_mode(BeamMode::Join);
        }
    }
    let done = in_beams(staff);
    notes.iter().any(|i| done.contains(i))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::EditorCommand::{self, *};
    use crate::model::{Duration, DurationBase, NoteEvent};
    use crate::selected_notes::tests::{editor, select, BAR};

    /// `8` and `4` are notes, `r` is an eighth rest, `g` a grace note and `|` a barline.
    fn tune(items: &str) -> EditorState {
        let length = |base| Duration { base, ..Duration::default() };
        let item = |c| match c {
            '|' => BAR,
            'r' => StaffItem::Rest(length(DurationBase::Eighth)),
            _ => StaffItem::Note(NoteEvent {
                duration: length(if c == '4' { DurationBase::Quarter } else { DurationBase::Eighth }),
                grace: c == 'g',
                ..NoteEvent::default()
            }),
        };
        editor(0, items.chars().map(item).collect())
    }

    /// Beams as lists of item numbers, counted from the first note.
    fn beams(ed: &EditorState) -> Vec<Vec<usize>> {
        let groups = beamed_items(&ed.score.staves[0]).into_iter();
        groups.map(|g| g.into_iter().map(|i| i - 3).collect()).collect()
    }

    fn after(ed: &mut EditorState, cmd: EditorCommand) -> Vec<Vec<usize>> {
        ed.apply(cmd);
        beams(ed)
    }

    const NONE: [Vec<usize>; 0] = [];

    #[test]
    fn b_unbeams_the_selection_and_then_beams_it() {
        let mut ed = tune("88888888|88884");
        let original = ed.score.clone();
        let all = [vec![0, 1, 2, 3], vec![4, 5, 6, 7], vec![9, 10, 11, 12]];
        assert_eq!(beams(&ed), all);
        select(&mut ed, 0, 14);
        assert_eq!(after(&mut ed, CycleBeamMode), NONE);
        let status = ed.status();
        assert!(status.has_selection && status.can_beam && !status.beamed);
        assert_eq!(after(&mut ed, CycleBeamMode), all);
        assert!(ed.score == original && ed.status().beamed);
        ed.apply(Undo);
        assert_eq!(after(&mut ed, Undo), all);
        assert!(!ed.status().can_undo);
    }

    #[test]
    fn a_mix_is_unbeamed_first() {
        let mut ed = tune("88888888");
        select(&mut ed, 0, 4);
        ed.apply(CycleBeamMode);
        select(&mut ed, 2, 4);
        assert_eq!(ed.status().beam_mode, None);
        assert_eq!(after(&mut ed, CycleBeamMode), [[6, 7]]);
        assert_eq!(after(&mut ed, CycleBeamMode), [vec![2, 3], vec![4, 5, 6, 7]]);
    }

    #[test]
    fn notes_the_meter_leaves_alone_join_their_neighbours() {
        // The eighths in the middle belong to different halves of the bar.
        let mut ed = tune("4r8844");
        assert_eq!(beams(&ed), NONE);
        select(&mut ed, 2, 2);
        assert_eq!(after(&mut ed, CycleBeamMode), [[2, 3]]);
        assert_eq!(after(&mut ed, CycleBeamMode), NONE);

        // One that is left over goes to the beam next to it.
        let mut ed = tune("4r8884");
        assert_eq!(beams(&ed), [[3, 4]]);
        select(&mut ed, 0, 6);
        assert_eq!(after(&mut ed, CycleBeamMode), NONE);
        assert_eq!(after(&mut ed, CycleBeamMode), [[2, 3, 4]]);
    }

    #[test]
    fn rests_and_barlines_are_only_crossed_when_nothing_else_is_possible() {
        let mut ed = tune("8r8");
        select(&mut ed, 0, 3);
        assert_eq!(after(&mut ed, CycleBeamMode), [[0, 2]]);
        let mut ed = tune("4448|8");
        select(&mut ed, 3, 3);
        assert_eq!(after(&mut ed, CycleBeamMode), [[3, 5]]);
        let mut ed = tune("88r8");
        select(&mut ed, 0, 4);
        ed.apply(CycleBeamMode);
        assert_eq!(after(&mut ed, CycleBeamMode), [[0, 1]]);
    }

    #[test]
    fn one_note_leaves_its_beam_and_comes_back() {
        let mut ed = tune("8888");
        select(&mut ed, 1, 1);
        assert_eq!(after(&mut ed, CycleBeamMode), [[2, 3]]);
        assert_eq!(after(&mut ed, CycleBeamMode), [[0, 1, 2, 3]]);
    }

    #[test]
    fn says_so_when_nothing_can_be_beamed() {
        for (items, count) in [("44", 2), ("848", 3), ("r", 1), ("8", 1)] {
            let mut ed = tune(items);
            select(&mut ed, 0, count);
            for cmd in [CycleBeamMode, CycleBeamMode] {
                assert_eq!(after(&mut ed, cmd), NONE);
                assert!(ed.status().notice.is_some() && !ed.status().can_undo, "{items}");
            }
        }
    }

    #[test]
    fn the_menu_sets_all_selected_notes() {
        let mut ed = tune("88888888|88");
        select(&mut ed, 0, 11);
        assert_eq!(after(&mut ed, SetBeamMode { mode: BeamMode::Join }), [vec![0, 1, 2, 3, 4, 5, 6, 7], vec![9, 10]]);
        assert_eq!(after(&mut ed, SetBeamMode { mode: BeamMode::Flag }), NONE);
        assert_eq!(after(&mut ed, SetBeamMode { mode: BeamMode::Auto }).len(), 3);
        select(&mut ed, 2, 2);
        assert_eq!(after(&mut ed, SetBeamMode { mode: BeamMode::Break })[..2], [[0, 1], [2, 3]]);
        assert!(ed.status().has_selection);
    }

    #[test]
    fn grace_notes_beam_among_themselves() {
        let mut ed = tune("8gg8");
        let both = [vec![0, 3], vec![1, 2]];
        assert_eq!(beams(&ed), both);
        select(&mut ed, 0, 4);
        assert_eq!(after(&mut ed, CycleBeamMode), NONE);
        assert_eq!(after(&mut ed, CycleBeamMode), both);
    }
}
