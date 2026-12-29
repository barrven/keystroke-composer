//! First and second endings: which bars their brackets cover, and the order in which repeats and
//! endings make a staff play.
//!
//! An ending is one `StaffItem::Ending` where it starts. Where it stops follows from the
//! barlines, so inserting or deleting bars never leaves a loose end behind.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::editor::Cursor;
use crate::hairpins::is_played;
use crate::jumps::{jumps_to_follow, Follower, Go, Jumps};
use crate::voices::group;
use crate::model::{BarlineType, Score, Staff, StaffItem};
use crate::signatures::{bar_start, markings_end, Lane};

/// The passes through a repeated section on which an ending is played.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct EndingPasses {
    /// Bit 0 is the 1st ending, bit 7 the 8th.
    pub numbers: u8,
    /// Also the one to play after a D.C. or D.S. (NoteWorthy's `D`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub after_jump: bool,
}

impl EndingPasses {
    /// Numbers outside 1 to 8 are ignored.
    pub fn from_numbers(numbers: impl IntoIterator<Item = u8>) -> Self {
        let bits = numbers.into_iter().filter(|n| (1..=8).contains(n));
        Self {
            numbers: bits.fold(0, |all, n| all | 1 << (n - 1)),
            after_jump: false,
        }
    }

    pub fn is_empty(self) -> bool {
        self == Self::default()
    }

    pub(crate) fn includes(self, pass: u8) -> bool {
        (1..=8).contains(&pass) && self.numbers & (1 << (pass - 1)) != 0
    }

    fn last(self) -> u8 {
        8 - self.numbers.leading_zeros() as u8
    }

    /// The numbers as `1, 2`.
    pub fn list(self) -> String {
        let numbers = (1..=8).filter(|&n| self.includes(n));
        numbers.map(|n| n.to_string()).collect::<Vec<_>>().join(", ")
    }

    /// What to print inside the bracket.
    pub fn label(self) -> String {
        match self.numbers {
            0 => "D".to_string(),
            _ => format!("{}.", self.list()),
        }
    }
}

/// The bars under one ending bracket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EndingSpan {
    pub passes: EndingPasses,
    /// Index of the `Ending` item.
    pub start: usize,
    /// Index of the barline it reaches, or the number of items when there is none.
    pub end: usize,
    /// Whether the bracket turns down at its end, as it does at a repeat sign.
    pub closed: bool,
}

/// Every ending of a staff. One that leads back covers everything up to its repeat sign; the last
/// one has no sign to end it, so its bracket covers one bar and stays open.
pub fn ending_spans(items: &[StaffItem]) -> Vec<EndingSpan> {
    let mut spans = Vec::new();
    for (start, item) in items.iter().enumerate() {
        let StaffItem::Ending(passes) = item else {
            continue;
        };
        let after = || (start + 1..items.len()).map(|i| (i, &items[i]));
        let repeat = after()
            .find(|(_, item)| match item {
                StaffItem::Barline(kind) => *kind != BarlineType::Single,
                StaffItem::Ending(_) => true,
                _ => false,
            })
            .filter(|(_, item)| **item == StaffItem::Barline(BarlineType::RepeatEnd));
        let first_bar = || {
            after()
                .find(|(_, item)| matches!(item, StaffItem::Barline(_) | StaffItem::Ending(_)))
                .map_or(items.len(), |(i, _)| i)
        };
        spans.push(EndingSpan {
            passes: *passes,
            start,
            end: repeat.map_or_else(first_bar, |(i, _)| i),
            closed: repeat.is_some(),
        });
    }
    spans
}

