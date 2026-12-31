//! Tuplets: several equal parts in the time of another number of them, such as three eighths in
//! the time of two.
//!
//! Every note keeps its own `Duration::tuplet`. Which notes belong together isn't saved; `groups`
//! works it out from how long they are, and drawing, beaming and the file formats all go by that.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::model::{Duration, Score, StaffItem};
use crate::selected_notes::notes_mut;
use crate::signatures::last_time;
use crate::voices::Placement;

/// `actual` parts in the time of `normal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Tuplet {
    pub actual: u8,
    pub normal: u8,
}

/// Enough for written lengths, without tuplets, to be whole numbers.
const WRITTEN: u32 = 64;

impl Tuplet {
    pub const TRIPLET: Self = Self { actual: 3, normal: 2 };

    /// `None` for those that the app has no exact lengths for.
    pub fn new(actual: u32, normal: u32) -> Option<Self> {
        let fits = (2..=9).contains(&actual) && (1..=12).contains(&normal) && actual != normal;
        // With 8 parts, only simpler fractions such as 8 in the time of 6 come out even.
        let even = actual != 8 || normal % 2 == 0;
        (fits && even).then_some(Self { actual: actual as u8, normal: normal as u8 })
    }

    /// The usual one with this many parts. In 6/8 and the like they fill a dotted beat.
    pub fn usual(actual: u8, (numerator, denominator): (u8, u8)) -> Option<Self> {
        let compound = denominator >= 8 && numerator > 3 && numerator % 3 == 0;
        let normal = match actual {
            2 | 4 => 3,
            3 => 2,
            5 | 7 | 9 if compound => 6,
            5..=7 => 4,
            8 => 6,
            _ => 8,
        };
        Self::new(actual.into(), normal)
    }

    /// Whether it changes lengths as a triplet does, such as 6 in the time of 4.
    pub fn is_like_triplet(self) -> bool {
        self.actual * 2 == self.normal * 3
    }
}

/// Notes and rests that make up one tuplet, by item index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Group {
    pub items: Vec<usize>,
    pub tuplet: Tuplet,
    /// Whether they add up to all of its parts.
    pub complete: bool,
}

/// Length of a note, chord or rest; `None` for grace notes and everything else.
fn duration(item: &StaffItem) -> Option<Duration> {
    match item {
        StaffItem::Rest(duration) | StaffItem::Space(duration) => Some(*duration),
        _ if item.is_grace() => None,
        _ => item.notes().first().map(|n| n.duration),
    }
}

fn set(item: &mut StaffItem, tuplet: Option<Tuplet>) {
    match item {
        StaffItem::Rest(duration) | StaffItem::Space(duration) => duration.tuplet = tuplet,
        _ if item.is_grace() => {}
        _ => notes_mut(item).iter_mut().for_each(|n| n.duration.tuplet = tuplet),
    }
}

/// The tuplets of a staff. Each ends as soon as its notes add up to all of its parts, counted in
/// the shortest note value among them, and at the latest at the barline.
pub(crate) fn groups(items: &[StaffItem]) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    let mut open = false;
    let (mut total, mut shortest) = (0, u32::MAX);
    for (index, item) in items.iter().enumerate() {
        if matches!(item, StaffItem::Barline(_)) {
            open = false;
        }
        let Some(duration) = duration(item) else { continue };
        let Some(tuplet) = duration.tuplet else {
            open = false;
            continue;
        };
        if !open || out.last().is_some_and(|g| g.tuplet != tuplet) {
            out.push(Group { items: Vec::new(), tuplet, complete: false });
            (total, shortest) = (0, u32::MAX);
        }
        let Some(group) = out.last_mut() else { continue };
        group.items.push(index);
        total += Duration { tuplet: None, fills_bar: None, ..duration }.ticks(WRITTEN);
        shortest = shortest.min(Duration { base: duration.base, ..Duration::default() }.ticks(WRITTEN));
        group.complete = group.items.len() > 1 && total % (u32::from(tuplet.actual) * shortest) == 0;
        open = !group.complete;
    }
    out
}

