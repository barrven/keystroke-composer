//! Up to three voices on one staff, each with its own rhythm.
//!
//! A voice is a `Staff` entry of its own that follows the one it shares its lines with, so
//! everything that works on item streams (editing, beats, playback) works on voices too. The
//! first entry of a group is the staff itself: name, instrument, transposition, clefs and
//! signatures are its own, and the other entries repeat them.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::bar_rests;
use crate::beaming::{item_ticks, Meter};
use crate::editor::Cursor;
use crate::hairpins::is_hairpin_mark;
use crate::jumps::adopt;
use crate::model::{
    Accidental, BarlineType, ClefType, DurationBase, NoteEvent, Score, Staff, StaffItem, StaffJoin, Voice,
};
use crate::selection::{fill_up, opening_end, rests, Place};
use crate::signatures::last_time;

/// Whether the entry at `index` is drawn on the lines of the one before it.
pub fn shares_staff(staves: &[Staff], index: usize) -> bool {
    index > 0 && staves.get(index).is_some_and(|s| s.voice > staves[index - 1].voice)
}

/// The entries that share a staff with the one at `index`, itself included. Adding, moving and
/// removing staves must keep them together.
pub fn group(staves: &[Staff], index: usize) -> Range<usize> {
    let start = (0..=index).rev().find(|&i| !shares_staff(staves, i)).unwrap_or(0);
    let end = (index + 1..staves.len()).find(|&i| !shares_staff(staves, i)).unwrap_or(staves.len());
    start..end
}

/// Every staff as it is drawn, as the entries that share it.
pub fn groups(staves: &[Staff]) -> Vec<Range<usize>> {
    let starts = (0..staves.len()).filter(|&i| !shares_staff(staves, i));
    starts.map(|i| group(staves, i)).collect()
}

/// Clefs and signatures, which the first voice has for all of them.
pub fn is_shared_sign(item: &StaffItem) -> bool {
    matches!(
        item,
        StaffItem::Clef(_) | StaffItem::KeySignature(_) | StaffItem::TimeSignature { .. }
    )
}

/// Gives the other voices of each staff the name, instrument, transposition, clefs, signatures
/// and kinds of barlines of its first one. Notes keep their pitch, and the cursor its item. Whole
/// rests get the length of the bars they fill.
pub fn sync(score: &mut Score, cursor: &mut Cursor) {
    for range in groups(&score.staves) {
        let (first, others) = score.staves[range.clone()].split_at_mut(1);
        bar_rests::update(&mut first[0].items);
        for (index, voice) in (range.start + 1..).zip(others) {
            voice.name.clone_from(&first[0].name);
            voice.instrument.clone_from(&first[0].instrument);
            voice.transposition = first[0].transposition;
            voice.joined = StaffJoin::Apart;
            // Signs go by time, which changes when a new time signature makes a rest fill its bar.
            for _ in 0..3 {
                let at = (cursor.staff_index == index).then_some(&mut cursor.item_index);
                sync_signs(&first[0].items, &mut voice.items, at);
                if !bar_rests::update(&mut voice.items) {
                    break;
                }
            }
        }
    }
}

pub(crate) fn sync_signs(
    first: &[StaffItem],
    voice: &mut Vec<StaffItem>,
    cursor: Option<&mut usize>,
) {
    let barlines = barline_kinds(first);
    let mut signs = shared_signs(first).into_iter().peekable();
    let mut items: Vec<StaffItem> = Vec::with_capacity(voice.len());
    let mut at_cursor = None;
    let mut place = (0, 0);
    let (mut old_clef, mut new_clef) = (ClefType::Treble, ClefType::Treble);
    for (index, item) in voice.iter().enumerate() {
        if let StaffItem::Clef(clef) = item {
            old_clef = *clef;
        }
        // An ending would be a second one next to that of the first voice.
        if is_shared_sign(item) || matches!(item, StaffItem::Ending(_) | StaffItem::LineBreak | StaffItem::Rehearsal(_)) {
            continue;
        }
        if *item == StaffItem::Fermata {
            // On a barline it is up to the first voice too.
            let owner = items.iter().rev().find(|i| !is_hairpin_mark(i));
            if matches!(owner, Some(StaffItem::Barline(_))) {
                continue;
            }
        }
        // A fermata stays next to its note.
        let next = |(at, _): &(BarPlace, _)| *at <= place && *item != StaffItem::Fermata;
        while let Some((_, sign)) = signs.next_if(next) {
            if let StaffItem::Clef(clef) = sign {
                new_clef = *clef;
            }
            items.push(sign.clone());
        }
        if cursor.as_ref().is_some_and(|c| **c <= index) && at_cursor.is_none() {
            // On a sign, it stays there.
            let from = cursor.as_ref().map_or(index, |c| **c);
            let signs = voice[from..index].iter().filter(|i| is_shared_sign(i)).count();
            let at = items.len().saturating_sub(signs);
            let still_there = items[at..].iter().all(is_shared_sign);
            at_cursor = Some(if still_there { at } else { items.len() });
        }
        let mut item = item.clone();
        let shift = old_clef.center_diatonic_step() - new_clef.center_diatonic_step();
        match &mut item {
            StaffItem::Note(note) => note.pos += shift,
            StaffItem::Chord(notes) => notes.iter_mut().for_each(|n| n.pos += shift),
            StaffItem::Barline(kind) => *kind = barlines.get(place.0).copied().unwrap_or(*kind),
            _ => {}
        }
        advance(&mut place, &item);
        items.push(item);
    }
    while let Some((_, sign)) = signs.next_if(|(at, _)| *at <= place) {
        items.push(sign.clone());
    }
    if let Some(cursor) = cursor {
        *cursor = at_cursor.unwrap_or(items.len());
    }
    *voice = items;
}