/// Endings to follow on each staff, by the index of the item they stand before. A staff that has
/// none of its own follows those of another staff with the same repeats, so the two stay together.
pub fn endings_to_follow(staves: &[Staff]) -> Vec<BTreeMap<usize, EndingPasses>> {
    let own: Vec<BTreeMap<usize, EndingPasses>> = staves
        .iter()
        .map(|staff| {
            let items = staff.items.iter().enumerate();
            items
                .filter_map(|(i, item)| match item {
                    StaffItem::Ending(passes) => Some((i, *passes)),
                    _ => None,
                })
                .collect()
        })
        .collect();
    let bars: Vec<Vec<(usize, bool, bool)>> = staves.iter().map(|s| repeat_signs(s)).collect();
    let same_repeats = |a: usize, b: usize| {
        bars[a].len() == bars[b].len()
            && bars[a].iter().zip(&bars[b]).all(|(x, y)| (x.1, x.2) == (y.1, y.2))
    };

    // Moves endings to the same bars of another staff.
    let on_staff = |endings: &BTreeMap<usize, EndingPasses>, from: usize, to: usize| {
        let moved = endings.iter().filter_map(|(&at, &passes)| {
            let bar = bars[from].iter().take_while(|b| b.0 < at).count();
            let start = match bar.checked_sub(1) {
                None => 0,
                Some(barline) => bars[to].get(barline)?.0 + 1,
            };
            Some((start, passes))
        });
        moved.collect::<BTreeMap<_, _>>()
    };

    let mut followed: Vec<BTreeMap<usize, EndingPasses>> = Vec::with_capacity(staves.len());
    for staff in 0..staves.len() {
        let first = group(staves, staff).start;
        let lender = (0..staves.len()).find(|&i| !own[i].is_empty() && same_repeats(i, staff));
        followed.push(match lender {
            _ if !own[staff].is_empty() => own[staff].clone(),
            // The other voices of a staff go where the first one does.
            _ if first < staff => on_staff(&followed[first], first, staff),
            Some(lender) => on_staff(&own[lender], lender, staff),
            None => BTreeMap::new(),
        });
    }
    followed
}

/// Index of each barline, and whether it opens or closes a repeat.
fn repeat_signs(staff: &Staff) -> Vec<(usize, bool, bool)> {
    let items = staff.items.iter().enumerate();
    items
        .filter_map(|(i, item)| match item {
            StaffItem::Barline(kind) => Some((
                i,
                *kind == BarlineType::RepeatStart,
                *kind == BarlineType::RepeatEnd,
            )),
            _ => None,
        })
        .collect()
}

/// Everything that makes a staff play in another order than it is written in, apart from its own
/// barlines.
#[derive(Debug, Clone, Default)]
pub struct Route {
    /// By the index of the item they stand before.
    pub endings: BTreeMap<usize, EndingPasses>,
    pub jumps: Jumps,
}

/// One per staff, in score order.
pub fn routes(staves: &[Staff]) -> Vec<Route> {
    let endings = endings_to_follow(staves).into_iter();
    endings.zip(jumps_to_follow(staves)).map(|(endings, jumps)| Route { endings, jumps }).collect()
}

/// An item being performed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Played {
    pub index: usize,
    /// Whether a D.C., D.S. or To Coda led here.
    pub after_jump: bool,
}

/// The endings that belong to the same repeated section as each ending.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct EndingGroup {
    /// Whether one of them is marked as the one to play after a jump.
    pub marked: bool,
    pub last: u8,
}

pub(crate) fn ending_groups(
    items: &[StaffItem],
    endings: &BTreeMap<usize, EndingPasses>,
) -> BTreeMap<usize, EndingGroup> {
    let mut groups: Vec<(Vec<usize>, u8, EndingGroup)> = Vec::new();
    let mut open = false;
    let mut after_repeat = false;
    for (i, item) in items.iter().enumerate() {
        if let Some(passes) = endings.get(&i) {
            if !open || groups.last().is_some_and(|g| g.1 & passes.numbers != 0) {
                groups.push(Default::default());
            }
            if let Some((members, numbers, group)) = groups.last_mut() {
                members.push(i);
                *numbers |= passes.numbers;
                group.marked |= passes.after_jump;
                group.last = group.last.max(passes.last()).max(2);
            }
            open = true;
            after_repeat = false;
        }
        match item {
            StaffItem::Barline(BarlineType::RepeatEnd) => after_repeat = true,
            StaffItem::Barline(BarlineType::Single) if !after_repeat => {}
            StaffItem::Barline(_) => open = false,
            StaffItem::Note(_) | StaffItem::Chord(_) | StaffItem::Rest(_) | StaffItem::Space(_)
                if after_repeat =>
            {
                open = false
            }
            _ => {}
        }
    }
    let of_group = |(members, _, group): (Vec<usize>, u8, EndingGroup)| {
        members.into_iter().map(move |i| (i, group))
    };
    groups.into_iter().flat_map(of_group).collect()
}

