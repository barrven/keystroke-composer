//! Taking parts out of a score, to print them on their own or to show only them.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::arrange;
use crate::beaming::item_ticks;
use crate::endings::endings_to_follow;
use crate::hairpins::is_played;
use crate::line_breaks;
use crate::editor::Cursor;
use crate::jumps::marks_missing;
use crate::rehearsal;
use crate::model::{Score, Staff, StaffItem, StaffJoin, TempoMark};
use crate::staff_groups;
use crate::voices::{groups, shares_staff};

/// The staves one player reads from.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Part {
    pub name: String,
    pub staves: Vec<usize>,
}

/// Every part of the score. Staves next to each other with the same name are one part, such as
/// both hands of a piano, and so are staves joined by a brace. Voices stay with the staff they
/// share.
pub fn list_parts(score: &Score) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for (index, staff) in score.staves.iter().enumerate() {
        let name = part_name(&staff.name);
        let braced = staff.joined == StaffJoin::Brace;
        match parts.last_mut() {
            Some(part) if index > 0 && braced => {
                let known = part.name.split(", ").any(|n| n == name);
                if is_unnamed(&part.name) {
                    part.name = name.to_string();
                } else if !known && !is_unnamed(name) {
                    part.name = format!("{}, {name}", part.name);
                }
                part.staves.push(index);
            }
            Some(part)
                if shares_staff(&score.staves, index)
                    || part.name == name && !is_unnamed(name) =>
            {
                part.staves.push(index);
            }
            _ => parts.push(Part {
                name: name.to_string(),
                staves: vec![index],
            }),
        }
    }
    // Names have to tell the parts apart.
    let names: Vec<String> = parts.iter().map(|p| p.name.clone()).collect();
    for part in &mut parts {
        let before = 0..part.staves[0];
        let number = before.filter(|&i| !shares_staff(&score.staves, i)).count() + 1;
        if is_unnamed(&part.name) {
            part.name = format!("Staff {number}");
        } else if names.iter().filter(|n| **n == part.name).count() > 1 {
            part.name = format!("{} (staff {number})", part.name);
        }
    }
    parts
}

/// The staff's name without the ` (staff 2)` and ` (voice 2)` that imports add to staves of one
/// instrument.
pub(crate) fn part_name(staff_name: &str) -> &str {
    let mut name = staff_name.trim();
    for label in [" (voice ", " (staff "] {
        if let Some((rest, number)) = name.strip_suffix(')').and_then(|n| n.rsplit_once(label)) {
            if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) {
                name = rest.trim_end();
            }
        }
    }
    name
}

/// `Staff` is what NoteWorthy files without staff names get.
fn is_unnamed(name: &str) -> bool {
    name.is_empty() || name == "Staff"
}

/// The score with only these staves, which must exist and be in order. Tempo marks, endings,
/// rehearsal marks and marks such as D.C. are written once for all staves, so the part gets those that stand on
/// the others. Its staves have no names: the name of the part is printed at the top of the page.
pub fn extract(score: &Score, indices: &[usize]) -> Score {
    let mut staves: Vec<Staff> = indices.iter().map(|&i| score.staves[i].clone()).collect();
    take_shared_marks(score, indices, &mut staves);
    let marks = rehearsal::of(score);
    let is_whole_score = indices.len() == score.staves.len();
    for staff in &mut staves {
        // A part has fewer notes on a line, so the breaks of the score don't suit it.
        staff.items.retain(|i| is_whole_score || *i != StaffItem::LineBreak);
        staff.name.clear();
    }
    if let Some(first) = staves.first_mut() {
        first.joined = StaffJoin::Apart; // the staff above may be in another part
    }
    let mut part = Score {
        metadata: score.metadata.clone(),
        staves,
        tempo_map: score.tempo_map.clone(),
    };
    // A part has other lines, so what was moved in the score doesn't fit it.
    arrange::clear(&mut part);
    rehearsal::set(&mut part, &mut Cursor::default(), &marks);
    part
}

