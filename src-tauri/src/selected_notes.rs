//! Changing all selected notes at once: transposing them, and giving them a duration, ties or
//! articulations with the keys that otherwise choose those for the next note. The key for
//! slurs also changes the note after the cursor when nothing is selected. Accidentals are in
//! `accidentals.rs`, and beams in `selected_beams.rs`.

use std::collections::HashMap;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::accidentals;
use crate::editor::{EditorCommand, EditorState};
use crate::mixer::plays_drums;
use crate::selected_beams;
use crate::slurs::is_slurred;
use crate::tuplets;
use crate::model::{
    key_signature_accidentals, midi_for_step, Accidental, Articulations, ClefType, Duration,
    DurationBase, NoteEvent, Score, Staff, StaffItem,
};

/// How far to move notes; negative is down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Interval {
    /// By the same distance for every note.
    Semitones(i32),
    /// Along the notes of the key, so a third can come out major or minor. 7 is an octave.
    Steps(i32),
}

pub(crate) type Ranges = Vec<(usize, Range<usize>)>;

impl EditorState {
    /// Whether `cmd` changes the selected notes instead of what is entered next.
    pub fn changes_selected_notes(&self, cmd: &EditorCommand) -> bool {
        let applies = matches!(
            cmd,
            EditorCommand::Transpose { .. }
                | EditorCommand::SetDurationBase { .. }
                | EditorCommand::ToggleShortest
                | EditorCommand::ToggleDot
                | EditorCommand::ToggleDoubleDot
                | EditorCommand::ToggleTuplet { .. }
                | EditorCommand::ToggleStaccato
                | EditorCommand::ToggleAccent
                | EditorCommand::ToggleTenuto
                | EditorCommand::ToggleSlur
                | EditorCommand::ToggleTie
                | EditorCommand::SetBeamMode { .. }
                | EditorCommand::CycleBeamMode
        );
        // At a ghost note, an accidental is for the note that Ctrl+Enter adds there.
        let for_ghost = || self.ghost_in_chord().is_some();
        let accidental =
            matches!(cmd, EditorCommand::ToggleAccidental { .. } | EditorCommand::CycleDoubleAccidental);
        if self.selection.as_ref().is_some_and(|s| !s.is_empty()) {
            return applies || accidental && !for_ghost();
        }
        *cmd == EditorCommand::ToggleSlur && self.next_note().is_some()
    }

    /// Runs a command for which `changes_selected_notes` holds. Items only change in place, so
    /// the selection stays, ready for the next change.
    pub(crate) fn change_selected_notes(&mut self, cmd: &EditorCommand) {
        if let (&EditorCommand::Transpose { by }, Some(_)) = (cmd, self.picked_note()) {
            self.move_picked(by);
            return;
        }
        let selection = self.selection.as_ref().filter(|s| !s.is_empty());
        let ranges: Ranges = match (selection, self.next_note()) {
            (Some(selection), _) => {
                let staves = 0..self.score.staves.len();
                staves.filter_map(|s| Some((s, selection.on_staff(s)?))).collect()
            }
            (None, Some(item)) => vec![(self.cursor.staff_index, item..item + 1)],
            (None, None) => return,
        };
        let picked = self.picked_note().map(|(_, _, head)| head);
        let mut score = self.score.clone();
        if let EditorCommand::ToggleTuplet { notes } = *cmd {
            match tuplets::toggle(&mut score, &ranges, notes) {
                Err(why) => self.notice = Some(why),
                Ok(()) => self.keep_changed(score),
            }
            return;
        }
        let done = match *cmd {
            EditorCommand::ToggleAccidental { accidental } => {
                accidentals::toggle(&mut score, &ranges, picked, accidental)
            }
            EditorCommand::CycleDoubleAccidental => accidentals::cycle_double(&mut score, &ranges, picked),
            EditorCommand::ToggleTie => toggle_ties(&mut score, &ranges, picked),
            EditorCommand::CycleBeamMode => selected_beams::toggle(&mut score, &ranges),
            EditorCommand::SetBeamMode { mode } => selected_beams::set(&mut score, &ranges, mode),
            EditorCommand::Transpose { by } => transpose(&mut score, &ranges, by, None),
            EditorCommand::ToggleStaccato => toggle_mark(&mut score, &ranges, |a| &mut a.staccato),
            EditorCommand::ToggleAccent => toggle_mark(&mut score, &ranges, |a| &mut a.accent),
            EditorCommand::ToggleTenuto => toggle_mark(&mut score, &ranges, |a| &mut a.tenuto),
            EditorCommand::ToggleSlur => toggle_slurs(&mut score, &ranges),
            _ => set_durations(&mut score, &ranges, cmd),
        };
        match done {
            Err(why) => self.notice = Some(why.into()),
            Ok(()) => self.keep_changed(score),
        }
    }

    fn keep_changed(&mut self, score: Score) {
        if score != self.score {
            self.push_undo();
            self.score = score;
            self.dirty = true;
        }
    }

