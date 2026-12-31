//! Clef, key signature, time signature and tempo changes, and how key signatures are drawn.
//!
//! Setting a value replaces the marking already standing at that place, and a marking that would
//! only repeat what is already in effect is left out, so changing one's mind never piles up items.
//! Tempo marks are always written: "Tempo I" and the like repeat a tempo on purpose.

use serde::{Deserialize, Serialize};

use crate::beaming::item_ticks;
use crate::editor::Cursor;
use crate::fermatas::marks_end;
use crate::model::{active_clef_at, Accidental, ClefType, Score, Staff, StaffItem, TempoMark};
use crate::voices::shares_staff;

const DEFAULT_KEY: i8 = 0;
const DEFAULT_TIME: (u8, u8) = (4, 4);
const MIN_BPM: u16 = 10;
const MAX_BPM: u16 = 400;
const MAX_NUMERATOR: u8 = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value")]
pub enum SignatureChange {
    Clef(ClefType),
    /// -7 (Cb) to +7 (C#)
    Key(i8),
    Time { numerator: u8, denominator: u8 },
    Tempo(TempoMark),
}

/// Where a change goes. Key and time signatures always go to the start of the bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    /// The start of the score instead of the cursor.
    pub at_start: bool,
    /// Key and time signatures only: change the other staves at the same bar too.
    pub all_staves: bool,
}

/// What is in effect at the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InEffect {
    pub key: i8,
    pub time: (u8, u8),
    pub bpm: u16,
}

impl SignatureChange {
    fn is_valid(&self) -> bool {
        match *self {
            SignatureChange::Clef(_) => true,
            SignatureChange::Key(fifths) => (-7..=7).contains(&fifths),
            SignatureChange::Time {
                numerator,
                denominator,
            } => {
                (1..=MAX_NUMERATOR).contains(&numerator)
                    && matches!(denominator, 1 | 2 | 4 | 8 | 16 | 32)
            }
            SignatureChange::Tempo(ref mark) => (MIN_BPM..=MAX_BPM).contains(&mark.bpm),
        }
    }
}

/// Makes the change and keeps the cursor on the item it was on. Returns the names of staves that
/// were left alone because they don't reach this bar yet.
pub fn apply(
    score: &mut Score,
    cursor: &mut Cursor,
    change: SignatureChange,
    target: Target,
) -> Vec<String> {
    if !change.is_valid() {
        return Vec::new();
    }
    match change {
        SignatureChange::Clef(clef) => {
            let at = if target.at_start { 0 } else { cursor.item_index };
            set_clef(score, cursor, at, clef);
            Vec::new()
        }
        SignatureChange::Tempo(mark) => {
            set_tempo(score, cursor, target.at_start, mark);
            Vec::new()
        }
        SignatureChange::Key(_) | SignatureChange::Time { .. } => {
            set_in_bar(score, cursor, change, target)
        }
    }
}

pub fn in_effect(score: &Score, cursor: &Cursor) -> InEffect {
    let items = &score.staves[cursor.staff_index].items;
    let at = cursor.item_index.min(items.len());
    // Markings right after the cursor are the ones a change here would replace.
    let end = markings_end(items, at);
    let now = tick_at(items, at);
    InEffect {
        key: last_key(&items[..end]).unwrap_or(DEFAULT_KEY),
        time: last_time(&items[..end]).unwrap_or(DEFAULT_TIME),
        bpm: tempo_where(score, |tick| tick <= now),
    }
}

/// The sign to draw for the key signature at `index`, and the staff position of each one.
/// Changing to a key without sharps or flats shows naturals for the ones it cancels.
pub fn key_signature_marks(items: &[StaffItem], index: usize) -> (Accidental, Vec<i32>) {
    let Some(StaffItem::KeySignature(fifths)) = items.get(index) else {
        return (Accidental::Natural, Vec::new());
    };
    let shown = shown_key(items, index);
    let sign = match (*fifths).signum() {
        0 => Accidental::Natural,
        1 => Accidental::Sharp,
        _ => Accidental::Flat,
    };
    let order: [i32; 7] = if shown > 0 {
        [4, 1, 5, 2, -1, 3, 0]
    } else {
        [0, 3, -1, 2, -2, 1, -3]
    };
    let mut clef = ClefType::Treble;
    for item in &items[..index] {
        if let StaffItem::Clef(c) = item {
            clef = *c;
        }
    }
    let count = shown.unsigned_abs().min(7) as usize;
    let positions = order[..count].iter().map(|&pos| match clef {
        ClefType::Treble | ClefType::Percussion => pos,
        ClefType::Bass => pos - 2,
        ClefType::Alto => pos - 1,
        // Sharps start an octave lower in tenor clef, to stay on the staff.
        ClefType::Tenor if shown > 0 && pos + 1 > 4 => pos + 1 - 7,
        ClefType::Tenor if shown > 0 && pos == 4 => -2,
        ClefType::Tenor => pos + 1,
    });
    (sign, positions.collect())
}