/// Items in the order they are performed. A repeated section plays twice, or as often as its
/// endings ask for; on each pass only the endings meant for it are played. After a D.C. or D.S.
/// repeats are not taken again, and the ending marked for it or else the last one is played.
pub fn performance_order(items: &[StaffItem], route: &Route) -> Vec<Played> {
    let endings = &route.endings;
    let groups = ending_groups(items, endings);
    let mut follower = Follower::new(&route.jumps);
    let mut after_jump = false;
    let mut order = Vec::with_capacity(items.len());
    let mut section_start = 0;
    let mut pass = 1;
    let mut in_last_ending = false;
    let mut i = 0;
    while i < items.len() {
        if let Some(passes) = endings.get(&i) {
            let wanted = match groups.get(&i) {
                Some(group) if follower.replaying && group.marked => passes.after_jump,
                Some(group) if follower.replaying => passes.includes(group.last),
                _ => passes.includes(pass),
            };
            if !wanted {
                i = skip_ending(items, endings, i);
                // The next ending may start right here
                if endings.contains_key(&i) {
                    continue;
                }
                in_last_ending = false;
                if i >= items.len() {
                    break;
                }
            } else {
                in_last_ending = pass > 1 && pass >= pass_count(items, endings, section_start);
            }
        }
        order.push(Played { index: i, after_jump: std::mem::take(&mut after_jump) });
        match items[i] {
            StaffItem::Barline(BarlineType::RepeatStart) => {
                section_start = i + 1;
                pass = 1;
                in_last_ending = false;
            }
            StaffItem::Barline(BarlineType::RepeatEnd) => {
                if !follower.replaying && pass < pass_count(items, endings, section_start) {
                    pass += 1;
                    i = section_start;
                    continue;
                }
                section_start = i + 1;
                pass = 1;
                in_last_ending = false;
            }
            StaffItem::Barline(BarlineType::Double | BarlineType::Final) if in_last_ending => {
                section_start = i + 1;
                pass = 1;
                in_last_ending = false;
            }
            _ => {}
        }
        let replaying = follower.replaying;
        let go = follower.after(i);
        i = match go {
            Go::On => i + 1,
            Go::To(target) => target,
            Go::Stop => break,
        };
        after_jump |= go != Go::On;
        if after_jump || replaying != follower.replaying {
            section_start = i;
            pass = 1;
            in_last_ending = false;
        }
    }
    order
}

/// Where play goes on when the ending at `start` is not for this pass. As with its bracket, an
/// ending that nothing closes is one bar long.
fn skip_ending(
    items: &[StaffItem],
    endings: &BTreeMap<usize, EndingPasses>,
    start: usize,
) -> usize {
    let mut first_barline = None;
    for i in start + 1..items.len() {
        if endings.contains_key(&i) {
            return i;
        }
        match items[i] {
            StaffItem::Barline(BarlineType::RepeatEnd) => return i + 1,
            StaffItem::Barline(kind) => {
                first_barline = first_barline.or(Some(i));
                if kind != BarlineType::Single {
                    break;
                }
            }
            _ => {}
        }
    }
    first_barline.unwrap_or(items.len())
}

/// How often the section from `section_start` is played, going by all endings that belong to it.
fn pass_count(
    items: &[StaffItem],
    endings: &BTreeMap<usize, EndingPasses>,
    section_start: usize,
) -> u8 {
    let mut count = 2;
    // Past a repeat sign, only an ending standing right there still belongs to the section.
    let mut after_repeat = false;
    for (i, item) in items.iter().enumerate().skip(section_start) {
        if let Some(passes) = endings.get(&i) {
            count = count.max(passes.last());
            after_repeat = false;
        }
        match item {
            StaffItem::Barline(BarlineType::RepeatStart) => break,
            StaffItem::Barline(BarlineType::RepeatEnd) => after_repeat = true,
            StaffItem::Barline(_) | StaffItem::Rest(_) | StaffItem::Space(_) if after_repeat => break,
            StaffItem::Note(_) | StaffItem::Chord(_) if after_repeat => break,
            _ => {}
        }
    }
    count
}