/// A bar, and the time within it.
pub(crate) type BarPlace = (usize, u32);

/// The clefs and signatures of a voice, and where they are.
pub(crate) fn shared_signs(items: &[StaffItem]) -> Vec<(BarPlace, &StaffItem)> {
    let mut signs = Vec::new();
    let mut place = (0, 0);
    for item in items {
        if is_shared_sign(item) {
            signs.push((place, item));
        }
        advance(&mut place, item);
    }
    signs
}

pub(crate) fn barline_kinds(items: &[StaffItem]) -> Vec<BarlineType> {
    let kinds = items.iter().filter_map(|item| match item {
        StaffItem::Barline(kind) => Some(*kind),
        _ => None,
    });
    kinds.collect()
}

/// Moves a place past an item.
pub(crate) fn advance(place: &mut BarPlace, item: &StaffItem) {
    match item {
        StaffItem::Barline(_) => *place = (place.0 + 1, 0),
        _ => place.1 += item_ticks(item),
    }
}

/// The place of the cursor in the first voice of its staff, or the start of that voice. `None`
/// when it ends before the cursor's bar.
pub fn on_first(staves: &[Staff], cursor: Cursor, at_start: bool) -> Option<Cursor> {
    let staff_index = group(staves, cursor.staff_index).start;
    let items = &staves[staff_index].items;
    let place = Place::of(&staves[cursor.staff_index].items, cursor.item_index);
    let bars = items.iter().filter(|i| matches!(i, StaffItem::Barline(_))).count();
    let item_index = match at_start {
        true => 0,
        false if place.bar > bars => return None,
        false => place.find(items),
    };
    Some(Cursor { staff_index, item_index, ..cursor })
}

/// Moves the cursor to another voice of its staff, at the same place in the music. A voice that
/// isn't there yet is added, and one that ends before the cursor's bar gets rests up to it. A
/// voice left without any notes is taken out. `ids` changes with the entries of the score.
pub fn select(score: &mut Score, cursor: &mut Cursor, ids: &mut Vec<u32>, new_id: u32, voice: Voice) {
    let range = group(&score.staves, cursor.staff_index);
    let wanted = |staves: &[Staff], range: Range<usize>| {
        let mut others = range.clone().skip(1);
        match voice {
            Voice::Top => Some(range.start),
            _ => others.find(|&i| staves[i].voice == voice),
        }
    };
    if wanted(&score.staves, range.clone()) == Some(cursor.staff_index) {
        return;
    }
    let from = score.staves[cursor.staff_index].clone();
    let place = Place::of(&from.items, cursor.item_index);

    let empty = |staff: &Staff| staff.items.iter().all(|i| i.notes().is_empty());
    if cursor.staff_index > range.start && empty(&from) {
        let removed = remove_entry(score, ids, cursor.staff_index);
        cursor.staff_index -= 1;
        adopt(score, cursor, &removed);
    }
    let range = group(&score.staves, cursor.staff_index);
    let index = match wanted(&score.staves, range.clone()) {
        Some(index) => index,
        None => add_voice(score, ids, new_id, range, voice),
    };
    if index > group(&score.staves, index).start {
        let bar_start = Place { tick: 0, before_signs: true, ..place }.find(&from.items);
        fill_up(&mut score.staves[index], &from, bar_start);
    }
    cursor.staff_index = index;
    cursor.item_index = place.find(&score.staves[index].items);
}