    /// Staff and item of the note or chord to hear after `cmd`, just applied, moved the selected
    /// notes or changed their accidentals: the first of them, on the staff with the cursor if
    /// there is one. `None` when `cmd` did neither.
    pub fn repitched_item(&self, cmd: &EditorCommand) -> Option<(usize, usize)> {
        let moves = matches!(cmd, EditorCommand::Transpose { .. });
        let accidental =
            matches!(cmd, EditorCommand::ToggleAccidental { .. } | EditorCommand::CycleDoubleAccidental);
        // An accidental can also be for the next note, or for the ghost note in a chord.
        if !(moves || accidental) || !self.changes_selected_notes(cmd) || self.notice.is_some() {
            return None;
        }
        let selection = self.selection.as_ref()?;
        let here = self.cursor.staff_index;
        std::iter::once(here).chain((0..self.score.staves.len()).filter(|&s| s != here)).find_map(|s| {
            let staff = &self.score.staves[s];
            if moves && plays_drums(&staff.instrument) {
                return None; // these stay where they are
            }
            let item = selection.on_staff(s)?.find(|&i| !staff.items[i].notes().is_empty())?;
            Some((s, item))
        })
    }
}

fn selected<'a>(score: &'a mut Score, ranges: &'a Ranges) -> impl Iterator<Item = &'a mut StaffItem> {
    let staves = score.staves.iter_mut().enumerate();
    staves.flat_map(move |(index, staff)| {
        let range = ranges.iter().find(|(s, _)| *s == index).map_or(0..0, |(_, r)| r.clone());
        staff.items[range].iter_mut()
    })
}

pub(crate) fn notes_mut(item: &mut StaffItem) -> &mut [NoteEvent] {
    match item {
        StaffItem::Note(note) => std::slice::from_mut(note),
        StaffItem::Chord(notes) => notes,
        _ => &mut [],
    }
}

/// Adds an articulation to every note, or takes it away when they all have it.
fn toggle_mark(
    score: &mut Score,
    ranges: &Ranges,
    mark: fn(&mut Articulations) -> &mut bool,
) -> Result<(), &'static str> {
    let mut marks: Vec<&mut bool> = selected(score, ranges)
        .flat_map(notes_mut)
        .map(|note| mark(&mut note.articulations))
        .collect();
    if marks.is_empty() {
        return Err("There are no notes in the selection");
    }
    let on = !marks.iter().all(|m| **m);
    marks.iter_mut().for_each(|m| **m = on);
    Ok(())
}

/// Puts one slur over the selected notes of each staff, or takes it away when it is there. A note
/// on its own is slurred to the next one.
fn toggle_slurs(score: &mut Score, ranges: &Ranges) -> Result<(), &'static str> {
    let notes_in = |(staff, range): &(usize, Range<usize>)| -> Vec<(usize, usize)> {
        let items = &score.staves[*staff].items;
        range.clone().filter(|&i| !items[i].notes().is_empty()).map(|i| (*staff, i)).collect()
    };
    let staves: Vec<_> = ranges.iter().map(notes_in).collect();
    // Each note is slurred to the next, so the last one stays as it is.
    let mut starts: Vec<_> = staves.iter().flat_map(|notes| notes.split_last().map_or(&[][..], |(_, n)| n)).collect();
    if starts.is_empty() {
        starts = staves.iter().flatten().collect();
    }
    if starts.is_empty() {
        return Err("There are no notes in the selection");
    }
    let on = !starts.iter().all(|&&(staff, i)| is_slurred(&score.staves[staff].items[i]));
    for &(staff, i) in starts {
        notes_mut(&mut score.staves[staff].items[i]).iter_mut().for_each(|n| n.slur = on);
    }
    Ok(())
}

/// Ties the selected notes of each staff to the next ones on the same line or space, or takes
/// those ties away when they are all there. A note on its own is tied to the note after it. With
/// `only`, just that note of the chord counts.
fn toggle_ties(score: &mut Score, ranges: &Ranges, only: Option<usize>) -> Result<(), &'static str> {
    let mut ties: Vec<(usize, usize, usize)> = Vec::new();
    for (staff, range) in ranges {
        let items = &score.staves[*staff].items;
        let is_main = |i: &usize| !items[*i].notes().is_empty() && !items[*i].is_grace();
        let selected: Vec<usize> = range.clone().filter(is_main).collect();
        let starts = if selected.len() > 1 { &selected[..selected.len() - 1] } else { &selected[..] };
        for &i in starts {
            // Not across a rest
            let next = items[i + 1..].iter().find(|item| {
                matches!(item, StaffItem::Rest(_) | StaffItem::Space(_)) || !item.notes().is_empty() && !item.is_grace()
            });
            let ends = next.map_or(&[][..], |item| item.notes());
            for (head, note) in items[i].notes().iter().enumerate() {
                let same = |n: &NoteEvent| n.pos == note.pos && (n.accidental.is_none() || n.accidental == note.accidental);
                if only.map_or(true, |o| o == head) && (note.tie || ends.iter().any(same)) {
                    ties.push((*staff, i, head));
                }
            }
        }
    }
    if ties.is_empty() {
        return Err("No note after it on the same line or space to tie to");
    }
    let on = !ties.iter().all(|&(staff, i, head)| score.staves[staff].items[i].notes()[head].tie);
    for (staff, i, head) in ties {
        notes_mut(&mut score.staves[staff].items[i])[head].tie = on;
    }
    Ok(())
}