/// Items as the spacing should measure them: a cancelled key takes the room of its naturals.
pub fn items_for_spacing(staff: &Staff) -> Vec<StaffItem> {
    let mut items = staff.items.clone();
    for (index, item) in items.iter_mut().enumerate() {
        if let StaffItem::KeySignature(fifths) = item {
            *fifths = shown_key(&staff.items, index);
        }
    }
    items
}

/// The key whose signs are drawn at `index`: its own, or the one it cancels.
fn shown_key(items: &[StaffItem], index: usize) -> i8 {
    match items[index] {
        StaffItem::KeySignature(0) => last_key(&items[..index]).unwrap_or(0),
        StaffItem::KeySignature(fifths) => fifths,
        _ => 0,
    }
}

pub(crate) fn last_key(items: &[StaffItem]) -> Option<i8> {
    items.iter().rev().find_map(|item| match item {
        StaffItem::KeySignature(fifths) => Some(*fifths),
        _ => None,
    })
}

pub(crate) fn last_time(items: &[StaffItem]) -> Option<(u8, u8)> {
    items.iter().rev().find_map(|item| match item {
        StaffItem::TimeSignature {
            numerator,
            denominator,
        } => Some((*numerator, *denominator)),
        _ => None,
    })
}

/// Order of markings that stand at the same place. `None` for anything else.
fn marking_rank(item: &StaffItem) -> Option<u8> {
    match item {
        StaffItem::Rehearsal(_) => Some(0),
        StaffItem::Ending(_) => Some(1),
        StaffItem::Clef(_) => Some(2),
        StaffItem::KeySignature(_) => Some(3),
        StaffItem::TimeSignature { .. } => Some(4),
        StaffItem::Tempo(_) => Some(5),
        StaffItem::Dynamic(_) | StaffItem::Text(_) => Some(6),
        StaffItem::Flow(_) => Some(7),
        _ => None,
    }
}

fn markings_start(items: &[StaffItem], at: usize) -> usize {
    let run = items[..at].iter().rev().take_while(|i| marking_rank(i).is_some());
    at - run.count()
}

/// Index at which the markings of a bar start, or `None` when the staff doesn't reach it. A fermata
/// on the barline before it stays with that barline.
pub(crate) fn bar_start(items: &[StaffItem], bar: usize) -> Option<usize> {
    let Some(before) = bar.checked_sub(1) else {
        return Some(0);
    };
    let mut barlines = (0..items.len()).filter(|&i| matches!(items[i], StaffItem::Barline(_)));
    let barline = barlines.nth(before)?;
    Some(marks_end(items, barline))
}

pub(crate) fn markings_end(items: &[StaffItem], at: usize) -> usize {
    let run = items[at..].iter().take_while(|i| marking_rank(i).is_some());
    at + run.count()
}

/// Musical time at which the item at `index` starts, as written (repeats not unfolded).
fn tick_at(items: &[StaffItem], index: usize) -> u32 {
    items[..index].iter().map(item_ticks).sum()
}

/// Edits one staff's items while keeping the cursor on the item it was on.
pub(crate) struct Lane<'a> {
    items: &'a mut Vec<StaffItem>,
    cursor: Option<&'a mut usize>,
}

impl<'a> Lane<'a> {
    pub(crate) fn new(score: &'a mut Score, cursor: &'a mut Cursor, staff: usize) -> Self {
        Self {
            items: &mut score.staves[staff].items,
            cursor: (cursor.staff_index == staff).then_some(&mut cursor.item_index),
        }
    }

    fn insert(&mut self, at: usize, item: StaffItem) {
        self.items.insert(at, item);
        if let Some(cursor) = self.cursor.as_deref_mut().filter(|c| **c >= at) {
            *cursor += 1;
        }
    }