/// Adds a voice without any music to the staff with these entries. Returns its index.
pub(crate) fn add_voice(
    score: &mut Score,
    ids: &mut Vec<u32>,
    new_id: u32,
    range: Range<usize>,
    voice: Voice,
) -> usize {
    let mut later = range.clone().skip(1);
    let index = later.find(|&i| score.staves[i].voice > voice).unwrap_or(range.end);
    let first = &score.staves[range.start];
    let opening = &first.items[..opening_end(&first.items)];
    let staff = Staff {
        voice,
        joined: StaffJoin::Apart,
        layout: Default::default(),
        items: opening.iter().filter(|i| is_shared_sign(i)).cloned().collect(),
        ..first.clone()
    };
    score.staves.insert(index, staff);
    ids.insert(index, new_id);
    for change in &mut score.tempo_map.changes {
        change.staff_index += usize::from(change.staff_index >= index);
    }
    index
}

fn remove_entry(score: &mut Score, ids: &mut Vec<u32>, index: usize) -> Staff {
    let removed = score.staves.remove(index);
    ids.remove(index);
    score.tempo_map.changes.retain_mut(|change| {
        let keep = change.staff_index != index;
        change.staff_index -= usize::from(change.staff_index > index);
        keep
    });
    removed
}

/// Index of the barline after the cursor, in voices that get theirs from the first one. Another one
/// before it would only be out of step.
pub(crate) fn shared_barline(score: &Score, cursor: &Cursor) -> Option<usize> {
    let items = &score.staves[cursor.staff_index].items;
    let next = (cursor.item_index..items.len())
        .find(|&i| matches!(items[i], StaffItem::Barline(_)));
    next.filter(|_| shares_staff(&score.staves, cursor.staff_index))
}

/// Adds the barline to a voice that ends in a full bar, before something is entered there. The
/// first voice shows that barline already, so a missing one would be hard to see.
pub(crate) fn close_full_bar(score: &mut Score, cursor: &mut Cursor) {
    let first = group(&score.staves, cursor.staff_index).start;
    let items = &score.staves[cursor.staff_index].items;
    if first == cursor.staff_index || cursor.item_index < items.len() {
        return;
    }
    let place = Place::of(items, items.len());
    let (numerator, denominator) = last_time(items).unwrap_or((4, 4));
    let mut barlines =
        score.staves[first].items.iter().filter(|i| matches!(i, StaffItem::Barline(_)));
    // In a bar longer than a whole note, more may still follow a whole rest.
    let whole = Meter::new(4, 4).measure;
    let measure = Meter::new(numerator, denominator).measure;
    let bar = items.rsplit(|i| matches!(i, StaffItem::Barline(_))).next().unwrap_or(&[]);
    let stretched = |i: &StaffItem| {
        matches!(i, StaffItem::Rest(d) | StaffItem::Space(d) if d.fills_bar.is_some()) && measure > whole
    };
    if place.tick == measure && !bar.iter().any(stretched) {
        if let Some(barline) = barlines.nth(place.bar).cloned() {
            score.staves[cursor.staff_index].items.push(barline);
            sync(score, cursor); // signatures at the start of the new bar
            cursor.item_index = score.staves[cursor.staff_index].items.len();
        }
    }
}

/// Takes away as much of the rests at `at` as something that lasts `ticks` would push out of the
/// bar. That way notes entered in the middle of a voice replace the rests it was filled up with.
pub(crate) fn make_room(items: &mut Vec<StaffItem>, at: usize, ticks: u32) {
    let is_barline = |i: &StaffItem| matches!(i, StaffItem::Barline(_));
    let start = items[..at].iter().rposition(is_barline).map_or(0, |i| i + 1);
    let end = items[at..].iter().position(is_barline).map_or(items.len(), |i| at + i);
    let (numerator, denominator) = last_time(&items[..end]).unwrap_or((4, 4));
    let filled: u32 = items[start..end].iter().map(item_ticks).sum();
    let too_long = (filled + ticks).saturating_sub(Meter::new(numerator, denominator).measure);
    let mut taken = 0;
    while taken < too_long && matches!(items.get(at), Some(StaffItem::Rest(_) | StaffItem::Space(_))) {
        taken += item_ticks(&items.remove(at));
    }
    items.splice(at..at, rests(taken.saturating_sub(too_long)));
}

/// How an item is drawn so that the voices on a staff stay apart.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Placement {
    /// Set by hand, or where several voices sound together. Otherwise the pitch decides.
    pub stem_up: Option<bool>,
    /// Whether other voices sound together with this item, so that it keeps to its own side.
    pub shared: bool,
    /// How far noteheads and rests move right to clear those of another voice.
    pub head_dx: f32,
    /// Further shifts of accidentals and dots, on top of `head_dx`.
    pub accidental_dx: f32,
    pub dots_dx: f32,
    /// Lines and spaces that a rest moves up.
    pub rest_steps: i32,
    /// A space, or a rest in a bar where its voice has no notes. It only keeps count, so it isn't
    /// printed.
    pub filler: bool,
}

