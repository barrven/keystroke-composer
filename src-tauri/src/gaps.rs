//! Empty space in a bar where the cursor can stand without highlighting anything: before its
//! first note and after its last one. Between two notes there is none; entering goes on after a
//! highlighted note instead.
//!
//! A gap is given by the index of the item it is before. The empty slot at the end of a staff is
//! not one of them: there, the cursor's index is the number of items.

use crate::fermatas::fermata_on;
use crate::hairpins::{is_played, skip_marks, takes_no_place};
use crate::layout::{head_center, item_span};
use crate::model::StaffItem;
use crate::signatures::markings_end;

fn is_barline(item: &StaffItem) -> bool {
    matches!(item, StaffItem::Barline(_))
}

/// Whether the cursor can stand in empty space right before the item at `index`.
pub(crate) fn is_gap(items: &[StaffItem], index: usize) -> bool {
    let Some(item) = items.get(index) else { return false };
    if is_barline(item) {
        return true;
    }
    let opened_by = items[..index].iter().rposition(is_barline);
    is_played(item) && index == after_signs(items, opened_by)
}

/// Where the notes of a bar start: behind the signatures after the barline that opens it.
fn after_signs(items: &[StaffItem], opened_by: Option<usize>) -> usize {
    let start = opened_by.map_or(0, |i| fermata_on(items, i).unwrap_or(i) + 1);
    markings_end(items, start)
}

/// The gap at the start of the bar that the barline at `barline` opens. `None` at the end of the
/// staff, which has its own slot.
pub(crate) fn start_of_bar(items: &[StaffItem], barline: usize) -> Option<usize> {
    let index = skip_marks(items, after_signs(items, Some(barline)));
    is_gap(items, index).then_some(index)
}

/// Half the width of the highlight in a gap, which is narrow.
pub(crate) const HALF_WIDTH: f32 = 9.0;

/// Center of the gap before the item at `index`.
pub(crate) fn center(items: &[StaffItem], xs: &[f32], index: usize) -> f32 {
    let item = &items[index];
    if !is_barline(item) {
        return head_center(Some(item), xs[index]) - 21.0;
    }
    let before_barline = item_span(Some(item), xs[index]).0 - HALF_WIDTH;
    // An empty bar is entered from its start.
    match (0..index).rev().find(|&i| !takes_no_place(&items[i])) {
        Some(i) if !is_played(&items[i]) => {
            (item_span(Some(&items[i]), xs[i]).1 + HALF_WIDTH).min(before_barline)
        }
        _ => before_barline,
    }
}

/// What a click at `x` means: an item, or `items.len()` for the end of the staff, and whether it
/// is the gap before that item. In the middle of a bar, the closest note or rest is taken.
pub(crate) fn at_x(items: &[StaffItem], xs: &[f32], x: f32) -> (usize, bool) {
    // As wide as it looks, with some room to miss
    let span = |i: usize| {
        let (left, right) = item_span(items.get(i), xs[i]);
        match items.get(i) {
            Some(StaffItem::Tempo(_)) => (left, left + 14.0),
            Some(StaffItem::Barline(_)) => (left - 2.0, right + 2.0),
            Some(item) if !is_played(item) => (left, right),
            _ => (left - 3.0, right + 3.0),
        }
    };
    let distance = |i: usize| {
        let (left, right) = span(i);
        ((left + right) * 0.5 - x).abs()
    };
    let closest = |places: &mut dyn Iterator<Item = usize>| {
        places.min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
    };
    // Some items can't be seen, such as an ending's start or the key of C.
    let visible = |i: &usize| {
        let (left, right) = span(*i);
        !items.get(*i).is_some_and(takes_no_place) && right > left
    };
    let places: Vec<usize> = (0..=items.len()).filter(visible).collect();
    let mut hits = places.iter().copied().filter(|&i| span(i).0 <= x && x <= span(i).1);
    if let Some(hit) = closest(&mut hits) {
        return (hit, false);
    }
    let next = places.iter().position(|&i| span(i).0 > x).unwrap_or(places.len() - 1);
    let after = places[next];
    if after == items.len() || next == 0 {
        return (after, false);
    }
    if is_gap(items, after) {
        return (after, true);
    }
    let sides = [places[next - 1], after];
    let mut notes = sides.into_iter().filter(|&i| is_played(&items[i]));
    let item = closest(&mut notes).or_else(|| closest(&mut sides.into_iter()));
    (item.unwrap_or(after), false)
}
