//! Staves joined by a brace or bracket, such as both hands of a piano.
//!
//! Each staff says how it is joined to the one drawn above it, so a group is a run of joined
//! staves. All of a group is joined the same way, and groups don't nest. Staves are numbered here
//! as they are drawn, with all voices of a staff (see `voices.rs`) counting as one.

use std::ops::Range;

use crate::model::{Staff, StaffJoin};
use crate::voices;

/// How each staff is joined to the one above it.
pub fn joins(staves: &[Staff]) -> Vec<StaffJoin> {
    voices::groups(staves).into_iter().map(|voices| staves[voices.start].joined).collect()
}

pub fn set_joins(staves: &mut [Staff], joins: &[StaffJoin]) {
    for (voices, &join) in voices::groups(staves).into_iter().zip(joins) {
        for i in voices.clone() {
            staves[i].joined = if i == voices.start { join } else { StaffJoin::Apart };
        }
    }
}

/// Every staff as part of its group. A staff by itself is a group of one.
pub fn groups(joins: &[StaffJoin]) -> Vec<Range<usize>> {
    let starts = (0..joins.len()).filter(|&i| i == 0 || joins[i] == StaffJoin::Apart);
    let starts: Vec<usize> = starts.collect();
    let ends = starts.iter().skip(1).copied().chain([joins.len()]);
    starts.iter().copied().zip(ends).map(|(start, end)| start..end).collect()
}

fn group_of(joins: &[StaffJoin], staff: usize) -> Range<usize> {
    groups(joins).into_iter().find(|g| g.contains(&staff)).unwrap_or(staff..staff + 1)
}

/// What joins the staves of a group; `Apart` for a staff by itself.
pub fn style(joins: &[StaffJoin], group: &Range<usize>) -> StaffJoin {
    if group.len() > 1 { joins[group.start + 1] } else { StaffJoin::Apart }
}

/// Joins the group of each staff in one way, the one it begins with. Returns whether there was
/// anything else.
pub fn even_out(joins: &mut [StaffJoin]) -> bool {
    let before = joins.to_vec();
    if let Some(first) = joins.first_mut() {
        *first = StaffJoin::Apart;
    }
    for group in groups(joins) {
        let style = style(joins, &group);
        joins[group].iter_mut().skip(1).for_each(|j| *j = style);
    }
    joins != before
}

/// Joins a staff and those below it in its group to the staff above, or parts them.
pub fn join(joins: &mut [StaffJoin], staff: usize, joined: bool) {
    if staff == 0 || staff >= joins.len() {
        return;
    }
    if !joined {
        joins[staff] = StaffJoin::Apart;
        return;
    }
    let styles = [staff - 1, staff].map(|s| style(joins, &group_of(joins, s)));
    let style = styles.into_iter().find(|s| *s != StaffJoin::Apart).unwrap_or(StaffJoin::Brace);
    joins[staff] = style;
    even_out(joins);
}

pub fn set_style(joins: &mut [StaffJoin], staff: usize, style: StaffJoin) {
    if staff < joins.len() && style != StaffJoin::Apart {
        let group = group_of(joins, staff);
        joins[group].iter_mut().skip(1).for_each(|j| *j = style);
    }
}

/// The order of the staves after one moves up or down a place. It stays in its group: at the end
/// of that, the whole group moves on. Others pass a group as a whole too. `None` at the end of
/// the score.
pub fn moved(joins: &[StaffJoin], staff: usize, up: bool) -> Option<Vec<usize>> {
    if staff >= joins.len() {
        return None;
    }
    let mut order: Vec<usize> = (0..joins.len()).collect();
    let group = group_of(joins, staff);
    let at_end = if up { staff == group.start } else { staff + 1 == group.end };
    if !at_end {
        order.swap(staff, if up { staff - 1 } else { staff + 1 });
        return Some(order);
    }
    let (above, below) = if up {
        (group_of(joins, group.start.checked_sub(1)?), group)
    } else if group.end < joins.len() {
        (group.clone(), group_of(joins, group.end))
    } else {
        return None;
    };
    order[above.start..below.end].rotate_left(above.len());
    Some(order)
}

/// The joins after the staves were put in a new order, given by their old numbers, in which some
/// may be missing. Staves that were in one group and are still neighbors stay joined.
pub fn reordered(joins: &[StaffJoin], order: &[usize]) -> Vec<StaffJoin> {
    let same_group = |i: usize| i > 0 && group_of(joins, order[i]) == group_of(joins, order[i - 1]);
    (0..order.len())
        .map(|i| match same_group(i) {
            true => style(joins, &group_of(joins, order[i])),
            false => StaffJoin::Apart,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use StaffJoin::*;

    /// Flute, piano (two staves), three strings
    const SCORE: [StaffJoin; 6] = [Apart, Apart, Brace, Apart, Bracket, Bracket];

    #[test]
    fn a_group_is_a_run_of_joined_staves() {
        assert_eq!(groups(&SCORE), [0..1, 1..3, 3..6]);
        assert_eq!(style(&SCORE, &(0..1)), Apart);
        assert_eq!(style(&SCORE, &(3..6)), Bracket);
        assert!(groups(&[]).is_empty());
    }

    #[test]
    fn joining_takes_the_style_that_is_there() {
        let mut joins = SCORE;
        join(&mut joins, 3, true);
        assert_eq!(joins, [Apart, Apart, Brace, Brace, Brace, Brace]);
        join(&mut joins, 4, false);
        assert_eq!(joins, [Apart, Apart, Brace, Brace, Apart, Brace]);
        let mut joins = [Apart, Apart, Bracket];
        join(&mut joins, 1, true);
        assert_eq!(joins, [Apart, Bracket, Bracket]);
        let mut joins = [Apart; 2];
        join(&mut joins, 0, true);
        join(&mut joins, 2, true);
        assert_eq!(joins, [Apart; 2]);
        join(&mut joins, 1, true);
        assert_eq!(joins, [Apart, Brace]);
        set_style(&mut joins, 0, Choir);
        assert_eq!(joins, [Apart, Choir]);
    }

    #[test]
    fn staves_move_within_their_group_and_groups_as_a_whole() {
        let moved = |staff, up| moved(&SCORE, staff, up);
        assert_eq!(moved(0, true), None);
        assert_eq!(moved(5, false), None);
        assert_eq!(moved(0, false), Some(vec![1, 2, 0, 3, 4, 5]));
        assert_eq!(moved(1, false), Some(vec![0, 2, 1, 3, 4, 5]));
        assert_eq!(moved(1, true), Some(vec![1, 2, 0, 3, 4, 5]));
        assert_eq!(moved(2, false), Some(vec![0, 3, 4, 5, 1, 2]));
        assert_eq!(moved(3, true), Some(vec![0, 3, 4, 5, 1, 2]));
        assert_eq!(moved(4, true), Some(vec![0, 1, 2, 4, 3, 5]));
        assert_eq!(reordered(&SCORE, &[0, 3, 4, 5, 1, 2]), [Apart, Apart, Bracket, Bracket, Apart, Brace]);
        assert_eq!(reordered(&SCORE, &[2, 1, 0, 3, 5]), [Apart, Brace, Apart, Apart, Bracket]);
        assert_eq!(reordered(&SCORE, &[0, 2, 3]), [Apart, Apart, Apart]);
    }

    #[test]
    fn a_group_is_joined_in_one_way() {
        let mut joins = [Brace, Bracket, Brace, Apart, Choir];
        assert!(even_out(&mut joins));
        assert_eq!(joins, [Apart, Bracket, Bracket, Apart, Choir]);
        assert!(!even_out(&mut joins));
    }
}