/// Distance between noteheads side by side.
const HEAD_WIDTH: f32 = 15.0;
const WHOLE_HEAD_WIDTH: f32 = 20.0;
/// Keeps two stems on the same side of their notes apart.
const STEM_ROOM: f32 = 2.0;
const ACCIDENTAL_WIDTH: f32 = 11.0;
const REST_STEPS: i32 = 4;
/// Lines and spaces that a rest takes up above and below its middle.
const REST_REACH: i32 = 3;

/// The placement of every item on every entry of `staves`.
pub fn placements(staves: &[Staff]) -> Vec<Vec<Placement>> {
    groups(staves).into_iter().flat_map(|range| place_group(&staves[range])).collect()
}

fn place_group(voices: &[Staff]) -> Vec<Vec<Placement>> {
    let mut out: Vec<Vec<Placement>> =
        voices.iter().map(|v| v.items.iter().map(set_by_hand).collect()).collect();
    if voices.len() < 2 {
        return out;
    }
    // Which bars each voice has notes in
    let in_use: Vec<Vec<bool>> = voices
        .iter()
        .map(|voice| {
            let bars = voice.items.split(|i| matches!(i, StaffItem::Barline(_)));
            bars.map(|bar| bar.iter().any(|i| !i.notes().is_empty())).collect()
        })
        .collect();
    let has_notes = |voice: usize, bar: usize| in_use[voice].get(bar) == Some(&true);

    // Where each voice leaves its time to the others
    let spaces: Vec<Vec<Range<u32>>> = voices.iter().map(|v| spaces(&v.items)).collect();
    let sounds = |voice: usize, bar: usize, start: u32, end: u32| {
        // Spaces that follow each other are one, so an item is in one of them or in none.
        let left_out = spaces[voice].iter().any(|s| s.start <= start && end <= s.end && start < s.end);
        has_notes(voice, bar) && !left_out
    };

    let mut columns: BTreeMap<u32, Vec<(usize, usize)>> = BTreeMap::new();
    let mut rests = Vec::new();
    for (v, voice) in voices.iter().enumerate() {
        let (mut bar, mut tick) = (0, 0);
        for (i, item) in voice.items.iter().enumerate() {
            let placement = &mut out[v][i];
            let end = tick + item_ticks(item);
            // A bar without spaces is shared from start to end
            let among = |others: Range<usize>| {
                others.into_iter().any(|o| if o == v { has_notes(v, bar) } else { sounds(o, bar, tick, end) })
            };
            let alone = !(0..voices.len()).any(|o| o != v && sounds(o, bar, tick, end))
                && (0..voices.len()).any(|o| o != v && has_notes(o, bar));
            let shared = among(1..voices.len()) && !alone;
            let last = !among(v + 1..voices.len());
            let is_space = matches!(item, StaffItem::Space(_));
            placement.filler =
                is_space || v > 0 && !has_notes(v, bar) && matches!(item, StaffItem::Rest(_));
            if shared || v > 0 && placement.filler {
                placement.shared = true;
                placement.stem_up = placement.stem_up.or(Some(!last || v == 0));
                placement.rest_steps = match (v, last) {
                    (0, _) => REST_STEPS,
                    (_, true) => -REST_STEPS,
                    _ => 0,
                };
                if matches!(item, StaffItem::Rest(_)) && !placement.filler {
                    rests.push((tick, v, i));
                }
                if !item.notes().is_empty() && !item.is_grace() {
                    columns.entry(tick).or_default().push((v, i));
                }
            }
            bar += usize::from(matches!(item, StaffItem::Barline(_)));
            tick += item_ticks(item);
        }
    }
    for column in columns.values().filter(|c| c.len() > 1) {
        place_column(voices, column, &mut out);
    }
    for (tick, v, i) in rests {
        let at = out[v][i].rest_steps;
        let in_the_way = columns.get(&tick).into_iter().flatten().filter(|&&(other, note)| {
            voices[other].items[note].notes().iter().any(|n| (n.pos - at).abs() <= REST_REACH)
        });
        let right = in_the_way.map(|&(other, note)| out[other][note].head_dx + HEAD_WIDTH + STEM_ROOM);
        out[v][i].head_dx = right.fold(0.0, f32::max);
    }
    out
}

fn set_by_hand(item: &StaffItem) -> Placement {
    Placement {
        stem_up: item.stem_mode().up(),
        filler: matches!(item, StaffItem::Space(_)),
        ..Placement::default()
    }
}