/// How many barlines stand before the cursor, which is also the index of its bar.
fn cursor_bar(score: &Score, cursor: &Cursor) -> usize {
    let items = &score.staves[cursor.staff_index].items;
    barlines(&items[..cursor.item_index.min(items.len())]).count()
}

fn barlines(items: &[StaffItem]) -> impl Iterator<Item = usize> + '_ {
    (0..items.len()).filter(|&i| matches!(items[i], StaffItem::Barline(_)))
}

/// The ending at the start of a bar, which may stand among signatures there.
fn ending_in_bar(staff: &Staff, bar: usize) -> Option<EndingPasses> {
    let start = bar_start(&staff.items, bar)?;
    staff.items[start..markings_end(&staff.items, start)].iter().find_map(|item| match item {
        StaffItem::Ending(passes) => Some(*passes),
        _ => None,
    })
}

/// The ending of the bar with the cursor, whichever staff has it.
pub fn ending_at(score: &Score, cursor: &Cursor) -> Option<EndingPasses> {
    let bar = cursor_bar(score, cursor);
    score.staves.iter().find_map(|staff| ending_in_bar(staff, bar))
}

/// The number the bar with the cursor would get next: one more than the ending right before it.
pub fn next_ending(score: &Score, cursor: &Cursor) -> u8 {
    let bar = cursor_bar(score, cursor);
    let follows = |staff: &Staff| Some(preceding_ending(&staff.items, bar)?.0.last() + 1);
    score.staves.iter().find_map(follows).map_or(1, |n| n.min(8))
}

/// The ending that one starting in `bar` would follow, and whether a repeat sign closes it.
fn preceding_ending(items: &[StaffItem], bar: usize) -> Option<(EndingPasses, bool)> {
    let opening = barlines(items).nth(bar.checked_sub(1)?)?;
    let closed = match items[opening] {
        StaffItem::Barline(BarlineType::Single) => false,
        StaffItem::Barline(BarlineType::RepeatEnd) => true,
        _ => return None,
    };
    let mut bars = 1;
    for item in items[..opening].iter().rev() {
        match item {
            // Past its first bar, an open 2nd ending is taken for the last one.
            StaffItem::Ending(passes) => {
                return (closed || bars == 1 || passes.includes(1)).then_some((*passes, closed))
            }
            StaffItem::Barline(BarlineType::Single) => bars += 1,
            StaffItem::Barline(_) => return None,
            _ => {}
        }
    }
    None
}

/// Sets the ending of the bar with the cursor, or removes it when `passes` is empty. It goes on
/// the top staff, unless others have one there already. An ending that follows another also gets
/// the repeat sign that has to stand between them.
pub fn set_ending(score: &mut Score, cursor: &mut Cursor, mut passes: EndingPasses) {
    let bar = cursor_bar(score, cursor);
    let has_one = |staff: &Staff| ending_in_bar(staff, bar).is_some();
    let mut targets: Vec<usize> =
        (0..score.staves.len()).filter(|&i| has_one(&score.staves[i])).collect();
    if targets.is_empty() {
        targets.extend(score.staves.iter().position(|s| bar_start(&s.items, bar).is_some()));
    }
    let remove = passes.is_empty();
    if !remove {
        passes.after_jump = ending_at(score, cursor).is_some_and(|e| e.after_jump);
        let open = |staff: &Staff| preceding_ending(&staff.items, bar).is_some_and(|(_, closed)| !closed);
        if !passes.includes(1) && score.staves.iter().any(open) {
            set_barlines(score, bar - 1, BarlineType::RepeatEnd);
        }
    }
    for staff in targets {
        put_ending(score, cursor, staff, bar, passes, remove);
    }
}

/// Keeps the endings of a staff that was taken out, on the highest staff that has their bar.
/// Bars where another staff has an ending stay as they are.
pub(crate) fn adopt(score: &mut Score, cursor: &mut Cursor, removed: &Staff) {
    for (bar, passes) in endings_by_bar(removed) {
        if score.staves.iter().any(|staff| ending_in_bar(staff, bar).is_some()) {
            continue;
        }
        if let Some(top) = score.staves.iter().position(|s| bar_start(&s.items, bar).is_some()) {
            put_ending(score, cursor, top, bar, passes, false);
        }
    }
}