/// Gives the first of some staves of a score the endings, tempo marks and marks such as D.C. that
/// are only on the others, as they hold for all. Returns where each of its items, and its end, was
/// before; one that was added has the place of what comes after it.
fn take_shared_marks(score: &Score, indices: &[usize], staves: &mut [Staff]) -> Vec<usize> {
    let Some((first, others)) = staves.split_first_mut() else { return Vec::new() };
    let mut origin: Vec<usize> = (0..=first.items.len()).collect();
    let mut add = |items: &mut Vec<StaffItem>, at: usize, item: StaffItem| {
        items.insert(at, item);
        origin.insert(at, origin[at]);
    };
    let has_ending = |s: &Staff| s.items.iter().any(|i| matches!(i, StaffItem::Ending(_)));
    if !has_ending(first) && !others.iter().any(has_ending) {
        let endings = &endings_to_follow(&score.staves)[indices[0]];
        for (&at, &passes) in endings.iter().rev() {
            add(&mut first.items, at, StaffItem::Ending(passes));
        }
    }

    let known: Vec<Staff> = [&*first].into_iter().chain(&*others).cloned().collect();
    for (at, mark) in marks_missing(&first.items, &known, &score.staves).into_iter().rev() {
        add(&mut first.items, at, StaffItem::Flow(mark));
    }

    let mut tempos = BTreeMap::new();
    for staff in &score.staves {
        tempos.extend(tempo_marks(staff));
    }
    for staff in [&*first].into_iter().chain(&*others) {
        for (tick, _) in tempo_marks(staff) {
            tempos.remove(&tick);
        }
    }
    for (tick, mark) in tempos {
        if let Some(at) = place_for_mark(&first.items, tick) {
            add(&mut first.items, at, StaffItem::Tempo(mark));
        }
    }
    origin
}

/// Some staves of a score as they are on the page when the others are hidden.
pub(crate) struct Selected {
    pub score: Score,
    /// Which staves of the whole score these are, in order.
    pub staves: Vec<usize>,
    /// For each of them the index in the whole score of every item, and of the end. Marks taken
    /// over from other staves have that of what comes after them.
    indices: Vec<Vec<usize>>,
}

impl Selected {
    /// From a place in `score` to the one in the whole score.
    pub fn in_score(&self, staff: usize, index: usize) -> (usize, usize) {
        let indices = &self.indices[staff];
        (self.staves[staff], indices[index.min(indices.len() - 1)])
    }

    /// The other way around; `None` on a staff that isn't there.
    pub fn in_copy(&self, staff: usize, index: usize) -> Option<(usize, usize)> {
        let copy = self.staves.iter().position(|&s| s == staff)?;
        Some((copy, self.indices[copy].partition_point(|&i| i <= index).saturating_sub(1)))
    }

    /// Whether an item was taken over from another staff.
    pub fn is_added(&self, staff: usize, index: usize) -> bool {
        matches!(self.indices[staff].get(index..index + 2), Some([a, b]) if a == b)
    }

    fn add(&mut self, (staff, at): (usize, usize), item: StaffItem) {
        self.score.staves[staff].items.insert(at, item);
        let index = self.indices[staff][at];
        self.indices[staff].insert(at, index);
    }
}