/// Changes the duration of notes and rests. Grace notes have their own, so they only change when
/// nothing else is selected.
fn set_durations(score: &mut Score, ranges: &Ranges, cmd: &EditorCommand) -> Result<(), &'static str> {
    let mut graces = Vec::new();
    let mut others = Vec::new();
    for item in selected(score, ranges) {
        let list = if item.is_grace() { &mut graces } else { &mut others };
        match item {
            StaffItem::Rest(duration) | StaffItem::Space(duration) => list.push(duration),
            item => list.extend(notes_mut(item).iter_mut().map(|n| &mut n.duration)),
        }
    }
    let mut durations: Vec<&mut Duration> = if others.is_empty() { graces } else { others };
    if durations.is_empty() {
        return Err("There are no notes or rests in the selection");
    }
    let all = |test: fn(&Duration) -> bool| durations.iter().all(|d| test(d));
    let change: Box<dyn Fn(&mut Duration)> = match *cmd {
        EditorCommand::SetDurationBase { base } => Box::new(move |d| (d.base, d.dots) = (base, 0)),
        EditorCommand::ToggleShortest => {
            let shortest = all(|d| d.base == DurationBase::ThirtySecond);
            let base = if shortest { DurationBase::SixtyFourth } else { DurationBase::ThirtySecond };
            Box::new(move |d| (d.base, d.dots) = (base, 0))
        }
        EditorCommand::ToggleDot => {
            let dots = if all(|d| d.dots == 1) { 0 } else { 1 };
            Box::new(move |d| d.dots = dots)
        }
        EditorCommand::ToggleDoubleDot => {
            let dots = if all(|d| d.dots == 2) { 0 } else { 2 };
            Box::new(move |d| d.dots = dots)
        }
        _ => return Ok(()),
    };
    durations.iter_mut().for_each(|d| change(d));
    Ok(())
}

/// A pitch as written: a line or space (C0 = 0) and how far it is raised.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pitch {
    pub step: i32,
    pub alter: i8,
}

impl Pitch {
    fn midi(self) -> i32 {
        midi_for_step(self.step, self.alter)
    }
}

/// Follows a staff the way a player reads it, to know what a note without a sign sounds like.
/// The same rules as in `playback.rs`, but in written order.
pub(crate) struct Reader {
    clef: ClefType,
    key: [i8; 7],
    /// Signs in this bar, each for its own line or space.
    bar: HashMap<i32, i8>,
    /// Notes tied to the next: step -> (item, notehead, alteration).
    ties: HashMap<i32, (usize, usize, i8)>,
}

impl Reader {
    pub fn new() -> Self {
        Self { clef: ClefType::Treble, key: [0; 7], bar: HashMap::new(), ties: HashMap::new() }
    }

    pub fn reach(&mut self, item: &StaffItem) {
        match item {
            StaffItem::Clef(clef) => self.clef = *clef,
            StaffItem::KeySignature(fifths) => self.key = key_signature_accidentals(*fifths),
            StaffItem::Barline(_) => self.bar.clear(),
            StaffItem::Rest(_) | StaffItem::Space(_) => self.ties.clear(),
            _ => {}
        }
    }

    fn in_key(&self, step: i32) -> i8 {
        self.key[step.rem_euclid(7) as usize]
    }

    /// What a note without a sign is altered by.
    pub fn implied(&self, step: i32) -> i8 {
        let tied = self.ties.get(&step).map(|(_, _, alter)| *alter);
        tied.or(self.bar.get(&step).copied()).unwrap_or(self.in_key(step))
    }

    /// Goes on past the notes of an item with the given pitches.
    pub fn pass(&mut self, item: &StaffItem, index: usize, pitches: &[Pitch]) {
        let notes = item.notes();
        if notes.is_empty() {
            return;
        }
        if !item.is_grace() {
            self.ties.clear();
        }
        for (head, (note, pitch)) in notes.iter().zip(pitches).enumerate() {
            if note.accidental.is_some() {
                self.bar.insert(pitch.step, pitch.alter);
            }
            if note.tie {
                self.ties.insert(pitch.step, (index, head, pitch.alter));
            }
        }
    }
}

/// How a staff sounds before its notes change. Pitches and reminders are by item and notehead.
#[derive(Default)]
pub(crate) struct Reading {
    pub pitches: Vec<Vec<Pitch>>,
    /// Signs that say what would be so without them. They were put there as a reminder.
    pub reminders: Vec<Vec<bool>>,
    /// Both ends of each tie, as item and notehead.
    pub tied: Vec<((usize, usize), (usize, usize))>,
}

/// Reads a staff. `visit` gets each item's pitches and reminders, to change what is kept of them.
pub(crate) fn read_staff(
    staff: &Staff,
    mut visit: impl FnMut(&Reader, usize, &mut Vec<Pitch>, &mut Vec<bool>) -> Result<(), &'static str>,
) -> Result<Reading, &'static str> {
    let mut reader = Reader::new();
    let mut reading = Reading::default();
    for (index, item) in staff.items.iter().enumerate() {
        reader.reach(item);
        let mut pitches = Vec::new();
        let mut reminders = Vec::new();
        for (head, note) in item.notes().iter().enumerate() {
            let step = reader.clef.center_diatonic_step() + note.pos;
            let implied = reader.implied(step);
            let alter = note.accidental.map_or(implied, Accidental::semitones);
            pitches.push(Pitch { step, alter });
            reminders.push(note.accidental.is_some() && alter == implied);
            if let Some(&(from, from_head, _)) = reader.ties.get(&step).filter(|t| t.2 == alter) {
                reading.tied.push(((from, from_head), (index, head)));
            }
        }
        reader.pass(item, index, &pitches);
        visit(&reader, index, &mut pitches, &mut reminders)?;
        reading.pitches.push(pitches);
        reading.reminders.push(reminders);
    }
    Ok(reading)
}

