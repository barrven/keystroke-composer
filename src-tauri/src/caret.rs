//! Where the cursor can stand: like the caret in a text, it is between two items, and
//! `Cursor::item_index` is the item after it. Barlines, clefs, signatures and the like can also be
//! highlighted by themselves; `EditorState::on_sign` tells that the cursor is on its item then.

use std::ops::Range;

use crate::hairpins::{is_played, item_before, skip_marks, takes_no_place};
use crate::layout::{head_center, item_span};
use crate::model::StaffItem;

fn is_barline(item: &StaffItem) -> bool {
    matches!(item, StaffItem::Barline(_))
}

/// Whether an item can be highlighted by itself: a barline, clef, signature or the like.
pub(crate) fn is_sign(item: &StaffItem) -> bool {
    !is_played(item) && !takes_no_place(item)
}

/// Whether notes can be entered right before the item at `index`, or at the end of the staff.
/// Before a sign that follows another one they can't, as between a clef and its key.
pub(crate) fn takes_notes(items: &[StaffItem], index: usize) -> bool {
    let index = skip_marks(items, index);
    let Some(item) = items.get(index) else { return true };
    let after_note = || item_before(items, index).is_some_and(|i| is_played(&items[i]));
    is_played(item) || is_barline(item) || after_note()
}

/// The first place from `index` on where notes can be entered.
pub(crate) fn past_signs(items: &[StaffItem], index: usize) -> usize {
    if takes_notes(items, index) {
        return index;
    }
    (index + 1..items.len()).find(|&i| !takes_no_place(&items[i]) && takes_notes(items, i)).unwrap_or(items.len())
}

/// Where the cursor goes from `index` one step to the right, and whether it is on a sign there.
pub(crate) fn step_right(items: &[StaffItem], index: usize, on_sign: bool) -> (usize, bool) {
    let index = skip_marks(items, index);
    if !on_sign && items.get(index).is_some_and(is_sign) {
        return (index, true);
    }
    let next = skip_marks(items, index + 1);
    (next, !takes_notes(items, next))
}

pub(crate) fn step_left(items: &[StaffItem], index: usize, on_sign: bool) -> (usize, bool) {
    if on_sign && takes_notes(items, index) {
        return (index, false);
    }
    match item_before(items, index) {
        Some(before) => (before, is_sign(&items[before])),
        None => (index, on_sign),
    }
}

/// From the middle of a notehead to the caret after it, where there is plenty of room.
const AFTER_NOTE: f32 = 22.0;
/// From a sign or barline to the middle of the caret.
const BESIDE_SIGN: f32 = 9.0;
const HALF_HEAD: f32 = 7.5;

/// Where the caret is drawn that stands before the item at `index`.
pub(crate) fn center(items: &[StaffItem], xs: &[f32], index: usize) -> f32 {
    let index = skip_marks(items, index);
    let Some(item) = items.get(index) else {
        return head_center(None, xs[items.len()]);
    };
    let before = item_before(items, index);
    let next_left = match is_played(item) {
        true if item.multi_rest().is_none() => head_center(Some(item), xs[index]) - HALF_HEAD,
        _ => item_span(Some(item), xs[index]).0,
    };
    match before {
        Some(i) if items[i].multi_rest().is_some() => (item_span(Some(&items[i]), xs[i]).1 + next_left) * 0.5,
        Some(i) if is_played(&items[i]) => {
            let head = head_center(Some(&items[i]), xs[i]);
            (head + AFTER_NOTE).min((head + HALF_HEAD + next_left) * 0.5)
        }
        // Halfway from the barline to a rest for several bars
        _ if item.multi_rest().is_some() => next_left - BESIDE_SIGN,
        // The first note of a bar
        _ if is_played(item) => next_left - 13.5,
        // An empty bar is entered from its start.
        Some(i) => (item_span(Some(&items[i]), xs[i]).1 + BESIDE_SIGN).min(next_left - BESIDE_SIGN),
        None => next_left - BESIDE_SIGN,
    }
}

/// Left and right edge of an item for the mouse, with some room to miss.
fn reach(items: &[StaffItem], xs: &[f32], index: usize) -> (f32, f32) {
    let (left, right) = item_span(items.get(index), xs[index]);
    match items.get(index) {
        Some(StaffItem::Tempo(_)) => (left, left + 14.0),
        Some(StaffItem::Barline(_)) => (left - 2.0, right + 2.0),
        Some(item) if !is_played(item) => (left, right),
        _ => (left - 3.0, right + 3.0),
    }
}

/// Items on a line that can be seen. An ending's start and the key of C, for example, can't.
fn visible<'a>(items: &'a [StaffItem], xs: &'a [f32], line: &Range<usize>) -> impl Iterator<Item = usize> + 'a {
    line.clone().filter(move |&i| {
        let (left, right) = reach(items, xs, i);
        !takes_no_place(&items[i]) && right > left
    })
}

/// The item under the mouse at `x`, on a line of music with these items.
pub(crate) fn item_at(items: &[StaffItem], xs: &[f32], line: &Range<usize>, x: f32) -> Option<usize> {
    let distance = |i: usize| {
        let (left, right) = reach(items, xs, i);
        ((left + right) * 0.5 - x).abs()
    };
    let hits = visible(items, xs, line).filter(|&i| {
        let (left, right) = reach(items, xs, i);
        left <= x && x <= right
    });
    hits.min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
}

/// The last place on a line. Where the music goes on, that is before its last barline: the place
/// after that is the start of the next line.
fn line_end(items: &[StaffItem], line: &Range<usize>) -> usize {
    let goes_on = line.end < items.len();
    let barline = || line.clone().rev().take_while(|&i| !is_played(&items[i])).find(|&i| is_barline(&items[i]));
    if goes_on { barline().unwrap_or(line.end) } else { line.end }
}

/// Where a click at `x` puts the cursor, and whether it is on a sign there. As in a text, the left
/// half of a note leads to before it and the right half to after it.
pub(crate) fn at_x(items: &[StaffItem], xs: &[f32], line: &Range<usize>, x: f32) -> (usize, bool) {
    if let Some(sign) = item_at(items, xs, line, x).filter(|&i| is_sign(&items[i])) {
        return (sign, true);
    }
    let after = visible(items, xs, line).find(|&i| match is_played(&items[i]) {
        true => head_center(Some(&items[i]), xs[i]) > x,
        false => reach(items, xs, i).0 > x,
    });
    let index = after.unwrap_or_else(|| line_end(items, line));
    // A repeat sign that opens a line: the place before it is at the end of the line above.
    let is_above = index == line.start && item_before(items, index).is_some_and(|i| is_played(&items[i]));
    let opens_line = is_above && items.get(index).is_some_and(is_sign);
    (index, opens_line || !takes_notes(items, index))
}