    fn remove(&mut self, at: usize) {
        self.items.remove(at);
        if let Some(cursor) = self.cursor.as_deref_mut().filter(|c| **c > at) {
            *cursor -= 1;
        }
    }

    /// Puts `item` among the markings in `start..end`, replacing those of its kind, or only
    /// removes them when `redundant`.
    pub(crate) fn set(&mut self, start: usize, mut end: usize, item: StaffItem, redundant: bool) {
        let rank = marking_rank(&item);
        let same_kind = |i: &StaffItem| marking_rank(i) == rank;
        let keep = (start..end)
            .rev()
            .find(|&i| !redundant && same_kind(&self.items[i]));
        for i in (start..end).rev() {
            if same_kind(&self.items[i]) && Some(i) != keep {
                self.remove(i);
                end -= 1;
            }
        }
        if redundant {
            return;
        }
        match (start..end).find(|&i| same_kind(&self.items[i])) {
            Some(i) => self.items[i] = item,
            None => {
                let after = (start..end).rev().find(|&i| marking_rank(&self.items[i]) < rank);
                self.insert(after.map_or(start, |i| i + 1), item);
            }
        }
    }
}

/// Changes the clef of the cursor's staff from `at` on. Notes keep their pitch, so they move to
/// other lines and spaces, up to the next clef.
fn set_clef(score: &mut Score, cursor: &mut Cursor, at: usize, clef: ClefType) {
    let staff_index = cursor.staff_index;
    let staff = &score.staves[staff_index];
    let start = markings_start(&staff.items, at);
    let end = markings_end(&staff.items, at);
    let old = active_clef_at(staff, end);
    let redundant = start > 0 && active_clef_at(staff, start) == clef;

    let shift = old.center_diatonic_step() - clef.center_diatonic_step();
    for item in &mut score.staves[staff_index].items[end..] {
        match item {
            StaffItem::Clef(_) => break,
            StaffItem::Note(note) => note.pos += shift,
            StaffItem::Chord(notes) => notes.iter_mut().for_each(|n| n.pos += shift),
            _ => {}
        }
    }
    Lane::new(score, cursor, staff_index).set(start, end, StaffItem::Clef(clef), redundant);
}

fn set_in_bar(
    score: &mut Score,
    cursor: &mut Cursor,
    change: SignatureChange,
    target: Target,
) -> Vec<String> {
    let is_barline = |item: &StaffItem| matches!(item, StaffItem::Barline(_));
    let active = &score.staves[cursor.staff_index];
    let active_transposition = active.transposition;
    let bar = if target.at_start {
        0
    } else {
        let before = &active.items[..cursor.item_index.min(active.items.len())];
        before.iter().filter(|i| is_barline(i)).count()
    };

    let mut skipped = Vec::new();
    for index in 0..score.staves.len() {
        // The other voices of a staff take its signatures over; see `voices::sync`.
        if index != cursor.staff_index && (!target.all_staves || shares_staff(&score.staves, index)) {
            continue;
        }
        let staff = &score.staves[index];
        let Some(start) = bar_start(&staff.items, bar) else {
            skipped.push(staff.name.clone());
            continue;
        };
        let end = markings_end(&staff.items, start);
        let before = &staff.items[..start];
        let (item, redundant) = match change {
            SignatureChange::Key(fifths) => {
                let fifths = transposed_key(fifths, active_transposition, staff.transposition);
                let current = last_key(before).unwrap_or(DEFAULT_KEY);
                (StaffItem::KeySignature(fifths), current == fifths)
            }
            SignatureChange::Time {
                numerator,
                denominator,
            } => (
                StaffItem::TimeSignature {
                    numerator,
                    denominator,
                },
                last_time(before).unwrap_or(DEFAULT_TIME) == (numerator, denominator),
            ),
            SignatureChange::Clef(_) | SignatureChange::Tempo(_) => return skipped,
        };
        // The first bar always shows its signatures.
        Lane::new(score, cursor, index).set(start, end, item, redundant && start > 0);
    }
    skipped
}

/// Written key for a staff that sounds `to` semitones from what is written, so that it matches
/// `fifths` written on a staff that sounds `from` semitones away.
pub(crate) fn transposed_key(fifths: i8, from: i8, to: i8) -> i8 {
    let semitones = i32::from(from) - i32::from(to);
    if semitones % 12 == 0 {
        return fifths;
    }
    let key = i32::from(fifths) + (semitones * 7).rem_euclid(12);
    // Of the keys that sound the same, the one with the fewest signs.
    ((key + 5).rem_euclid(12) - 5) as i8
}