/// The stretches of a voice that are left to the others.
fn spaces(items: &[StaffItem]) -> Vec<Range<u32>> {
    let mut found: Vec<Range<u32>> = Vec::new();
    let mut tick = 0;
    for item in items {
        let end = tick + item_ticks(item);
        if matches!(item, StaffItem::Space(_)) {
            match found.last_mut() {
                Some(last) if last.end == tick => last.end = end,
                _ => found.push(tick..end),
            }
        }
        tick = end;
    }
    found
}

/// Notes of one voice that start together with those of other voices.
struct Stack<'a> {
    notes: &'a [NoteEvent],
    up: bool,
    dx: f32,
}

impl Stack<'_> {
    fn base(&self) -> DurationBase {
        self.notes[0].duration.base
    }

    fn head_width(&self) -> f32 {
        if self.base() == DurationBase::Whole { WHOLE_HEAD_WIDTH } else { HEAD_WIDTH }
    }

    fn lowest(&self) -> i32 {
        self.notes.iter().map(|n| n.pos).min().unwrap_or(0)
    }

    fn highest(&self) -> i32 {
        self.notes.iter().map(|n| n.pos).max().unwrap_or(0)
    }

    /// Whether `below` can't stand right under this one.
    fn clashes(&self, below: &Stack) -> bool {
        let (a, b) = (self.notes[0].duration, below.notes[0].duration);
        // Black heads look the same whatever their flags are.
        let head = |base: DurationBase| base.quarter_units().max(1.0);
        let same_heads = head(a.base) == head(b.base) && a.dots == b.dots;
        if self.up == below.up {
            // Two stems in one line would read as a chord.
            return a.base != b.base || a.base.flag_count() > 0 || !same_heads;
        }
        match self.lowest() - below.highest() {
            0 => !same_heads || a.base == DurationBase::Whole,
            distance => distance < 2,
        }
    }
}