/// Moves the endings of the staff that used to be the top one back to the top, where they are
/// written. Does nothing when the new top staff has its own.
pub(crate) fn move_to_top(score: &mut Score, cursor: &mut Cursor, old_top: usize) {
    if !endings_by_bar(&score.staves[0]).is_empty() {
        return;
    }
    for (bar, passes) in endings_by_bar(&score.staves[old_top]) {
        if bar_start(&score.staves[0].items, bar).is_some() {
            put_ending(score, cursor, 0, bar, passes, false);
            put_ending(score, cursor, old_top, bar, passes, true);
        }
    }
}

fn endings_by_bar(staff: &Staff) -> Vec<(usize, EndingPasses)> {
    let bars = 0..=barlines(&staff.items).count();
    bars.filter_map(|bar| Some((bar, ending_in_bar(staff, bar)?))).collect()
}

/// Writes or removes the ending at the start of a bar that the staff has.
fn put_ending(
    score: &mut Score,
    cursor: &mut Cursor,
    staff: usize,
    bar: usize,
    passes: EndingPasses,
    remove: bool,
) {
    let items = &score.staves[staff].items;
    if let Some(start) = bar_start(items, bar) {
        let end = markings_end(items, start);
        Lane::new(score, cursor, staff).set(start, end, StaffItem::Ending(passes), remove);
    }
}

/// Changes the barline that ends a bar on every staff that has it, to keep repeats in step.
pub(crate) fn set_barlines(score: &mut Score, bar: usize, kind: BarlineType) {
    for staff in &mut score.staves {
        let index = barlines(&staff.items).nth(bar);
        if let Some(i) = index {
            staff.items[i] = StaffItem::Barline(kind);
        }
    }
}

/// Turns the barline under the cursor, or the one right before it, into the next kind. Returns
/// whether there was one.
pub fn cycle_barline(score: &mut Score, cursor: &Cursor) -> bool {
    let items = &score.staves[cursor.staff_index].items;
    let candidates = [Some(cursor.item_index), cursor.item_index.checked_sub(1)];
    let found = candidates.into_iter().flatten().find_map(|i| match items.get(i) {
        Some(StaffItem::Barline(kind)) => Some((i, *kind)),
        _ => None,
    });
    let Some((index, kind)) = found else {
        return false;
    };
    let next = match kind {
        BarlineType::Single => BarlineType::RepeatStart,
        BarlineType::RepeatStart => BarlineType::RepeatEnd,
        BarlineType::RepeatEnd => BarlineType::Double,
        BarlineType::Double => BarlineType::Final,
        BarlineType::Final => BarlineType::Single,
    };
    let bar = barline_number(items, index);
    set_barlines(score, bar, next);
    true
}

/// Where a barline of a chosen kind goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarlinePlace {
    /// The barline at this index becomes one.
    Change(usize),
    /// A new one goes here.
    Insert(usize),
    /// The start of the music, where a repeat needs no sign.
    Opening,
}

/// Finds the place for a barline of `kind`: the one under the cursor or the one next to `place`,
/// with no notes or rests between, or else `place` itself.
pub fn barline_place(
    items: &[StaffItem],
    cursor: usize,
    place: usize,
    kind: BarlineType,
) -> BarlinePlace {
    let is_barline = |i: usize| matches!(items[i], StaffItem::Barline(_));
    if cursor < items.len() && is_barline(cursor) {
        return BarlinePlace::Change(cursor);
    }
    let stops = |i: &usize| is_barline(*i) || is_played(&items[*i]);
    let before = (0..place).rev().find(stops);
    let after = (place..items.len()).find(stops).filter(|&i| is_barline(i));
    let starts = kind == BarlineType::RepeatStart;
    if starts && before.is_none() {
        return BarlinePlace::Opening;
    }
    let before = before.filter(|&i| is_barline(i));
    let found = if starts { before.or(after) } else { after.or(before) };
    found.map_or(BarlinePlace::Insert(place), BarlinePlace::Change)
}

/// The number of the barline at `index` on its staff.
pub(crate) fn barline_number(items: &[StaffItem], index: usize) -> usize {
    barlines(&items[..index]).count()
}