/// Moves the selected notes. Every other note keeps its sound: where a sign that applied to it
/// moved away or a new one gets in its way, it gets or loses a sign of its own. With `only`, just
/// that note of each chord moves.
pub(crate) fn transpose(
    score: &mut Score,
    ranges: &[(usize, Range<usize>)],
    by: Interval,
    only: Option<usize>,
) -> Result<(), &'static str> {
    let by = match by {
        Interval::Semitones(n) if n % 12 == 0 => Interval::Steps(n / 12 * 7),
        by => by,
    };
    let (mut moved, mut drums) = (false, false);
    for (index, range) in ranges {
        let staff = &mut score.staves[*index];
        if plays_drums(&staff.instrument) {
            drums |= staff.items[range.clone()].iter().any(|i| !i.notes().is_empty());
            continue;
        }
        moved |= transpose_staff(staff, range, by, only)?;
    }
    match (moved, drums) {
        (true, _) => Ok(()),
        (false, true) => Err("Drum notes can't be transposed"),
        (false, false) => Err("There are no notes in the selection"),
    }
}

/// Returns whether there were notes to move.
fn transpose_staff(
    staff: &mut Staff,
    range: &Range<usize>,
    by: Interval,
    only: Option<usize>,
) -> Result<bool, &'static str> {
    let mut moved = false;
    let Reading { pitches, reminders, tied } = read_staff(staff, |reader, index, pitches, reminders| {
        let moves = range.contains(&index) && reader.clef != ClefType::Percussion && !pitches.is_empty();
        if !moves {
            return Ok(());
        }
        moved = true;
        let moving = only.map_or(0..pitches.len(), |head| head..head + 1);
        let new = match by {
            Interval::Steps(steps) => {
                pitches[moving.clone()].iter().map(|p| along_key(reader, *p, steps)).collect()
            }
            Interval::Semitones(n) => {
                reminders[moving.clone()].fill(false);
                spell(reader, &pitches[moving.clone()], n)
            }
        };
        pitches.splice(moving, new);
        let sounds = |p: &Pitch| p.midi() + i32::from(staff.transposition);
        if !pitches.iter().all(|p| (0..=127).contains(&p.midi()) && (0..=127).contains(&sounds(p))) {
            return Err("Not transposed: some notes would be too high or too low to play");
        }
        Ok(())
    })?;

    // A tie between notes that are now different would look like a slur.
    for ((from, from_head), (to, to_head)) in tied {
        if pitches[from][from_head] != pitches[to][to_head] {
            notes_mut(&mut staff.items[from])[from_head].tie = false;
        }
    }

    let mut reader = Reader::new();
    for (index, item) in staff.items.iter_mut().enumerate() {
        reader.reach(item);
        let center = reader.clef.center_diatonic_step();
        for (head, note) in notes_mut(item).iter_mut().enumerate() {
            let pitch = pitches[index][head];
            note.pos = pitch.step - center;
            let needed = reader.implied(pitch.step) != pitch.alter;
            note.accidental = (needed || reminders[index][head]).then(|| sign(pitch.alter));
        }
        reader.pass(item, index, &pitches[index]);
    }
    Ok(moved)
}

pub(crate) fn sign(alter: i8) -> Accidental {
    match alter {
        i8::MIN..=-2 => Accidental::DoubleFlat,
        -1 => Accidental::Flat,
        0 => Accidental::Natural,
        1 => Accidental::Sharp,
        _ => Accidental::DoubleSharp,
    }
}

/// Moves a pitch along the key. A note outside the key stays as far outside it.
fn along_key(reader: &Reader, pitch: Pitch, steps: i32) -> Pitch {
    let outside = pitch.alter - reader.in_key(pitch.step);
    let step = pitch.step.saturating_add(steps.clamp(-100, 100));
    // An octave is always exact; other steps can't go beyond double signs.
    Pitch { step, alter: (reader.in_key(step) + outside).clamp(-2, 2) }
}

/// Lines and spaces that intervals of 0 to 11 semitones cover, such as 2 for a minor third.
const INTERVAL_STEPS: [i32; 12] = [0, 1, 1, 2, 2, 3, 3, 4, 5, 5, 6, 6];

/// Moves a note or chord by `semitones` and picks how to write it. Notes of the key come first,
/// then naturals, then what the interval asks for. A single semitone is a sharp upwards and a
/// flat downwards. Notes of a chord never share a line or space.
fn spell(reader: &Reader, pitches: &[Pitch], semitones: i32) -> Vec<Pitch> {
    let semitones = semitones.clamp(-127, 127);
    let (octaves, rest) = (semitones.abs() / 12, semitones.abs() % 12);
    let interval = (octaves * 7 + INTERVAL_STEPS[rest as usize]) * semitones.signum();
    let cost = |from: &Pitch, to: &Pitch| match to.alter {
        alter if alter == reader.in_key(to.step) => 0,
        0 => 1,
        -2 | 2 => 20,
        _ if semitones.abs() > 1 && to.step == from.step + interval => 2,
        alter if i32::from(alter) == semitones.signum() => 3,
        _ => 4,
    };
    // For each note, every way to write it with the cheapest way to write the notes below it.
    let mut ways: Vec<(u32, Vec<Pitch>)> = vec![(0, Vec::new())];
    for from in pitches {
        let midi = from.midi() + semitones;
        let near = from.step + interval;
        let options = (near - 3..=near + 3).flat_map(|step| (-2..=2).map(move |alter| Pitch { step, alter }));
        let next: Vec<_> = options
            .filter(|to| to.midi() == midi)
            .filter_map(|to| {
                let below = ways.iter().filter(|(_, w)| w.last().map_or(true, |p| p.step < to.step));
                let (total, written) = below.min_by_key(|(total, _)| *total)?;
                let mut written = written.clone();
                written.push(to);
                Some((total + cost(from, &to), written))
            })
            .collect();
        ways = next;
    }
    let best = ways.into_iter().min_by_key(|(total, _)| *total);
    // Moving the chord as it is written is always possible, if need be with double signs.
    best.map_or_else(|| shifted(pitches, semitones, interval), |(_, written)| written)
}

