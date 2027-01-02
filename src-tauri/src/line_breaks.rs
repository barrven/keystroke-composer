//! Places where printing starts a new line.
//!
//! Each is a `StaffItem::LineBreak` right after a barline (and its fermata), on the top staff. It
//! holds for all staves and takes no place of its own, so the cursor steps over it.

use std::collections::BTreeSet;

use crate::editor::Cursor;
use crate::fermatas::marks_end;
use crate::model::{Score, Staff, StaffItem};

fn barlines(items: &[StaffItem]) -> impl Iterator<Item = usize> + '_ {
    (0..items.len()).filter(|&i| matches!(items[i], StaffItem::Barline(_)))
}

/// Staff and index of every barline that a new line starts after.
pub(crate) fn places(staves: &[Staff]) -> Vec<(usize, usize)> {
    let on_staff = |(staff, s): (usize, &Staff)| -> Vec<(usize, usize)> {
        let breaks = (0..s.items.len()).filter(|&i| s.items[i] == StaffItem::LineBreak);
        let barline = |at: usize| barlines(&s.items[..at]).last();
        breaks.filter_map(barline).map(|i| (staff, i)).collect()
    };
    staves.iter().enumerate().flat_map(on_staff).collect()
}

/// The line breaks of a score, as how many barlines come before each.
pub(crate) fn of(score: &Score) -> BTreeSet<usize> {
    let places = places(&score.staves).into_iter();
    places.map(|(staff, at)| barlines(&score.staves[staff].items[..=at]).count()).collect()
}

/// Replaces the line breaks of a score. They go on the top staff, or on the first one that is long
/// enough.
pub(crate) fn set(score: &mut Score, cursor: &mut Cursor, breaks: &BTreeSet<usize>) {
    for (index, staff) in score.staves.iter_mut().enumerate() {
        for i in (0..staff.items.len()).rev() {
            if staff.items[i] == StaffItem::LineBreak {
                staff.items.remove(i);
                if cursor.staff_index == index && cursor.item_index > i {
                    cursor.item_index -= 1;
                }
            }
        }
    }
    for &count in breaks {
        if let Some((index, at)) = place(&score.staves, count) {
            score.staves[index].items.insert(at, StaffItem::LineBreak);
            if cursor.staff_index == index && cursor.item_index >= at {
                cursor.item_index += 1;
            }
        }
    }
}

/// The staff and index where the line break after this many barlines goes.
pub(crate) fn place(staves: &[Staff], count: usize) -> Option<(usize, usize)> {
    staves.iter().enumerate().find_map(|(i, s)| {
        let barline = barlines(&s.items).nth(count.checked_sub(1)?)?;
        Some((i, marks_end(&s.items, barline)))
    })
}

/// Starts the bar at the cursor on a new line, or no longer does. On a barline, that is the bar
/// after it. Returns what to tell the user.
pub fn toggle(score: &mut Score, cursor: &mut Cursor) -> Option<String> {
    let items = &score.staves[cursor.staff_index].items;
    let count = barlines(items).take_while(|&i| i <= cursor.item_index).count();
    if count == 0 {
        return Some("The first bar already starts a line".into());
    }
    let mut breaks = of(score);
    let added = breaks.insert(count);
    if !added {
        breaks.remove(&count);
    }
    set(score, cursor, &breaks);
    let bar = count + 1;
    Some(match added {
        true => format!("Bar {bar} starts a new line in print"),
        false => format!("Bar {bar} no longer starts a new line"),
    })
}