/// The kind for a barline entered at the cursor. When it adds a bar at the end of a staff, it
/// matches what the other staves have there, so that repeats set earlier hold for all.
pub fn new_barline(score: &Score, cursor: &Cursor) -> BarlineType {
    let own = &score.staves[cursor.staff_index].items;
    let bar = cursor_bar(score, cursor);
    if barlines(own).count() > bar {
        return BarlineType::Single;
    }
    let others = score.staves.iter().filter_map(|staff| {
        match staff.items[barlines(&staff.items).nth(bar)?] {
            StaffItem::Barline(kind) => Some(kind),
            _ => None,
        }
    });
    let mut special = others.filter(|kind| *kind != BarlineType::Single);
    special.next().unwrap_or(BarlineType::Single)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Duration;

    /// Builds items from a sketch: letters are rests, `|` a barline, `[` and `]` start and end a
    /// repeat, `!` a double barline, and `1`, `2`, ... an ending, `12` one for two passes.
    fn items(sketch: &str) -> Vec<StaffItem> {
        let mut out = Vec::new();
        let mut chars = sketch.chars().peekable();
        while let Some(c) = chars.next() {
            out.push(match c {
                '|' => StaffItem::Barline(BarlineType::Single),
                '[' => StaffItem::Barline(BarlineType::RepeatStart),
                ']' => StaffItem::Barline(BarlineType::RepeatEnd),
                '!' => StaffItem::Barline(BarlineType::Double),
                '1'..='8' => {
                    let mut numbers = vec![c as u8 - b'0'];
                    while let Some(d) = chars.next_if(char::is_ascii_digit) {
                        numbers.push(d as u8 - b'0');
                    }
                    StaffItem::Ending(EndingPasses::from_numbers(numbers))
                }
                _ => StaffItem::Rest(Duration::default()),
            });
        }
        out
    }

    /// The letters of a sketch in the order they are played.
    fn played(sketches: &[&str], staff: usize) -> String {
        let staves: Vec<Staff> = sketches
            .iter()
            .map(|sketch| Staff { items: items(sketch), ..Score::new_starter().staves.remove(0) })
            .collect();
        // One character per item, as `items` made them
        let mut names: Vec<char> = Vec::new();
        for c in sketches[staff].chars() {
            if !(c.is_ascii_digit() && names.last().is_some_and(char::is_ascii_digit)) {
                names.push(c);
            }
        }
        performance_order(&staves[staff].items, &routes(&staves)[staff])
            .into_iter()
            .map(|p| names[p.index])
            .filter(char::is_ascii_alphabetic)
            .collect()
    }

    #[test]
    fn plays_each_ending_on_its_pass() {
        assert_eq!(played(&["a|1b]2c!d"], 0), "abacd");
        assert_eq!(played(&["a[b|12c|d|e]3f|g"], 0), "abcdebcdebfg");
        assert_eq!(played(&["[a|1b]2c]3d|e"], 0), "abacade");
        // Two sections in a row, as in NoteWorthy's own sample
        assert_eq!(played(&["a|1b]2c!d[e|12f]3g|h"], 0), "abacdefefegh");
    }

    #[test]
    fn plays_incomplete_endings_sensibly() {
        assert_eq!(played(&["a]b]c"], 0), "aabbc"); // no endings at all
        assert_eq!(played(&["a|1b]c"], 0), "abac"); // no second ending
        assert_eq!(played(&["a|12b]c"], 0), "ababc"); // both on one
        assert_eq!(played(&["a|1b]2c]d"], 0), "abacd"); // a stray sign after the last one
        assert_eq!(played(&["a|1b]2c!d]e"], 0), "abacdde"); // a new section
        assert_eq!(played(&["a|1b|2c|d"], 0), "abd"); // no repeat sign
        assert_eq!(played(&["3a|b"], 0), "b");
    }

    #[test]
    fn a_staff_without_endings_follows_the_others() {
        assert_eq!(played(&["a|1b]2c!d", "e|f]g|h"], 1), "efegh");
        // Different repeats: each staff goes its own way
        assert_eq!(played(&["a|1b]2c!d", "e|f|g|h"], 1), "efgh");
    }

    #[test]
    fn brackets_reach_the_repeat_sign_or_one_bar() {
        let spans: Vec<_> = ending_spans(&items("a|12b|c]3d|e|f"))
            .iter()
            .map(|s| (s.start, s.end, s.closed, s.passes.label()))
            .collect();
        assert_eq!(spans, [(2, 6, true, "1, 2.".to_string()), (7, 9, false, "3.".to_string())]);
        assert_eq!(ending_spans(&items("1a"))[0].end, 2);
    }

    /// A score from one sketch per staff, with the cursor at the end of the first.
    fn score(sketches: &[&str]) -> (Score, Cursor) {
        let mut score = Score::new_starter();
        for (staff, sketch) in score.staves.iter_mut().zip(sketches) {
            staff.items = items(sketch);
        }
        let item_index = score.staves[0].items.len();
        (score, Cursor { staff_index: 0, item_index, pos: 0 })
    }

    #[test]
    fn suggests_the_next_number() {
        let next = |sketch: &str| {
            let (score, cursor) = score(&[sketch, ""]);
            next_ending(&score, &cursor)
        };
        assert_eq!(next("a"), 1);
        assert_eq!(next("a|b|"), 1);
        assert_eq!(next("a|1b]"), 2);
        assert_eq!(next("a|1b|c|"), 2);
        assert_eq!(next("a|12b]"), 3);
        assert_eq!(next("a|1b]2c|"), 3);
        assert_eq!(next("a|1b]2c|d|"), 1); // new music after the last ending
        assert_eq!(next("a|1b]2c!"), 1);
        assert_eq!(next("a|1b]c]"), 1);
    }

    #[test]
    fn a_second_ending_adds_the_repeat_sign_on_all_staves() {
        let (mut score, mut cursor) = score(&["a|b|", "e|f|"]);
        cursor.item_index = 3; // in bar 2
        set_ending(&mut score, &mut cursor, EndingPasses::from_numbers([1]));
        assert_eq!(cursor.item_index, 4); // still on the same item
        assert_eq!(score.staves[0].items, items("a|1b|"));
        cursor.item_index = 5;
        set_ending(&mut score, &mut cursor, EndingPasses::from_numbers([2]));
        assert_eq!(score.staves[0].items, items("a|1b]2"));
        assert_eq!(score.staves[1].items, items("e|f]"));
        assert_eq!(ending_at(&score, &cursor).unwrap().list(), "2");

        // Changing it replaces it, and nothing takes it away
        set_ending(&mut score, &mut cursor, EndingPasses::from_numbers([2, 3]));
        assert_eq!(score.staves[0].items, items("a|1b]23"));
        set_ending(&mut score, &mut cursor, EndingPasses::default());
        assert_eq!(score.staves[0].items, items("a|1b]"));
        assert_eq!(cursor.item_index, 5);
    }

    #[test]
    fn finds_the_place_for_a_chosen_barline() {
        use BarlinePlace::*;
        let items = items("a|bc|d");
        let end = |cursor, place| barline_place(&items, cursor, place, BarlineType::RepeatEnd);
        let start = |at| barline_place(&items, at, at, BarlineType::RepeatStart);
        assert_eq!(end(1, 2), Change(1)); // on a barline
        assert_eq!(end(2, 3), Insert(3)); // splits the bar
        assert_eq!(end(3, 4), Change(4)); // the bar ends there already
        assert_eq!(end(5, 6), Insert(6)); // at the end of the staff
        assert_eq!(start(2), Change(1)); // on the first note of a bar
        assert_eq!(start(3), Insert(3));
        assert_eq!(start(0), Opening);
    }

    #[test]
    fn barlines_change_on_all_staves_and_new_ones_match() {
        let (mut score, mut cursor) = score(&["a|", "e|"]);
        for expected in ["a[", "a]", "a!"] {
            assert!(cycle_barline(&mut score, &cursor));
            assert_eq!(score.staves[0].items, items(expected));
        }
        assert_eq!(score.staves[1].items, items("e!"));
        cursor.item_index = 0;
        assert!(!cycle_barline(&mut score, &cursor));

        cursor = Cursor { staff_index: 1, item_index: 1, pos: 0 };
        assert_eq!(new_barline(&score, &cursor), BarlineType::Single); // splits a bar
        score.staves[1].items.pop();
        assert_eq!(new_barline(&score, &cursor), BarlineType::Double);
    }
}