/// Tempo in effect among the marks whose tick passes `include`. As in playback, a later staff
/// wins when two marks fall on the same moment.
fn tempo_where(score: &Score, include: impl Fn(u32) -> bool) -> u16 {
    let mut found = (0, score.tempo_map.base_bpm);
    for staff in &score.staves {
        let mut tick = 0;
        for item in &staff.items {
            if let StaffItem::Tempo(mark) = item {
                if include(tick) && tick >= found.0 {
                    found = (tick, mark.bpm);
                }
            }
            tick += item_ticks(item);
        }
    }
    found.1
}

/// Sets the tempo of the whole score from the cursor's moment on. The mark goes on the highest
/// staff that has something starting there.
fn set_tempo(score: &mut Score, cursor: &mut Cursor, at_start: bool, mark: TempoMark) {
    let tick = if at_start {
        0
    } else {
        let items = &score.staves[cursor.staff_index].items;
        tick_at(items, cursor.item_index.min(items.len()))
    };
    if tick == 0 {
        score.tempo_map.base_bpm = mark.bpm;
    }
    let words = mark.words.split_whitespace().collect::<Vec<_>>().join(" ");
    mark_tempo(score, cursor, tick, &TempoMark { words, ..mark });
}

/// The words of the tempo mark at the cursor's moment, on whichever staff it is.
pub(crate) fn tempo_words_at(score: &Score, cursor: &Cursor) -> String {
    let items = &score.staves[cursor.staff_index].items;
    let now = tick_at(items, cursor.item_index.min(items.len()));
    let mut found = "";
    for staff in &score.staves {
        let mut tick = 0;
        for item in &staff.items {
            match item {
                StaffItem::Tempo(mark) if tick == now => found = &mark.words,
                _ => tick += item_ticks(item),
            }
        }
    }
    found.to_string()
}

/// Writes the tempo at a moment where something starts, in place of any marks there.
fn mark_tempo(score: &mut Score, cursor: &mut Cursor, tick: u32, mark: &TempoMark) {
    let mut placed = false;
    for index in 0..score.staves.len() {
        let mut lane = Lane::new(score, cursor, index);
        let mut now = 0;
        // Everything at this moment lies in `first..last`, with the next note or rest at `last`.
        let first = lane.items.iter().position(|item| {
            let here = now >= tick;
            now += item_ticks(item);
            here
        });
        let first = first.unwrap_or(lane.items.len());
        if tick_at(lane.items, first) != tick {
            continue; // nothing starts here on this staff
        }
        let mut last = first;
        while last < lane.items.len() && item_ticks(&lane.items[last]) == 0 {
            last += 1;
        }
        // The mark stands with the markings next to the note, after any barline.
        let start = markings_start(lane.items, last).max(first);
        lane.set(start, last, StaffItem::Tempo(mark.clone()), placed);
        for i in (first..start).rev() {
            if matches!(lane.items[i], StaffItem::Tempo(_)) {
                lane.remove(i);
            }
        }
        placed = true;
    }
}

/// The tempo that holds from each tempo mark of a staff, with its musical time and the words there.
pub(crate) fn tempo_marks(score: &Score, staff_index: usize) -> Vec<(u32, TempoMark)> {
    let items = &score.staves[staff_index].items;
    let marks = items.iter().enumerate().filter_map(|(i, item)| match item {
        StaffItem::Tempo(mark) => Some((tick_at(items, i), mark)),
        _ => None,
    });
    marks
        .map(|(tick, mark)| (tick, TempoMark { bpm: tempo_where(score, |t| t <= tick), ..mark.clone() }))
        .collect()
}