fn place_column(voices: &[Staff], column: &[(usize, usize)], out: &mut [Vec<Placement>]) {
    let mut stacks: Vec<Stack> = Vec::new();
    // Accidentals so far: how many places to the left, and their line or space
    let mut signs: Vec<(usize, i32, Accidental)> = Vec::new();
    for &(v, i) in column {
        let up = out[v][i].stem_up == Some(true);
        let mut stack = Stack { notes: voices[v].items[i].notes(), up, dx: 0.0 };
        // Next to every earlier voice that it clashes with
        while let Some(other) = stacks.iter().find(|s| {
            (s.dx - stack.dx).abs() < s.head_width().min(HEAD_WIDTH) && s.clashes(&stack)
        }) {
            stack.dx = other.dx + other.head_width() + STEM_ROOM;
        }

        let own: Vec<(i32, Accidental)> =
            stack.notes.iter().filter_map(|n| Some((n.pos, n.accidental?))).collect();
        let taken = |place: usize| {
            signs.iter().filter(|s| s.0 == place).any(|&(_, pos, sign)| {
                own.iter().any(|&(p, s)| (p - pos).abs() < 6 && (p, s) != (pos, sign))
            })
        };
        let place = (0..).find(|&place| !taken(place)).unwrap_or(0);
        signs.extend(own.iter().map(|&(pos, sign)| (place, pos, sign)));

        let placement = &mut out[v][i];
        placement.head_dx = stack.dx;
        placement.accidental_dx = -stack.dx - place as f32 * ACCIDENTAL_WIDTH;
        stacks.push(stack);
    }
    let rightmost = stacks.iter().map(|s| s.dx).fold(0.0, f32::max);
    for (&(v, i), stack) in column.iter().zip(&stacks) {
        out[v][i].dots_dx = rightmost - stack.dx;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::beaming::TICKS_PER_WHOLE;
    use crate::editor::{EditorCommand, EditorState};
    use crate::model::Duration;
    use crate::selection::Extent;

    fn run(ed: &mut EditorState, commands: &[EditorCommand]) {
        commands.iter().for_each(|c| ed.apply(c.clone()));
    }

    fn select(voice: Voice) -> EditorCommand {
        EditorCommand::SelectVoice { voice }
    }

    fn base(base: DurationBase) -> EditorCommand {
        EditorCommand::SetDurationBase { base }
    }

    fn lengths(items: &[StaffItem]) -> Vec<u32> {
        items.iter().map(item_ticks).filter(|t| *t > 0).collect()
    }

    const QUARTER: u32 = TICKS_PER_WHOLE / 4;

    /// One bar with four quarter notes over two half notes, and the cursor after the half notes.
    fn two_voices() -> EditorState {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        ed.cursor.pos = 2;
        run(&mut ed, &[InsertNote, InsertNote, InsertNote, InsertNote]);
        ed.cursor.pos = -3;
        run(&mut ed, &[select(Voice::Bottom), base(DurationBase::Half), InsertNote, InsertNote]);
        ed
    }

    #[test]
    fn voices_follow_the_staff_they_share() {
        let mut ed = EditorState::new();
        assert_eq!(groups(&ed.score.staves), [0..1, 1..2]);
        for voice in [Voice::Bottom, Voice::Middle] {
            let staff = Staff { voice, name: String::new(), ..ed.score.staves[0].clone() };
            ed.score.staves.insert(1, staff);
        }
        assert_eq!(groups(&ed.score.staves), [0..3, 3..4]);
        assert_eq!(group(&ed.score.staves, 2), 0..3);
        sync(&mut ed.score, &mut ed.cursor);
        assert_eq!(ed.score.staves[2].name, "Treble");
        assert_eq!(ed.score.staves[3].name, "Bass");
        // Without the first voice, the next one takes over the staff.
        ed.score.staves.remove(0);
        assert_eq!(groups(&ed.score.staves), [0..2, 2..3]);
    }

    #[test]
    fn a_second_voice_has_its_own_rhythm() {
        let ed = two_voices();
        assert_eq!(groups(&ed.score.staves), [0..2, 2..3]);
        assert_eq!(ed.staff_ids().len(), 3);
        assert_eq!(lengths(&ed.score.staves[0].items), [QUARTER; 4]);
        assert_eq!(lengths(&ed.score.staves[1].items), [2 * QUARTER; 2]);
        let placed = placements(&ed.score.staves);
        assert!(placed[0][3..].iter().all(|p| p.stem_up == Some(true) && p.head_dx == 0.0));
        assert!(placed[1][3..].iter().all(|p| p.stem_up == Some(false)));
        assert!(placed[2].iter().all(|p| *p == Placement::default()));
    }

    #[test]
    fn looking_at_an_empty_voice_leaves_nothing_behind() {
        let mut ed = two_voices();
        let score = ed.score.clone();
        run(&mut ed, &[select(Voice::Middle)]);
        assert_eq!(ed.score.staves.len(), 4);
        assert_eq!(ed.score.staves[1].voice, Voice::Middle);
        run(&mut ed, &[select(Voice::Top)]);
        assert_eq!(ed.score, score);
        assert_eq!(ed.staff_ids().len(), 3);
        // The last undo step is the last note entered, not the visit.
        run(&mut ed, &[EditorCommand::Undo]);
        assert_eq!(lengths(&ed.score.staves[1].items), [2 * QUARTER]);
    }

    #[test]
    fn a_voice_can_start_in_a_later_bar() {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        run(&mut ed, &[base(DurationBase::Whole), InsertNote, InsertBarline, InsertNote, InsertBarline]);
        run(&mut ed, &[MoveLeft, MoveLeft, select(Voice::Bottom), base(DurationBase::Half)]);
        assert_eq!(ed.cursor.item_index, ed.score.staves[1].items.len());
        run(&mut ed, &[InsertNote, InsertNote, InsertBarline]);
        let placed = placements(&ed.score.staves);
        let filler = placed[1].iter().filter(|p| p.filler).count();
        assert_eq!((filler, placed[0][3].stem_up, placed[0][5].stem_up), (1, None, Some(true)));

        // Notes in the first bar replace the rest there.
        run(&mut ed, &[JumpStaffStart, InsertNote]);
        assert_eq!(lengths(&ed.score.staves[1].items), [2 * QUARTER; 4]);
        assert!(matches!(ed.score.staves[1].items[4], StaffItem::Rest(_)));
        run(&mut ed, &[InsertNote]);
        assert!(ed.score.staves[1].items.iter().all(|i| !matches!(i, StaffItem::Rest(_))));
    }

    #[test]
    fn entering_in_the_middle_of_a_voice_goes_on_after_what_was_entered() {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        run(&mut ed, &[base(DurationBase::Whole), InsertNote, InsertBarline, InsertNote]);
        // The first bar of the lower voice is filled with a rest.
        run(&mut ed, &[select(Voice::Bottom), JumpStaffStart, base(DurationBase::Quarter)]);
        run(&mut ed, &[InsertNote, InsertRest, InsertNote, InsertRest]);
        let kinds = |ed: &EditorState| -> String {
            let items = ed.score.staves[1].items[3..].iter();
            items.map(|i| match i {
                StaffItem::Note(_) => 'n',
                StaffItem::Rest(_) => 'r',
                StaffItem::Barline(_) => '|',
                _ => '?',
            }).collect()
        };
        assert_eq!(kinds(&ed), "nrnr|");
        // A rest just entered isn't replaced, also when undo or backspace leads back to it.
        run(&mut ed, &[InsertNote]);
        assert_eq!(kinds(&ed), "nrnrn|");
        run(&mut ed, &[Undo, InsertNote, DeleteBefore, InsertNote]);
        assert_eq!(kinds(&ed), "nrnrn|");
        // The barline that is there is passed, and the next note starts the bar after it.
        run(&mut ed, &[InsertBarline, InsertNote]);
        assert_eq!(kinds(&ed), "nrnrn|n");

        // Back to the start, past the signatures shared with the top voice
        run(&mut ed, &[JumpStaffStart, MoveRight, DeleteBefore, InsertRest]);
        assert_eq!(kinds(&ed), "rnrn|n");
        run(&mut ed, &[JumpStaffStart]);
        for at in [2, 1, 0] {
            run(&mut ed, &[MoveLeft]);
            assert_eq!(ed.cursor.item_index, at);
        }
        run(&mut ed, &[MoveRight, MoveRight, MoveRight, InsertNote]);
        assert_eq!(kinds(&ed), "nnrn|n");
    }

    #[test]
    fn signatures_and_barlines_are_shared() {
        use crate::signatures::SignatureChange;
        use EditorCommand::*;
        let mut ed = two_voices();
        run(&mut ed, &[InsertBarline, InsertNote]);
        let set = |change| SetSignature { change, at_start: false, all_staves: true };
        let sounding = |ed: &EditorState| {
            crate::playback::build_timeline(&ed.score).events.iter().map(|e| e.key).collect::<Vec<_>>()
        };
        let before = sounding(&ed);
        // The first voice doesn't reach the second bar yet, so nothing can be set there.
        run(&mut ed, &[set(SignatureChange::Key(2))]);
        assert!(ed.notice.is_some());
        assert_eq!(sounding(&ed), before);
        run(&mut ed, &[JumpStaffStart, set(SignatureChange::Clef(ClefType::Bass)), CycleBarline]);
        assert_eq!(ed.cursor.staff_index, 1);
        assert_eq!(sounding(&ed), before);
        for staff in &ed.score.staves[..2] {
            assert_eq!(staff.items[0], StaffItem::Clef(ClefType::Bass));
        }

        run(&mut ed, &[select(Voice::Top), JumpStaffEnd, InsertBarline, CycleBarline]);
        let barline = StaffItem::Barline(BarlineType::RepeatStart);
        assert!(ed.score.staves[..2].iter().all(|s| s.items.contains(&barline)));
        // Deleting backwards passes over signs that the other voice shows.
        run(&mut ed, &[set(SignatureChange::Key(3)), select(Voice::Bottom)]);
        let first_of_bar = ed.score.staves[1].items.iter().position(|i| *i == barline).unwrap() + 2;
        ed.cursor.item_index = first_of_bar - 1;
        run(&mut ed, &[DeleteBefore]);
        assert!(!ed.score.staves[1].items.contains(&barline));
    }

    #[test]
    fn noteheads_and_accidentals_of_two_voices_stay_apart() {
        let place = |a: (i32, DurationBase), b: (i32, DurationBase)| {
            let mut ed = EditorState::new();
            for (voice, (pos, length)) in [(Voice::Top, a), (Voice::Bottom, b)] {
                run(&mut ed, &[select(voice), base(length)]);
                ed.cursor.pos = pos;
                run(&mut ed, &[EditorCommand::ToggleAccidental { accidental: Accidental::Sharp }]);
                run(&mut ed, &[EditorCommand::InsertNote]);
            }
            placements(&ed.score.staves)[1][3]
        };
        use DurationBase::*;
        assert_eq!(place((2, Quarter), (0, Half)).head_dx, 0.0);
        assert!(place((1, Quarter), (0, Quarter)).head_dx > 0.0);
        assert!(place((0, Quarter), (3, Quarter)).head_dx > 0.0);
        // Both voices on one note share its head, unless the heads differ.
        assert_eq!(place((0, Quarter), (0, Eighth)).head_dx, 0.0);
        assert_eq!(place((0, Quarter), (0, Eighth)).accidental_dx, 0.0);
        assert!(place((0, Quarter), (0, Half)).head_dx > 0.0);
        assert_eq!(place((2, Quarter), (0, Half)).accidental_dx, -ACCIDENTAL_WIDTH);
        assert_eq!(place((8, Quarter), (0, Half)).accidental_dx, 0.0);
    }

    #[test]
    fn copies_go_to_the_same_voices() {
        use EditorCommand::*;
        let mut ed = two_voices();
        // Both voices, from the first staff onto the second
        run(&mut ed, &[JumpStaffStart, Extend { to: Extent::StaffEnd }, Copy]);
        assert_eq!(ed.selection.as_ref().unwrap().on_staff(0), None);
        let (left, right) = ((60, 100), (2000, 130));
        run(&mut ed, &[SelectArea { x1: left.0, y1: left.1, x2: right.0, y2: right.1 }, Copy]);
        assert!(ed.selection.as_ref().unwrap().on_staff(0).is_some());
        assert!(ed.selection.as_ref().unwrap().on_staff(1).is_some());
        run(&mut ed, &[select(Voice::Top), StaffDown, Paste]);
        assert_eq!(groups(&ed.score.staves), [0..2, 2..4]);
        assert_eq!(ed.staff_ids().len(), 4);
        assert_eq!(lengths(&ed.score.staves[2].items), [QUARTER; 4]);
        assert_eq!(lengths(&ed.score.staves[3].items), [2 * QUARTER; 2]);
        run(&mut ed, &[Undo]);
        assert_eq!(ed.staff_ids().len(), 3);
    }

    #[test]
    fn a_click_finds_the_voice_of_the_note() {
        let mut ed = two_voices();
        let scene = crate::layout::build_layout(&ed);
        let cursor_x = scene.cursor.x as i32;
        let xs = crate::spacing::system_item_xs(&ed.score.staves, crate::layout::first_item_x(&ed.score));
        let x = xs[0][3] as i32 + 16;
        let y = |pos: i32| (crate::layout::first_staff_top(&ed.score) + 24.0) as i32 - pos * 6;
        let (high, low) = (y(2), y(-3));
        run(&mut ed, &[EditorCommand::PointAt { x, y: high, extend: false }]);
        assert_eq!(ed.cursor.staff_index, 0);
        run(&mut ed, &[EditorCommand::PointAt { x, y: low, extend: false }]);
        assert_eq!(ed.cursor.staff_index, 1);
        // Where there is no note, the voice stays.
        run(&mut ed, &[EditorCommand::PointAt { x: cursor_x, y: high, extend: false }]);
        assert_eq!(ed.cursor.staff_index, 1);
    }

    #[test]
    fn a_full_bar_is_closed_like_in_the_first_voice() {
        use EditorCommand::*;
        let mut ed = two_voices();
        run(&mut ed, &[InsertNote]);
        let is_barline = |i: &&StaffItem| matches!(i, StaffItem::Barline(_));
        let count = |ed: &EditorState| ed.score.staves[1].items.iter().filter(is_barline).count();
        assert_eq!(count(&ed), 0); // the first voice has none either
        run(&mut ed, &[Undo, select(Voice::Top), InsertBarline, select(Voice::Bottom)]);
        assert_eq!(count(&ed), 1); // filled up to the cursor's bar
        run(&mut ed, &[DeleteBefore, InsertNote]);
        assert_eq!(count(&ed), 1);
        assert_eq!(crate::spacing::miscounted_bars(&ed.score.staves[1]), []);
        run(&mut ed, &[Undo]);
        assert_eq!(count(&ed), 0);
    }

    #[test]
    fn a_barline_that_is_there_already_is_passed() {
        use EditorCommand::*;
        let mut ed = two_voices();
        run(&mut ed, &[InsertBarline, JumpStaffStart]);
        let before = ed.score.clone();
        run(&mut ed, &[InsertBarline]);
        assert_eq!(ed.score, before);
        assert_eq!(ed.cursor.item_index, ed.score.staves[1].items.len());
    }

    #[test]
    fn rests_stand_beside_notes_in_their_way() {
        let note = |pos| StaffItem::Note(NoteEvent { pos, ..NoteEvent::default() });
        let rest = StaffItem::Rest(Duration::default());
        let voice = |voice, items| Staff { voice, items, ..Score::new_starter().staves[0].clone() };
        let placed = placements(&[
            voice(Voice::Top, vec![note(1), note(8)]),
            voice(Voice::Middle, vec![rest.clone(), rest, note(0)]),
            voice(Voice::Bottom, vec![note(-6)]),
        ]);
        assert!(placed[1][0].head_dx > 0.0);
        assert_eq!(placed[1][1].head_dx, 0.0);
    }

    #[test]
    fn rests_give_way_to_what_is_entered() {
        let rest = |base| StaffItem::Rest(Duration { base, ..Duration::default() });
        let mut items = vec![rest(DurationBase::Whole), StaffItem::Barline(BarlineType::Single)];
        make_room(&mut items, 0, QUARTER);
        assert_eq!(lengths(&items).iter().sum::<u32>(), 3 * QUARTER);
        make_room(&mut items, 0, 4 * QUARTER);
        assert_eq!(items.len(), 1);
    }
}