fn shifted(pitches: &[Pitch], semitones: i32, interval: i32) -> Vec<Pitch> {
    let shift = |p: &Pitch| {
        let step = p.step + interval;
        let alter = p.midi() + semitones - midi_for_step(step, 0);
        Pitch { step, alter: alter.clamp(-2, 2) as i8 }
    };
    pitches.iter().map(shift).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::mixer::with_instrument;
    use crate::model::{pitch_name, BarlineType, Voice};
    use crate::playback::{audition, build_timeline};
    use crate::selection::Extent;
    use Interval::{Semitones, Steps};

    pub(crate) const BAR: StaffItem = StaffItem::Barline(BarlineType::Single);

    /// A quarter note written as in `F4`, `F#4`, `Fn4` or `Fb4`, on the treble staff.
    pub(crate) fn n(name: &str) -> StaffItem {
        StaffItem::Note(event(name))
    }

    fn event(name: &str) -> NoteEvent {
        let (letter, rest) = name.split_at(1);
        let (signs, octave) = rest.split_at(rest.len() - 1);
        let accidental = match signs {
            "" => None,
            "#" => Some(Accidental::Sharp),
            "b" => Some(Accidental::Flat),
            "n" => Some(Accidental::Natural),
            "x" => Some(Accidental::DoubleSharp),
            _ => Some(Accidental::DoubleFlat),
        };
        let step = octave.parse::<i32>().unwrap() * 7 + "CDEFGAB".find(letter).unwrap() as i32;
        NoteEvent { pos: step - ClefType::Treble.center_diatonic_step(), accidental, ..NoteEvent::default() }
    }

    pub(crate) fn chord(names: &str) -> StaffItem {
        StaffItem::Chord(names.split(' ').map(event).collect())
    }

    pub(crate) fn tied(name: &str) -> StaffItem {
        StaffItem::Note(NoteEvent { tie: true, ..event(name) })
    }

    pub(crate) fn editor(fifths: i8, items: Vec<StaffItem>) -> EditorState {
        let mut score = Score::new_starter();
        score.staves[0].items[1] = StaffItem::KeySignature(fifths);
        score.staves[0].items.extend(items);
        let mut ed = EditorState::new();
        ed.load_score(score, None);
        ed
    }

    /// Selects `count` items after passing `skip`.
    pub(crate) fn select(ed: &mut EditorState, skip: usize, count: usize) {
        ed.apply(EditorCommand::JumpStaffStart);
        for _ in 0..skip {
            let items = &ed.score.staves[ed.cursor.staff_index].items;
            ed.cursor.item_index = crate::hairpins::skip_marks(items, ed.cursor.item_index + 1);
        }
        (0..count).for_each(|_| ed.apply(EditorCommand::Extend { to: Extent::Right }));
    }

    pub(crate) fn written(ed: &EditorState) -> String {
        let name = |note: &NoteEvent| {
            let name = pitch_name(ClefType::Treble, note.pos, note.accidental);
            let natural = note.accidental == Some(Accidental::Natural);
            let name = if natural { format!("{}n{}", &name[..1], &name[1..]) } else { name };
            if note.tie { name + "~" } else { name }
        };
        let item = |item: &StaffItem| match item {
            StaffItem::Barline(_) => "|".to_string(),
            item => item.notes().iter().map(name).collect::<Vec<_>>().join("+"),
        };
        ed.score.staves[0].items[3..].iter().map(item).collect::<Vec<_>>().join(" ")
    }

    fn moved(fifths: i8, items: Vec<StaffItem>, by: Interval) -> String {
        let mut ed = editor(fifths, items);
        ed.apply(EditorCommand::SelectAll);
        ed.apply(EditorCommand::Transpose { by });
        written(&ed)
    }

    fn keys(ed: &EditorState) -> Vec<u8> {
        build_timeline(&ed.score).events.iter().filter(|e| e.velocity > 0).map(|e| e.key).collect()
    }

    /// Staff, item and pitches heard after moving the selection.
    fn heard(ed: &mut EditorState, by: Interval) -> Option<(usize, usize, Vec<u8>)> {
        heard_after(ed, EditorCommand::Transpose { by })
    }

    fn heard_after(ed: &mut EditorState, cmd: EditorCommand) -> Option<(usize, usize, Vec<u8>)> {
        ed.apply(cmd.clone());
        let (staff, item) = ed.repitched_item(&cmd)?;
        Some((staff, item, audition(&ed.score, staff, item)?.keys().to_vec()))
    }

    #[test]
    fn a_moved_note_or_chord_is_heard_where_it_is_now() {
        let mut ed = editor(1, vec![n("E4"), chord("E4 G4"), n("C5")]);
        select(&mut ed, 1, 1);
        assert_eq!(heard(&mut ed, Steps(1)), Some((0, 4, vec![66, 69]))); // F sharp from the key
        assert_eq!(heard(&mut ed, Semitones(-1)), Some((0, 4, vec![65, 68])));
        assert_eq!(ed.repitched_item(&EditorCommand::ToggleDot), None);

        // Of several notes, the first; with one note of a chord picked, the whole chord.
        select(&mut ed, 0, 3);
        assert_eq!(heard(&mut ed, Steps(7)), Some((0, 3, vec![76])));
        let mut ed = editor(0, vec![chord("E4 G4")]);
        select(&mut ed, 0, 1);
        ed.apply(EditorCommand::MoveDown);
        assert_eq!(heard(&mut ed, Steps(1)), Some((0, 3, vec![64, 69])));
    }

    #[test]
    fn an_accidental_on_a_selected_note_is_heard() {
        let press = |ed: &mut EditorState, accidental| {
            heard_after(ed, EditorCommand::ToggleAccidental { accidental }).map(|(_, _, keys)| keys)
        };
        let mut ed = editor(1, vec![n("F4"), chord("E4 G4")]);
        ed.apply(EditorCommand::JumpStaffEnd);
        assert_eq!(press(&mut ed, Accidental::Flat), None); // for the next note
        select(&mut ed, 0, 1);
        assert_eq!(press(&mut ed, Accidental::Flat), Some(vec![64]));
        assert_eq!(press(&mut ed, Accidental::Flat), Some(vec![66])); // back to the key
        assert_eq!(heard_after(&mut ed, EditorCommand::CycleDoubleAccidental), Some((0, 3, vec![67])));

        select(&mut ed, 1, 1);
        ed.apply(EditorCommand::MoveUp);
        assert_eq!(press(&mut ed, Accidental::Flat), Some(vec![63, 67]));
        ed.apply(EditorCommand::MoveUp);
        assert_eq!(press(&mut ed, Accidental::Sharp), None); // for the ghost note
    }

    #[test]
    fn nothing_is_heard_when_no_note_moved() {
        let mut ed = editor(0, vec![n("C4")]);
        ed.apply(EditorCommand::JumpStaffEnd);
        assert_eq!(heard(&mut ed, Steps(1)), None); // nothing selected
        select(&mut ed, 0, 1);
        assert_eq!(heard(&mut ed, Steps(70)), None); // too high

        // Drum notes stay, so a staff that did move is heard instead.
        let drums = with_instrument(&ed.score.staves[0].instrument, 0, 0, true);
        ed.score.staves[0].instrument = drums;
        assert_eq!(heard(&mut ed, Steps(1)), None);
        ed.score.staves[1].items.push(n("C4"));
        ed.apply(EditorCommand::SelectAll);
        assert_eq!(heard(&mut ed, Steps(1)).map(|(staff, ..)| staff), Some(1));
    }

    #[test]
    fn steps_stay_in_the_key() {
        let tune = || vec![n("G4"), n("A4"), n("F4"), chord("G4 B4")];
        assert_eq!(moved(1, tune(), Steps(1)), "A4 B4 G4 A4+C5");
        assert_eq!(moved(1, tune(), Steps(-7)), "G3 A3 F3 G3+B3");
        // A raised note stays raised, and one lowered from the key stays lowered.
        assert_eq!(moved(1, vec![n("C#5"), n("C5"), n("Fn4")], Steps(1)), "D#5 D5 Gb4");
    }

    #[test]
    fn semitones_are_exact_and_easy_to_read() {
        let up = |items, by| moved(0, items, Semitones(by));
        assert_eq!(up(vec![n("C4"), n("E4"), n("G4")], 1), "C#4 F4 G#4");
        assert_eq!(up(vec![n("C4"), n("E4"), n("G4")], -1), "B3 Eb4 Gb4");
        // Larger intervals are written as such: a minor third over C is E flat, not D sharp.
        assert_eq!(up(vec![n("C4"), n("E4"), n("G4")], 3), "Eb4 G4 Bb4");
        assert_eq!(up(vec![n("C4"), n("E4"), n("G4")], 4), "E4 G#4 B4");
        assert_eq!(up(vec![n("C#4"), n("Eb4")], 12), "C#5 Eb5");
        // Neighbours in a chord keep lines of their own.
        assert_eq!(up(vec![chord("E4 F4")], 1), "F4+Gb4");
        assert_eq!(up(vec![chord("E4 F4")], -1), "D#4+E4");
        // Signs that come from the key are taken into account.
        assert_eq!(moved(2, vec![n("F4"), n("C5")], Semitones(1)), "G4 D5");
        assert_eq!(moved(-3, vec![n("D4"), n("E4")], Semitones(1)), "E4 En4");
    }

    #[test]
    fn every_pitch_moves_by_the_same_amount_in_every_key() {
        for fifths in -7..=7 {
            for by in (-14..=14).filter(|by| *by != 0) {
                let mut items: Vec<_> =
                    ["C#4", "C4", "Eb4", "Fn4", "F4", "Gx4", "Bbb4", "B4"].map(n).to_vec();
                items.extend([BAR, n("C4"), chord("E4 F#4 G4 Ab4"), n("F4"), n("E4")]);
                let mut ed = editor(fifths, items);
                // Only up to the last two notes, which must not change.
                select(&mut ed, 0, 11);
                let before = keys(&ed);
                ed.apply(EditorCommand::Transpose { by: Semitones(by) });
                let after = keys(&ed);
                let kept = before.len() - 2;
                let mut wanted: Vec<_> = before[..kept].iter().map(|k| (*k as i32 + by) as u8).collect();
                wanted.extend(&before[kept..]);
                assert_eq!(after, wanted, "{by} semitones in key {fifths}: {}", written(&ed));
            }
        }
    }

    #[test]
    fn other_notes_keep_their_sound() {
        let mut ed = editor(0, vec![n("F4"), n("F4"), n("F4"), BAR, n("F4")]);
        select(&mut ed, 1, 1);
        ed.apply(EditorCommand::Transpose { by: Semitones(1) });
        assert_eq!(written(&ed), "F4 F#4 Fn4 | F4");
        // The natural goes again when nothing needs it.
        ed.apply(EditorCommand::Transpose { by: Semitones(1) });
        assert_eq!(written(&ed), "F4 G4 F4 | F4");

        // A sign that moves away is written at the note that relied on it. Reminders stay.
        let mut ed = editor(0, vec![n("F#4"), n("F4"), BAR, n("Fn4")]);
        select(&mut ed, 0, 1);
        ed.apply(EditorCommand::Transpose { by: Steps(1) });
        assert_eq!(written(&ed), "G#4 F#4 | Fn4");
    }

    #[test]
    fn ties_move_together_or_go() {
        let items = || vec![tied("F#4"), BAR, n("F4"), n("F4")];
        assert_eq!(moved(0, items(), Steps(1)), "G#4~ | G4 G4");
        let mut ed = editor(0, items());
        select(&mut ed, 0, 1);
        ed.apply(EditorCommand::Transpose { by: Steps(1) });
        assert_eq!(written(&ed), "G#4 | F#4 Fn4");
    }

    #[test]
    fn transposing_undoes_at_once_and_keeps_the_selection() {
        let mut ed = editor(0, vec![n("C4"), n("D4")]);
        let original = ed.score.clone();
        ed.apply(EditorCommand::Transpose { by: Steps(1) });
        assert!(ed.status().notice.is_some() && !ed.dirty);
        ed.apply(EditorCommand::SelectAll);
        ed.apply(EditorCommand::Transpose { by: Semitones(99) });
        assert!(ed.status().notice.is_some() && !ed.dirty);
        ed.apply(EditorCommand::Transpose { by: Steps(1) });
        ed.apply(EditorCommand::Transpose { by: Steps(1) });
        assert_eq!(written(&ed), "E4 F4");
        assert!(ed.status().has_selection);
        ed.apply(EditorCommand::Undo);
        ed.apply(EditorCommand::Undo);
        assert_eq!(ed.score, original);
        assert!(!ed.status().can_undo);
    }

    #[test]
    fn drums_stay_where_they_are() {
        let mut ed = editor(0, vec![n("C4")]);
        let staff = &mut ed.score.staves[0];
        staff.instrument = with_instrument(&staff.instrument, 0, 0, true);
        ed.apply(EditorCommand::SelectAll);
        ed.apply(EditorCommand::Transpose { by: Steps(1) });
        assert_eq!(written(&ed), "C4");
        assert!(ed.status().notice.unwrap().contains("Drum"));
    }

    #[test]
    fn durations_change_together() {
        let grace = StaffItem::Note(NoteEvent { grace: true, ..event("C4") });
        let rest = StaffItem::Rest(Duration { dots: 1, ..Duration::default() });
        let mut ed = editor(0, vec![n("C4"), grace, chord("C4 E4"), rest, BAR, n("D4")]);
        let entry = ed.entry;
        select(&mut ed, 0, 5);
        let lengths = |ed: &EditorState| -> Vec<(DurationBase, u8, bool)> {
            let items = ed.score.staves[0].items[3..].iter();
            let durations = items.filter_map(|i| match i {
                StaffItem::Rest(d) => Some(*d),
                item => item.notes().last().map(|n| n.duration),
            });
            durations.map(|d| (d.base, d.dots, d.tuplet.is_some())).collect()
        };
        use DurationBase::*;
        let quarter = (Quarter, 0, false);
        let expect = |d| vec![d, quarter, d, d, quarter]; // not the grace note or the last one
        ed.apply(EditorCommand::ToggleDot); // the rest has one already
        assert_eq!(lengths(&ed), expect((Quarter, 1, false)));
        ed.apply(EditorCommand::ToggleDot);
        assert_eq!(lengths(&ed), expect(quarter));
        ed.apply(EditorCommand::ToggleTuplet { notes: 3 });
        ed.apply(EditorCommand::SetDurationBase { base: Eighth });
        assert_eq!(lengths(&ed), expect((Eighth, 0, true)));
        ed.apply(EditorCommand::ToggleShortest);
        ed.apply(EditorCommand::ToggleShortest);
        assert_eq!(lengths(&ed), expect((SixtyFourth, 0, true)));
        assert_eq!(ed.entry, entry);

        select(&mut ed, 1, 1);
        ed.apply(EditorCommand::SetDurationBase { base: Sixteenth });
        assert_eq!(lengths(&ed)[1], (Sixteenth, 0, false));
        // Without a selection the keys are for the next note again.
        ed.apply(EditorCommand::ClearSelection);
        ed.apply(EditorCommand::SetDurationBase { base: Half });
        assert_eq!(ed.entry.duration.base, Half);
    }

    #[test]
    fn ties_go_to_the_next_note_on_the_same_line() {
        let mut ed = editor(0, vec![n("C4"), n("C4"), BAR, chord("C4 E4"), n("E4"), n("G4")]);
        let entry = ed.entry;
        select(&mut ed, 0, 4);
        ed.apply(EditorCommand::ToggleTie);
        assert_eq!(written(&ed), "C4~ C4~ | C4+E4 E4 G4");
        ed.apply(EditorCommand::ToggleTie);
        assert_eq!(written(&ed), "C4 C4 | C4+E4 E4 G4");
        select(&mut ed, 3, 1);
        ed.apply(EditorCommand::ToggleTie);
        assert_eq!(written(&ed), "C4 C4 | C4+E4~ E4 G4");
        assert_eq!(ed.entry, entry);
        select(&mut ed, 4, 1);
        ed.apply(EditorCommand::ToggleTie);
        assert!(ed.status().notice.is_some());
    }

    fn slurs(ed: &EditorState) -> Vec<bool> {
        ed.score.staves[0].items[3..].iter().map(is_slurred).collect()
    }

    #[test]
    fn dots_are_for_the_next_note_unless_notes_are_selected() {
        let mut ed = editor(0, vec![n("C4"), chord("C4 E4"), BAR]);
        ed.apply(EditorCommand::JumpStaffStart);
        for command in [EditorCommand::MoveRight, EditorCommand::MoveRight, EditorCommand::JumpStaffEnd] {
            let before = (ed.score.clone(), ed.entry.duration.dots);
            ed.apply(command);
            ed.apply(EditorCommand::ToggleDot);
            assert!(ed.score == before.0 && ed.entry.duration.dots != before.1);
        }
        let entry = ed.entry;
        select(&mut ed, 1, 1);
        ed.apply(EditorCommand::ToggleDot);
        let dots: Vec<u8> = ed.score.staves[0].items[4].notes().iter().map(|n| n.duration.dots).collect();
        assert_eq!((dots, ed.entry), (vec![1, 1], entry));
    }

    #[test]
    fn a_rest_that_gives_way_to_a_note_gets_no_dot() {
        let mut ed = editor(0, vec![n("C5"), n("C5"), n("C5"), n("C5"), BAR]);
        ed.apply(EditorCommand::JumpStaffStart);
        ed.apply(EditorCommand::SelectVoice { voice: Voice::Bottom });
        ed.apply(EditorCommand::InsertRest);
        ed.apply(EditorCommand::JumpStaffStart);
        let staff = ed.cursor.staff_index;
        assert!(matches!(ed.score.staves[staff].items[ed.cursor.item_index], StaffItem::Rest(_)));
        let score = ed.score.clone();
        ed.apply(EditorCommand::ToggleDot);
        assert_eq!((&ed.score, ed.entry.duration.dots), (&score, 1));
    }

    #[test]
    fn a_slur_goes_from_the_note_after_the_cursor_to_the_next() {
        let mut ed = editor(0, vec![n("C4"), chord("D4 F4"), BAR, n("E4")]);
        ed.apply(EditorCommand::JumpStaffStart);
        ed.apply(EditorCommand::MoveRight);
        ed.apply(EditorCommand::ToggleSlur);
        assert_eq!(slurs(&ed), [false, true, false, false]);
        assert!(ed.score.staves[0].items[4].notes().iter().all(|n| n.slur) && !ed.entry.slur);
        ed.apply(EditorCommand::ToggleSlur);
        assert_eq!(slurs(&ed), [false; 4]);
        // Not from a barline
        ed.apply(EditorCommand::MoveRight);
        ed.apply(EditorCommand::ToggleSlur);
        assert!(ed.entry.slur && slurs(&ed) == [false; 4]);
    }

    #[test]
    fn a_slur_covers_the_selected_notes() {
        let mut ed = editor(0, vec![n("C4"), n("D4"), BAR, n("E4"), n("F4"), n("G4")]);
        select(&mut ed, 0, 5);
        ed.apply(EditorCommand::ToggleSlur);
        assert_eq!(slurs(&ed), [true, true, false, true, false, false]);
        assert!(ed.status().has_selection);
        // Part of it can be taken away.
        select(&mut ed, 0, 2);
        ed.apply(EditorCommand::ToggleSlur);
        assert_eq!(slurs(&ed), [false, true, false, true, false, false]);
        // One selected note works the same.
        select(&mut ed, 4, 1);
        ed.apply(EditorCommand::ToggleSlur);
        assert_eq!(slurs(&ed), [false, true, false, true, true, false]);
        select(&mut ed, 2, 1);
        ed.apply(EditorCommand::ToggleSlur);
        assert!(ed.status().notice.is_some());
    }

    #[test]
    fn every_selected_staff_gets_a_slur_of_its_own() {
        let mut ed = editor(0, vec![n("C4"), n("D4"), n("E4")]);
        ed.score.staves[1].items.push(n("C4"));
        ed.apply(EditorCommand::SelectAll);
        ed.apply(EditorCommand::ToggleSlur);
        assert_eq!(slurs(&ed), [true, true, false]);
        assert!(!ed.score.staves[1].items.iter().any(is_slurred)); // nothing to slur it to
    }

    #[test]
    fn articulations_are_added_to_all_and_then_removed() {
        let accented = |on| Articulations { accent: on, ..Articulations::default() };
        let first = StaffItem::Note(NoteEvent { articulations: accented(true), ..event("C4") });
        let mut ed = editor(0, vec![first, chord("C4 E4"), BAR]);
        ed.apply(EditorCommand::SelectAll);
        for on in [true, false] {
            ed.apply(EditorCommand::ToggleAccent);
            let notes = ed.score.staves[0].items.iter().flat_map(|i| i.notes());
            assert!(notes.clone().count() == 3 && notes.clone().all(|n| n.articulations == accented(on)));
        }
        select(&mut ed, 2, 1);
        ed.apply(EditorCommand::ToggleAccent);
        assert!(ed.status().notice.is_some());
    }
}