/// Writes tempo marks on the highest staff that has something starting there. They come from a
/// staff that was taken out or is no longer the top one.
pub(crate) fn adopt_tempos(score: &mut Score, cursor: &mut Cursor, marks: &[(u32, TempoMark)]) {
    for &(tick, ref mark) in marks {
        // Where every staff holds a note, the mark waits for the next one.
        let next_start = |staff: &Staff| {
            let starts = (0..=staff.items.len()).map(|i| tick_at(&staff.items, i));
            starts.into_iter().find(|&start| start >= tick)
        };
        let Some(at) = score.staves.iter().filter_map(next_start).min() else {
            continue; // the score ends before it
        };
        if at > tick && tempo_where(score, |t| t <= at) != tempo_where(score, |t| t <= tick) {
            continue; // another change comes first
        }
        mark_tempo(score, cursor, at, mark);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditorCommand, EditorState};
    use crate::model::{pitch_name, BarlineType, DurationBase};
    use crate::playback::build_timeline;
    use SignatureChange::{Clef, Key, Time};

    const BAR: StaffItem = StaffItem::Barline(BarlineType::Single);
    const THREE_FOUR: SignatureChange = Time {
        numerator: 3,
        denominator: 4,
    };
    const FOUR_FOUR: SignatureChange = Time {
        numerator: 4,
        denominator: 4,
    };

    fn tempo(bpm: u16) -> SignatureChange {
        SignatureChange::Tempo(TempoMark { bpm, words: String::new() })
    }

    fn set(ed: &mut EditorState, change: SignatureChange, at_start: bool) {
        ed.apply(EditorCommand::SetSignature {
            change,
            at_start,
            all_staves: true,
        });
    }

    /// Two bars of four quarter notes on both staves, with the cursor at the end of the first.
    fn two_bars() -> EditorState {
        let mut ed = EditorState::new();
        for _ in 0..2 {
            for _ in 0..2 {
                for _ in 0..4 {
                    ed.apply(EditorCommand::InsertNote);
                }
                ed.apply(EditorCommand::InsertBarline);
            }
            ed.apply(EditorCommand::StaffDown);
            ed.cursor.item_index = ed.score.staves[1].items.len();
        }
        ed.cursor = Cursor {
            staff_index: 0,
            item_index: ed.score.staves[0].items.len(),
            pos: 0,
        };
        ed
    }

    fn pitches(staff: &Staff) -> Vec<String> {
        let mut clef = ClefType::Treble;
        let mut out = Vec::new();
        for item in &staff.items {
            if let StaffItem::Clef(c) = item {
                clef = *c;
            }
            out.extend(item.notes().iter().map(|n| pitch_name(clef, n.pos, None)));
        }
        out
    }

    #[test]
    fn a_new_score_changes_its_opening_signatures_in_place() {
        let mut ed = EditorState::new();
        set(&mut ed, Clef(ClefType::Alto), false);
        set(&mut ed, Key(-3), false);
        set(&mut ed, THREE_FOUR, false);
        set(&mut ed, tempo(90), false);
        let time = StaffItem::TimeSignature {
            numerator: 3,
            denominator: 4,
        };
        assert_eq!(
            ed.score.staves[0].items,
            vec![
                StaffItem::Clef(ClefType::Alto),
                StaffItem::KeySignature(-3),
                time.clone(),
                StaffItem::tempo(90),
            ]
        );
        assert_eq!(
            ed.score.staves[1].items,
            vec![StaffItem::Clef(ClefType::Bass), StaffItem::KeySignature(-3), time]
        );
        assert_eq!(ed.score.tempo_map.base_bpm, 90);
        assert_eq!(ed.cursor.item_index, 4); // still at the end, ready for the first note
        let status = ed.status();
        assert_eq!((status.key_fifths, status.tempo_bpm), (-3, 90));
        assert_eq!((status.time_numerator, status.time_denominator), (3, 4));
    }

    #[test]
    fn later_changes_go_to_the_start_of_the_bar_on_every_staff() {
        let mut ed = two_bars();
        let before = ed.score.clone();
        ed.cursor.item_index = 10; // third note of bar 2
        let under_cursor = ed.score.staves[0].items[10].clone();
        set(&mut ed, Key(2), false);
        set(&mut ed, THREE_FOUR, false);
        for staff in &ed.score.staves {
            assert_eq!(staff.items[7], BAR);
            assert_eq!(staff.items[8], StaffItem::KeySignature(2));
            assert!(matches!(staff.items[9], StaffItem::TimeSignature { numerator: 3, .. }));
        }
        assert_eq!(ed.cursor.item_index, 12);
        assert_eq!(ed.score.staves[0].items[12], under_cursor);

        // Going back to what bar 1 has leaves no trace.
        set(&mut ed, Key(0), false);
        set(&mut ed, FOUR_FOUR, false);
        assert_eq!(ed.score, before);
        assert_eq!(ed.cursor.item_index, 10);
    }

    #[test]
    fn at_start_changes_the_opening_from_anywhere() {
        let mut ed = two_bars();
        let len = ed.score.staves[0].items.len();
        set(&mut ed, Key(1), true);
        set(&mut ed, tempo(72), true);
        assert_eq!(ed.score.staves[0].items[1], StaffItem::KeySignature(1));
        assert_eq!(ed.score.staves[0].items[3], StaffItem::tempo(72));
        assert_eq!(ed.cursor.item_index, len + 1); // still at the end
        assert_eq!(ed.score.tempo_map.base_bpm, 72);
    }

    #[test]
    fn staves_that_stop_earlier_are_reported() {
        let mut ed = two_bars();
        ed.score.staves[1].items.truncate(3);
        let bass = ed.score.staves[1].clone();
        set(&mut ed, THREE_FOUR, false);
        assert_eq!(ed.score.staves[1], bass);
        assert!(ed.status().notice.unwrap().contains("Bass"));
        ed.apply(EditorCommand::MoveLeft);
        assert_eq!(ed.status().notice, None);
    }

    #[test]
    fn one_staff_can_be_changed_alone() {
        let mut ed = EditorState::new();
        ed.apply(EditorCommand::SetSignature {
            change: Key(4),
            at_start: false,
            all_staves: false,
        });
        assert_eq!(ed.score.staves[0].items[1], StaffItem::KeySignature(4));
        assert_eq!(ed.score.staves[1].items[1], StaffItem::KeySignature(0));
    }

    #[test]
    fn transposing_staves_get_their_own_written_key() {
        assert_eq!(transposed_key(2, 0, -2), 4); // concert D, B flat trumpet reads E
        assert_eq!(transposed_key(-3, 0, -9), 0); // concert E flat, alto sax reads C
        assert_eq!(transposed_key(4, -2, 0), 2); // and back
        assert_eq!(transposed_key(5, 0, -2), -5); // concert B: D flat, not C sharp
        assert_eq!(transposed_key(7, 0, -12), 7);
    }

    #[test]
    fn a_new_clef_keeps_the_pitches_up_to_the_next_clef() {
        let mut ed = two_bars();
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::MoveUp);
        ed.apply(EditorCommand::AddChordNote);
        let before = pitches(&ed.score.staves[0]);
        ed.cursor.item_index = 5;
        set(&mut ed, Clef(ClefType::Bass), false);
        assert_eq!(ed.score.staves[0].items[5], StaffItem::Clef(ClefType::Bass));
        assert_eq!(ed.score.staves[0].items[6].notes()[0].pos, 12);
        assert_eq!(pitches(&ed.score.staves[0]), before);

        // The opening clef now only reaches the mid-bar one.
        set(&mut ed, Clef(ClefType::Tenor), true);
        assert_eq!(pitches(&ed.score.staves[0]), before);
        // Matching the clef before it removes the change.
        set(&mut ed, Clef(ClefType::Tenor), false);
        let clefs = ed.score.staves[0].items.iter();
        assert_eq!(clefs.filter(|i| matches!(i, StaffItem::Clef(_))).count(), 1);
        assert_eq!(pitches(&ed.score.staves[0]), before);
    }

    #[test]
    fn tempo_applies_from_the_cursor_and_sits_on_the_top_staff() {
        let mut ed = two_bars();
        ed.cursor = Cursor {
            staff_index: 1,
            item_index: 7, // on the barline that ends bar 1
            pos: 0,
        };
        set(&mut ed, tempo(60), false);
        assert_eq!(ed.score.staves[0].items[8], StaffItem::tempo(60)); // after the barline
        assert!(!ed.score.staves[1].items.contains(&StaffItem::tempo(60)));
        assert_eq!(build_timeline(&ed.score).duration, 4.0 * 0.5 + 4.0);
        assert_eq!(ed.status().tempo_bpm, 60);
        (0..2).for_each(|_| ed.apply(EditorCommand::MoveLeft));
        assert_eq!(ed.status().tempo_bpm, 120);
        (0..2).for_each(|_| ed.apply(EditorCommand::MoveRight));

        set(&mut ed, tempo(240), false);
        assert_eq!(build_timeline(&ed.score).duration, 4.0 * 0.5 + 1.0);
        // A tempo that is in effect already is written too, in place of the other mark.
        set(&mut ed, tempo(120), false);
        let marks = ed.score.staves.iter().flat_map(|s| &s.items).filter(|i| matches!(i, StaffItem::Tempo(_)));
        assert_eq!(marks.collect::<Vec<_>>(), [&StaffItem::tempo(120)]);
    }

    #[test]
    fn a_tempo_equal_to_the_current_one_is_written_at_the_cursor() {
        let mut ed = two_bars();
        ed.cursor.item_index = 5; // the third note
        let andante = TempoMark { bpm: 120, words: "  Andante  con moto ".into() };
        set(&mut ed, SignatureChange::Tempo(andante), false);
        let written = TempoMark { bpm: 120, words: "Andante con moto".into() };
        assert_eq!(ed.score.staves[0].items[5], StaffItem::Tempo(written));
        assert_eq!(ed.cursor.item_index, 6); // still on that note
        assert_eq!(ed.status().tempo_words, "Andante con moto");
        ed.apply(EditorCommand::MoveRight);
        assert_eq!(ed.status().tempo_words, "");

        let len = ed.score.staves[0].items.len();
        ed.cursor.item_index = 5;
        ed.on_sign = true;
        ed.apply(EditorCommand::DeleteAt);
        assert_eq!(ed.score.staves[0].items.len(), len - 1);
    }

    #[test]
    fn a_tempo_goes_before_the_highlighted_notes() {
        let mut ed = two_bars();
        ed.cursor.item_index = 4;
        (0..2).for_each(|_| ed.apply(EditorCommand::Extend { to: crate::selection::Extent::Right }));
        set(&mut ed, tempo(60), false);
        assert_eq!(ed.score.staves[0].items[4], StaffItem::tempo(60));
    }

    #[test]
    fn tempo_falls_back_to_a_staff_with_a_note_there() {
        let mut ed = EditorState::new();
        ed.apply(EditorCommand::SetDurationBase {
            base: DurationBase::Whole,
        });
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::StaffDown);
        ed.apply(EditorCommand::SetDurationBase {
            base: DurationBase::Quarter,
        });
        ed.apply(EditorCommand::InsertNote);
        set(&mut ed, tempo(60), false);
        assert_eq!(ed.score.staves[1].items[4], StaffItem::tempo(60));
        assert_eq!(ed.cursor.item_index, 5);
        assert!(!ed.score.staves[0].items.contains(&StaffItem::tempo(60)));
    }

    #[test]
    fn undo_restores_and_no_change_adds_no_undo_step() {
        let mut ed = EditorState::new();
        set(&mut ed, Key(0), false);
        set(&mut ed, Key(9), false);
        set(&mut ed, tempo(0), false);
        set(&mut ed, Time { numerator: 4, denominator: 3 }, false);
        assert!(!ed.dirty && !ed.status().can_undo);
        set(&mut ed, Key(5), false);
        ed.apply(EditorCommand::Undo);
        assert_eq!(ed.score, EditorState::new().score);
        assert!(!ed.status().can_undo);
    }

    #[test]
    fn key_signs_follow_the_clef_and_cancel_with_naturals() {
        let marks = |clef, fifths| {
            let items = [StaffItem::Clef(clef), StaffItem::KeySignature(fifths)];
            key_signature_marks(&items, 1).1
        };
        // Whatever the clef, the signs must land on the notes they alter.
        for clef in [ClefType::Treble, ClefType::Bass, ClefType::Alto, ClefType::Tenor] {
            for (fifths, letters) in [(7, "FCGDAEB"), (-7, "BEADGCF")] {
                let positions = marks(clef, fifths);
                assert!(positions.iter().all(|p| (-5..=5).contains(p)), "{clef:?}");
                let names = positions.iter().map(|&p| pitch_name(clef, p, None));
                let drawn: String = names.filter_map(|n| n.chars().next()).collect();
                assert_eq!(drawn, letters, "{clef:?}");
            }
        }
        assert_eq!(marks(ClefType::Tenor, 7), vec![-2, 2, -1, 3, 0, 4, 1]);
        assert!(marks(ClefType::Treble, 0).is_empty());

        let items = [
            StaffItem::Clef(ClefType::Treble),
            StaffItem::KeySignature(2),
            StaffItem::KeySignature(0),
        ];
        assert_eq!(key_signature_marks(&items, 2), (Accidental::Natural, vec![4, 1]));
    }
}