/// The score with only these staves, which must exist, be in order, and have all their voices.
/// Unlike a part from `extract`, it keeps the names of the staves and the line breaks.
pub(crate) fn select(score: &Score, indices: &[usize]) -> Selected {
    let mut staves: Vec<Staff> = indices.iter().map(|&i| score.staves[i].clone()).collect();
    let first = take_shared_marks(score, indices, &mut staves);
    let others = staves.iter().skip(1).map(|s| (0..=s.items.len()).collect());
    let origins = std::iter::once(first).chain(others).collect();

    let rows = groups(&score.staves).into_iter().enumerate();
    let rows: Vec<usize> = rows.filter(|(_, g)| indices.contains(&g.start)).map(|(row, _)| row).collect();
    let joins = staff_groups::reordered(&staff_groups::joins(&score.staves), &rows);
    staff_groups::set_joins(&mut staves, &joins);

    let mut copy = Score { metadata: score.metadata.clone(), staves, tempo_map: score.tempo_map.clone() };
    // The lines are others, so what was moved in the full score doesn't fit them.
    arrange::clear(&mut copy);
    let (marks, breaks) = (rehearsal::of(&copy), line_breaks::of(&copy));
    let mut selected = Selected { score: copy, staves: indices.to_vec(), indices: origins };
    for (bar, label) in rehearsal::of(score).into_iter().filter(|(bar, _)| !marks.contains_key(bar)) {
        if let Some(place) = rehearsal::place(&selected.score.staves, bar) {
            selected.add(place, StaffItem::Rehearsal(label));
        }
    }
    for count in line_breaks::of(score).difference(&breaks) {
        if let Some(place) = line_breaks::place(&selected.score.staves, *count) {
            selected.add(place, StaffItem::LineBreak);
        }
    }
    selected
}

/// Every tempo mark with the time it stands at.
fn tempo_marks(staff: &Staff) -> Vec<(u32, TempoMark)> {
    let mut tick = 0;
    let mut marks = Vec::new();
    for item in &staff.items {
        if let StaffItem::Tempo(mark) = item {
            marks.push((tick, mark.clone()));
        }
        tick += item_ticks(item);
    }
    marks
}