/// Room that a bracket takes over or under the notes.
pub(crate) const BRACKET_ROOM: f32 = 18.0;

/// Brackets go above, but on their own side when several voices sound together.
pub(crate) fn bracket_below(first: &Placement) -> bool {
    first.shared && first.stem_up == Some(false)
}

/// Makes the selected notes and rests of each staff tuplets of `actual` parts, or ordinary ones
/// when they already are.
pub(crate) fn toggle(
    score: &mut Score,
    ranges: &[(usize, Range<usize>)],
    actual: u8,
) -> Result<(), String> {
    let has = |item: &StaffItem| duration(item)?.tuplet.map(|t| t.actual);
    let selected = |score: &Score| -> Vec<Option<u8>> {
        let items = ranges.iter().flat_map(|(staff, range)| &score.staves[*staff].items[range.clone()]);
        items.filter(|i| duration(i).is_some()).map(has).collect()
    };
    let now = selected(score);
    if now.is_empty() {
        return Err("There are no notes or rests in the selection".into());
    }
    if now.iter().all(|t| *t == Some(actual)) {
        // The rest of a tuplet makes no sense without the selected part.
        for (staff, range) in ranges {
            let items = &mut score.staves[*staff].items;
            for group in groups(items) {
                if group.items.iter().any(|i| range.contains(i)) {
                    group.items.iter().for_each(|&i| set(&mut items[i], None));
                }
            }
        }
        return Ok(());
    }
    for (staff, range) in ranges {
        let items = &mut score.staves[*staff].items;
        let time = last_time(&items[..range.start]).unwrap_or((4, 4));
        let tuplet = Tuplet::usual(actual, time);
        items[range.clone()].iter_mut().for_each(|item| set(item, tuplet));
        if groups(&items[range.clone()]).iter().any(|g| !g.complete) {
            return Err(format!(
                "Highlight notes that add up to {actual} equal parts, such as {actual} eighths"
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::beaming::{item_ticks, TICKS_PER_WHOLE};
    use crate::editor::{EditorCommand::*, EditorState};
    use crate::model::{BarlineType, DurationBase, NoteEvent};
    use crate::selection::Extent;
    use DurationBase::*;

    fn note(base: DurationBase, dots: u8, tuplet: Option<Tuplet>) -> StaffItem {
        let duration = Duration { base, dots, tuplet, fills_bar: None, bars: 1 };
        StaffItem::Note(NoteEvent { duration, ..Default::default() })
    }

    fn sizes(notes: &[(DurationBase, u8)], tuplet: Tuplet) -> Vec<(usize, bool)> {
        let items: Vec<_> = notes.iter().map(|&(base, dots)| note(base, dots, Some(tuplet))).collect();
        groups(&items).iter().map(|g| (g.items.len(), g.complete)).collect()
    }

    /// The starter score with these notes, all of them selected.
    fn selected(bases: &[DurationBase]) -> EditorState {
        let mut ed = EditorState::new();
        for &base in bases {
            ed.apply(SetDurationBase { base });
            ed.apply(InsertNote);
        }
        bases.iter().for_each(|_| ed.apply(Extend { to: Extent::Left }));
        ed
    }

    fn length(ed: &EditorState) -> u32 {
        ed.score.staves[0].items.iter().map(item_ticks).sum()
    }

    #[test]
    fn notes_are_grouped_until_all_parts_are_there() {
        let three = Tuplet::TRIPLET;
        assert_eq!(sizes(&[(Eighth, 0); 6], three), [(3, true), (3, true)]);
        assert_eq!(sizes(&[(Quarter, 0), (Eighth, 0), (Eighth, 0)], three), [(2, true), (1, false)]);
        assert_eq!(sizes(&[(Eighth, 1), (Sixteenth, 0), (Eighth, 0)], three), [(3, true)]);
        let five = Tuplet::new(5, 4).unwrap();
        assert_eq!(sizes(&[(Sixteenth, 0); 5], five), [(5, true)]);
        assert_eq!(sizes(&[(Eighth, 0), (Eighth, 0), (Sixteenth, 0)], five), [(3, true)]);
        assert_eq!(sizes(&[(Sixteenth, 0); 4], five), [(4, false)]);

        let bar = StaffItem::Barline(BarlineType::Single);
        let split = [note(Eighth, 0, Some(three)), bar, note(Quarter, 0, Some(three))];
        assert_eq!(groups(&split).len(), 2);
    }

    #[test]
    fn a_number_makes_a_tuplet_of_the_selection_and_takes_it_away() {
        for (actual, normal) in [(3, 2), (4, 3), (5, 4), (6, 4), (7, 4), (8, 6), (9, 8)] {
            let mut ed = selected(&vec![Sixteenth; actual]);
            let plain = ed.score.clone();
            let entry = ed.entry;
            let press = ToggleTuplet { notes: actual as u8 };
            ed.apply(press.clone());
            assert_eq!(length(&ed), TICKS_PER_WHOLE / 16 * normal, "{actual}");
            assert_eq!(ed.entry, entry);
            assert_eq!(groups(&ed.score.staves[0].items).len(), 1);
            ed.apply(press);
            assert_eq!(ed.score, plain);
            ed.apply(Undo);
            ed.apply(Undo);
            assert_eq!(ed.score, plain);
        }
    }

    #[test]
    fn notes_that_do_not_add_up_are_left_alone() {
        let mut ed = selected(&[Eighth; 4]);
        let before = ed.score.clone();
        ed.apply(ToggleTuplet { notes: 5 });
        assert_eq!(ed.score, before);
        assert!(ed.status().notice.unwrap().contains("5 equal parts"));
        // One number changes into another, and one note takes the whole tuplet with it.
        let mut ed = selected(&[Eighth; 6]);
        let before = ed.score.clone();
        ed.apply(ToggleTuplet { notes: 3 });
        ed.apply(ToggleTuplet { notes: 6 });
        assert_eq!(groups(&ed.score.staves[0].items).len(), 1);
        ed.apply(ClearSelection);
        ed.apply(JumpStaffEnd);
        ed.apply(Extend { to: Extent::Left });
        ed.apply(ToggleTuplet { notes: 6 });
        assert_eq!(ed.score, before);
    }

    #[test]
    fn without_a_selection_it_is_for_the_next_notes() {
        let mut ed = EditorState::new();
        ed.apply(SetDurationBase { base: Eighth });
        ed.apply(ToggleTuplet { notes: 5 });
        assert_eq!(ed.status().tuplet, Some(5));
        (0..5).for_each(|_| ed.apply(InsertNote));
        assert_eq!(length(&ed), TICKS_PER_WHOLE / 2);
        ed.apply(ToggleTuplet { notes: 5 });
        assert_eq!(ed.status().tuplet, None);
    }

    #[test]
    fn compound_time_has_its_own_tuplets() {
        let normal = |actual, time| Tuplet::usual(actual, time).unwrap().normal;
        assert_eq!([2, 3, 4, 5, 7].map(|n| normal(n, (6, 8))), [3, 2, 3, 6, 6]);
        assert_eq!([5, 7, 9].map(|n| normal(n, (3, 4))), [4, 4, 8]);
        assert_eq!(normal(5, (3, 8)), 4);
    }

    #[test]
    fn every_length_is_exact() {
        for actual in 2..=9 {
            for tuplet in (1..=12).filter_map(|normal| Tuplet::new(actual, normal)) {
                for dots in 0..3 {
                    let ticks = |tuplet| {
                        let d = Duration { base: SixtyFourth, dots, tuplet, fills_bar: None, bars: 1 };
                        d.ticks(TICKS_PER_WHOLE / 4)
                    };
                    let (plain, short) = (ticks(None), ticks(Some(tuplet)));
                    assert_eq!(plain * u32::from(tuplet.normal), short * actual, "{tuplet:?} {dots}");
                }
            }
        }
    }
}