/// Index at which to insert a mark for `tick`: before the note or rest that sounds then, which
/// keeps it in the right bar when that one started earlier. `None` after the end of the staff.
fn place_for_mark(items: &[StaffItem], tick: u32) -> Option<usize> {
    let mut end = 0;
    let sounding = items.iter().position(|item| {
        end += item_ticks(item);
        end > tick
    })?;
    let leading = items[..sounding].iter().rev().take_while(|item| {
        // Grace notes, dynamics and text belong to the note after them.
        is_played(item) && item_ticks(item) == 0
            || matches!(item, StaffItem::Dynamic(_) | StaffItem::Text(_))
    });
    Some(sounding - leading.count())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::endings::EndingPasses;
    use crate::model::{BarlineType, Duration, DurationBase, NoteEvent, Voice};

    const BAR: StaffItem = StaffItem::Barline(BarlineType::Single);

    fn note(base: DurationBase) -> StaffItem {
        StaffItem::Note(NoteEvent {
            duration: Duration { base, ..Default::default() },
            ..Default::default()
        })
    }

    fn score(staves: &[(&str, Vec<StaffItem>)]) -> Score {
        let mut score = Score::new_starter();
        let blank = score.staves[0].clone();
        score.staves = staves
            .iter()
            .map(|(name, items)| Staff {
                name: name.to_string(),
                items: items.clone(),
                ..blank.clone()
            })
            .collect();
        score
    }

    fn parts(names: &[&str]) -> Vec<(String, Vec<usize>)> {
        let staves: Vec<_> = names.iter().map(|n| (*n, Vec::new())).collect();
        let parts = list_parts(&score(&staves));
        parts.into_iter().map(|p| (p.name, p.staves)).collect()
    }

    #[test]
    fn staves_joined_by_a_brace_are_one_part() {
        let names = ["Flute", "Right", "Left", "Violin 1", "Violin 2"];
        let mut score = score(&names.map(|n| (n, Vec::new())));
        score.staves[2].joined = StaffJoin::Brace;
        score.staves[4].joined = StaffJoin::Bracket;
        let parts = list_parts(&score);
        let found: Vec<_> = parts.iter().map(|p| (p.name.as_str(), &p.staves[..])).collect();
        let expected: [(&str, &[usize]); 4] =
            [("Flute", &[0]), ("Right, Left", &[1, 2]), ("Violin 1", &[3]), ("Violin 2", &[4])];
        assert_eq!(found, expected);
        let joins = |indices: &[usize]| crate::staff_groups::joins(&extract(&score, indices).staves);
        assert_eq!(joins(&[1, 2]), [StaffJoin::Apart, StaffJoin::Brace]);
        assert_eq!(joins(&[4]), [StaffJoin::Apart]);
    }

    #[test]
    fn staves_of_one_instrument_are_one_part() {
        let expected = [("Flute", vec![0, 1]), ("Piano", vec![2, 3, 4]), ("Harp", vec![5, 6])];
        let names = [
            "Flute",
            "Flute (voice 2)",
            "Piano",
            "Piano (staff 2)",
            "Piano (staff 2) (voice 2)",
            "Harp",
            "Harp ",
        ];
        assert_eq!(parts(&names), expected.map(|(n, s)| (n.to_string(), s)));
    }

    #[test]
    fn parts_can_be_told_apart() {
        let expected = [
            ("Staff 1", vec![0]),
            ("Staff 2", vec![1]),
            ("Violin (staff 3)", vec![2]),
            ("Horn (in F)", vec![3]),
            ("Violin (staff 5)", vec![4]),
            ("Staff 6", vec![5]),
        ];
        let names = ["Staff", "Staff", "Violin", "Horn (in F)", "Violin", ""];
        assert_eq!(parts(&names), expected.map(|(n, s)| (n.to_string(), s)));
    }

    #[test]
    fn voices_stay_with_their_staff() {
        let names = ["", "", "Violin", "Violin"];
        let mut score = score(&names.map(|n| (n, Vec::new())));
        score.staves[1].voice = Voice::Bottom;
        score.staves[3].voice = Voice::Bottom;
        let staves: Vec<_> = list_parts(&score).into_iter().map(|p| p.staves).collect();
        assert_eq!(staves, [vec![0, 1], vec![2, 3]]);
        assert_eq!(extract(&score, &[2, 3]).staves[1].voice, Voice::Bottom);
    }

    #[test]
    fn a_part_gets_the_tempo_marks_and_endings_of_the_top_staff() {
        use DurationBase::{Half, Whole};
        let first = StaffItem::Ending(EndingPasses::from_numbers([1]));
        let second = StaffItem::Ending(EndingPasses::from_numbers([2]));
        let repeat = StaffItem::Barline(BarlineType::RepeatEnd);
        let grace = StaffItem::Note(NoteEvent { grace: true, ..Default::default() });
        let top = vec![
            StaffItem::tempo(120),
            note(Whole),
            BAR,
            first.clone(),
            note(Half),
            StaffItem::tempo(60),
            note(Half),
            repeat.clone(),
            second.clone(),
            StaffItem::tempo(90),
            note(Whole),
            BAR,
            StaffItem::tempo(40),
        ];
        let key = StaffItem::KeySignature(2);
        let low = vec![
            key.clone(),
            note(Whole),
            BAR,
            note(Whole),
            repeat.clone(),
            grace.clone(),
            note(Whole),
            BAR,
        ];
        let score = score(&[("Violin", top.clone()), ("Cello", low)]);
        let part = extract(&score, &[1]);
        assert_eq!(part.staves.len(), 1);
        assert_eq!(part.staves[0].name, "");
        assert_eq!(
            part.staves[0].items,
            [
                key,
                StaffItem::tempo(120),
                note(Whole),
                BAR,
                first,
                StaffItem::tempo(60),
                note(Whole),
                repeat,
                second,
                StaffItem::tempo(90),
                grace,
                note(Whole),
                BAR,
            ]
        );
        // Nothing is doubled where the marks already are.
        assert_eq!(extract(&score, &[0]).staves[0].items, top);
        assert_eq!(extract(&score, &[0, 1]).staves[1].items, score.staves[1].items);
    }
}
