//! Segno, coda, Fine and the D.C. and D.S. directions: where they send playback, entering them,
//! and drawing them.
//!
//! Each is a `StaffItem::Flow` where it is written. As in printed music, one staff is enough: all
//! staves follow the marks of every staff, so that they stay together.

use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::arrange::{Part, Tags};
use crate::beaming::item_ticks;
use crate::editor::Cursor;
use crate::fermatas::{fermata_on, ink_top};
use crate::hairpins::is_played;
use crate::layout::{DrawPrimitive, SMUF_EM};
use crate::model::{Score, Staff, StaffItem};
use crate::signatures::{bar_start, markings_end};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlowMark {
    Segno,
    Coda,
    Fine,
    ToCoda,
    DaCapo,
    DaCapoAlFine,
    DaCapoAlCoda,
    DalSegno,
    DalSegnoAlFine,
    DalSegnoAlCoda,
}

/// Where a jump leads after going back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Until {
    /// Not said, so whichever of the two the score has.
    Any,
    Fine,
    Coda,
}

impl FlowMark {
    pub const ALL: [FlowMark; 10] = [
        FlowMark::Segno,
        FlowMark::Coda,
        FlowMark::Fine,
        FlowMark::ToCoda,
        FlowMark::DaCapo,
        FlowMark::DaCapoAlFine,
        FlowMark::DaCapoAlCoda,
        FlowMark::DalSegno,
        FlowMark::DalSegnoAlFine,
        FlowMark::DalSegnoAlCoda,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FlowMark::Segno => "Segno",
            FlowMark::Coda => "Coda",
            FlowMark::Fine => "Fine",
            FlowMark::ToCoda => "To Coda",
            FlowMark::DaCapo => "D.C.",
            FlowMark::DaCapoAlFine => "D.C. al Fine",
            FlowMark::DaCapoAlCoda => "D.C. al Coda",
            FlowMark::DalSegno => "D.S.",
            FlowMark::DalSegnoAlFine => "D.S. al Fine",
            FlowMark::DalSegnoAlCoda => "D.S. al Coda",
        }
    }

    /// Reads a mark written as words, in the spellings that are common in print.
    pub fn from_words(words: &str) -> Option<Self> {
        let letters: String = words.to_lowercase().chars().filter(|c| c.is_alphabetic()).collect();
        let short = letters.replace("dacapo", "dc").replace("dalsegno", "ds");
        Some(match short.as_str() {
            "segno" => FlowMark::Segno,
            "coda" => FlowMark::Coda,
            "fine" => FlowMark::Fine,
            "tocoda" | "alcoda" => FlowMark::ToCoda,
            "dc" => FlowMark::DaCapo,
            "dcalfine" => FlowMark::DaCapoAlFine,
            "dcalcoda" => FlowMark::DaCapoAlCoda,
            "ds" => FlowMark::DalSegno,
            "dsalfine" => FlowMark::DalSegnoAlFine,
            "dsalcoda" => FlowMark::DalSegnoAlCoda,
            _ => return None,
        })
    }

    /// Whether playback goes to this mark, rather than away from it.
    pub fn is_target(self) -> bool {
        matches!(self, FlowMark::Segno | FlowMark::Coda)
    }

    fn jump(self) -> Option<Until> {
        match self {
            FlowMark::DaCapo | FlowMark::DalSegno => Some(Until::Any),
            FlowMark::DaCapoAlFine | FlowMark::DalSegnoAlFine => Some(Until::Fine),
            FlowMark::DaCapoAlCoda | FlowMark::DalSegnoAlCoda => Some(Until::Coda),
            _ => None,
        }
    }

    pub(crate) fn is_jump(self) -> bool {
        self.jump().is_some()
    }

    fn to_segno(self) -> bool {
        matches!(self, FlowMark::DalSegno | FlowMark::DalSegnoAlFine | FlowMark::DalSegnoAlCoda)
    }

    /// Whether a bar has room for only one of the two.
    fn replaces(self, other: Self) -> bool {
        self == other || (self.is_jump() && other.is_jump())
    }
}

/// A place that can be looked up on every staff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    bar: usize,
    /// Time since the start of the bar, or `None` for its very end.
    tick: Option<u32>,
}

impl Place {
    /// Where the mark at `index` does its work. One that comes after the last note of a bar works
    /// at the barline, once any repeat there is done.
    fn of(items: &[StaffItem], index: usize, target: bool) -> Self {
        let start = items[..index].iter().rposition(is_barline).map_or(0, |i| i + 1);
        let bar = items[..start].iter().filter(|i| is_barline(i)).count();
        let begins = !items[start..index].iter().any(is_played);
        let ends = !items[index..].iter().take_while(|i| !is_barline(i)).any(is_played);
        let closed = items[index..].iter().any(is_barline);
        let tick = items[start..index].iter().map(item_ticks).sum();
        match (target, begins, ends) {
            (true, false, true) => Self { bar: bar + 1, tick: Some(0) },
            // In an empty bar of its own, unless it's the last one, which is still to be filled
            (false, true, true) if closed => Self { bar, tick: None },
            (false, true, _) if bar > 0 => Self { bar: bar - 1, tick: None },
            (false, false, true) => Self { bar, tick: None },
            _ => Self { bar, tick: Some(tick) },
        }
    }

    /// Index of the first item that starts here, or the end of a staff that is too short.
    fn find(self, items: &[StaffItem]) -> usize {
        let Some(mut at) = bar_start(items, self.bar) else {
            return items.len();
        };
        let mut left = self.tick.unwrap_or(u32::MAX);
        while left > 0 && at < items.len() && !is_barline(&items[at]) {
            left = left.saturating_sub(item_ticks(&items[at]));
            at = fermata_on(items, at).unwrap_or(at) + 1;
        }
        at
    }
}

fn is_barline(item: &StaffItem) -> bool {
    matches!(item, StaffItem::Barline(_))
}

fn marks(items: &[StaffItem]) -> impl Iterator<Item = (usize, FlowMark)> + '_ {
    items.iter().enumerate().filter_map(|(i, item)| match item {
        StaffItem::Flow(mark) => Some((i, *mark)),
        _ => None,
    })
}

fn placed(items: &[StaffItem]) -> impl Iterator<Item = (Place, FlowMark)> + '_ {
    marks(items).map(|(i, mark)| (Place::of(items, i, mark.is_target()), mark))
}

/// Index at which to write a mark so that it works at `place`, if the staff has one: a bar that is
/// still to be filled has no end yet. Signs go after the signatures there.
fn spot_for(items: &[StaffItem], place: Place, mark: FlowMark) -> Option<usize> {
    bar_start(items, place.bar)?;
    let at = place.find(items);
    if !mark.is_target() {
        return (Place::of(items, at, false) == place).then_some(at);
    }
    let signature = |i: &StaffItem| {
        use StaffItem::{Clef, Ending, KeySignature, TimeSignature};
        matches!(i, Clef(_) | KeySignature(_) | TimeSignature { .. } | Ending(_))
    };
    let opening = &items[at..markings_end(items, at)];
    Some(opening.iter().rposition(signature).map_or(at, |i| at + i + 1))
}

/// The marks on `staves` that none of the `known` ones has, by the index at which they belong
/// among `items`. In order; those past the end are left out.
pub(crate) fn marks_missing(
    items: &[StaffItem],
    known: &[Staff],
    staves: &[Staff],
) -> Vec<(usize, FlowMark)> {
    let mut known: Vec<(Place, FlowMark)> = known.iter().flat_map(|s| placed(&s.items)).collect();
    let mut missing = Vec::new();
    for (place, mark) in staves.iter().flat_map(|s| placed(&s.items)) {
        if !known.contains(&(place, mark)) {
            known.push((place, mark));
            missing.extend(spot_for(items, place, mark).map(|at| (at, mark)));
        }
    }
    missing.sort_by_key(|(at, _)| *at);
    missing
}

/// Takes out the marks that another staff has at the same places.
pub(crate) fn remove_known(items: &mut Vec<StaffItem>, known: &Staff) {
    let known: Vec<(Place, FlowMark)> = placed(&known.items).collect();
    let repeated = |&(i, mark): &(usize, FlowMark)| {
        known.contains(&(Place::of(items, i, mark.is_target()), mark))
    };
    let repeated: Vec<usize> = marks(items).filter(repeated).map(|(i, _)| i).collect();
    repeated.into_iter().rev().for_each(|i| {
        items.remove(i);
    });
}

/// Keeps the marks of a staff that was taken out, on the highest staff that has their bar.
pub(crate) fn adopt(score: &mut Score, cursor: &mut Cursor, removed: &Staff) {
    for found in placed(&removed.items) {
        if !score.staves.iter().any(|s| placed(&s.items).any(|other| other == found)) {
            write(score, cursor, found);
        }
    }
}

/// Moves the marks of the staff that used to be the top one back to the top. Does nothing when
/// the new top staff has its own.
pub(crate) fn move_to_top(score: &mut Score, cursor: &mut Cursor, old_top: usize) {
    if marks(&score.staves[0].items).next().is_some() {
        return;
    }
    let found: Vec<_> = placed(&score.staves[old_top].items).collect();
    for i in (0..score.staves[old_top].items.len()).rev() {
        if matches!(score.staves[old_top].items[i], StaffItem::Flow(_)) {
            take_out(score, cursor, old_top, i);
        }
    }
    found.into_iter().for_each(|mark| write(score, cursor, mark));
}

/// Writes a mark on the highest staff that has its place.
fn write(score: &mut Score, cursor: &mut Cursor, (place, mark): (Place, FlowMark)) {
    let mut spots = score.staves.iter().enumerate();
    let found = spots.find_map(|(i, s)| Some((i, spot_for(&s.items, place, mark)?)));
    let Some((index, at)) = found else {
        return;
    };
    score.staves[index].items.insert(at, StaffItem::Flow(mark));
    if cursor.staff_index == index && cursor.item_index >= at {
        cursor.item_index += 1;
    }
}

fn take_out(score: &mut Score, cursor: &mut Cursor, staff: usize, index: usize) {
    score.staves[staff].items.remove(index);
    if cursor.staff_index == staff && cursor.item_index > index {
        cursor.item_index -= 1;
    }
}

/// The marks of a score as they apply to one staff.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Jumps {
    /// Where playback goes on from for each sign, in order.
    segnos: Vec<usize>,
    codas: Vec<usize>,
    /// The other marks, by the index of the item after which they work.
    after: BTreeMap<usize, Vec<FlowMark>>,
}

pub fn jumps_to_follow(staves: &[Staff]) -> Vec<Jumps> {
    let mut all: Vec<(Place, FlowMark)> = Vec::new();
    for found in staves.iter().flat_map(|s| placed(&s.items)) {
        if !all.contains(&found) {
            all.push(found);
        }
    }
    // Many scores show the coda sign twice instead of writing "To Coda" at the first one.
    let codas = || (0..all.len()).filter(|&i| all[i].1 == FlowMark::Coda);
    if codas().count() > 1 && !all.iter().any(|(_, mark)| *mark == FlowMark::ToCoda) {
        let first = codas().min_by_key(|&i| (all[i].0.bar, all[i].0.tick.unwrap_or(u32::MAX)));
        if let Some((place, mark)) = first.map(|i| &mut all[i]) {
            *mark = FlowMark::ToCoda;
            if place.tick == Some(0) && place.bar > 0 {
                *place = Place { bar: place.bar - 1, tick: None };
            }
        }
    }
    staves
        .iter()
        .map(|staff| {
            let items = &staff.items;
            let mut jumps = Jumps::default();
            for &(place, mark) in &all {
                let at = place.find(items);
                match mark {
                    FlowMark::Segno => jumps.segnos.push(at),
                    FlowMark::Coda => jumps.codas.push(at),
                    _ if bar_start(items, place.bar).is_none() => {}
                    _ => {
                        let at_barline = place.tick.is_none() && at < items.len();
                        if let Some(at) = if at_barline { Some(at) } else { at.checked_sub(1) } {
                            jumps.after.entry(at).or_default().push(mark);
                        }
                    }
                }
            }
            jumps.segnos.sort_unstable();
            jumps.codas.sort_unstable();
            jumps
        })
        .collect()
}

/// What playback does after an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Go {
    On,
    To(usize),
    Stop,
}

/// Follows the marks while a staff is played in order.
pub(crate) struct Follower<'a> {
    jumps: &'a Jumps,
    /// Jumps are made once.
    taken: HashSet<(usize, usize)>,
    /// The last jump back and what it leads to.
    last: Option<((usize, usize), Until)>,
    /// Between going back and reaching new music, when repeats are not taken again.
    pub replaying: bool,
}

impl<'a> Follower<'a> {
    pub fn new(jumps: &'a Jumps) -> Self {
        Self { jumps, taken: HashSet::new(), last: None, replaying: false }
    }

    pub fn after(&mut self, index: usize) -> Go {
        let Some(marks) = self.jumps.after.get(&index) else {
            return Go::On;
        };
        for (n, &mark) in marks.iter().enumerate() {
            let until = self.last.map(|(_, until)| until);
            match mark {
                FlowMark::Fine if matches!(until, Some(Until::Any | Until::Fine)) => return Go::Stop,
                FlowMark::ToCoda if self.replaying && matches!(until, Some(Until::Any | Until::Coda)) => {
                    if let Some(&coda) = self.jumps.codas.iter().find(|&&c| c > index) {
                        self.replaying = false;
                        // A Fine in the coda ends the piece, whatever the jump said.
                        self.last = self.last.map(|(at, _)| (at, Until::Any));
                        return Go::To(coda);
                    }
                }
                _ => {}
            }
            let Some(until) = mark.jump() else { continue };
            if self.taken.insert((index, n)) {
                self.last = Some(((index, n), until));
                self.replaying = true;
                let segno = self.jumps.segnos.iter().rev().find(|&&s| s <= index);
                return Go::To(segno.copied().filter(|_| mark.to_segno()).unwrap_or(0));
            }
            if self.last.is_some_and(|(at, _)| at == (index, n)) {
                self.replaying = false;
            }
        }
        Go::On
    }
}

/// The bar a mark goes to for a cursor in `bar`. Marks at the end of a bar that has no music yet
/// belong to the one before it, as right after entering its barline.
fn bar_for(score: &Score, bar: usize, mark: FlowMark) -> usize {
    let has_music = |staff: &Staff| {
        let start = bar_start(&staff.items, bar).unwrap_or(staff.items.len());
        staff.items[start..].iter().take_while(|i| !is_barline(i)).any(is_played)
    };
    if mark.is_target() || score.staves.iter().any(has_music) {
        bar
    } else {
        bar.saturating_sub(1)
    }
}

fn cursor_bar(score: &Score, cursor: &Cursor) -> usize {
    let items = &score.staves[cursor.staff_index].items;
    items[..cursor.item_index.min(items.len())].iter().filter(|i| is_barline(i)).count()
}

fn bar_range(items: &[StaffItem], bar: usize) -> Option<Range<usize>> {
    let start = bar_start(items, bar)?;
    let end = items[start..].iter().position(is_barline).map_or(items.len(), |i| start + i);
    Some(start..end)
}

/// The marks that `toggle` would take away at the cursor.
pub fn marks_at(score: &Score, cursor: &Cursor) -> Vec<FlowMark> {
    let bar = cursor_bar(score, cursor);
    let there = |mark: FlowMark| {
        let bar = bar_for(score, bar, mark);
        score.staves.iter().any(|staff| {
            bar_range(&staff.items, bar)
                .is_some_and(|range| staff.items[range].contains(&StaffItem::Flow(mark)))
        })
    };
    FlowMark::ALL.into_iter().filter(|mark| there(*mark)).collect()
}

/// Puts a mark in the bar with the cursor, or takes it away when it is there: signs to go to at
/// the start of the bar, the others at its end. It goes on the top staff.
pub fn toggle(score: &mut Score, cursor: &mut Cursor, mark: FlowMark) {
    let remove = marks_at(score, cursor).contains(&mark);
    let bar = bar_for(score, cursor_bar(score, cursor), mark);
    for index in 0..score.staves.len() {
        let Some(range) = bar_range(&score.staves[index].items, bar) else { continue };
        for i in range.rev() {
            if matches!(score.staves[index].items[i], StaffItem::Flow(other) if mark.replaces(other)) {
                take_out(score, cursor, index, i);
            }
        }
    }
    if !remove {
        let tick = mark.is_target().then_some(0);
        write(score, cursor, (Place { bar, tick }, mark));
    }
}

const SEGNO: &str = "\u{E047}";
const CODA: &str = "\u{E048}";
const SIGN_SIZE: f32 = SMUF_EM * 0.7;
const SIGN_WIDTH: f32 = 30.0;
const TEXT_SIZE: f32 = 18.0;
const GAP: f32 = 6.0;

/// Draws the marks in `range` above the staff, clear of `out[drawn..]`, which is what has been
/// drawn of this staff so far. Words at the end of a bar end at its barline.
pub(crate) fn draw_marks(
    out: &mut Vec<DrawPrimitive>,
    drawn: usize,
    items: &[StaffItem],
    range: Range<usize>,
    xs: &[f32],
    staff_top: f32,
    tags: &mut Tags,
) {
    let barline_x = |i: usize| xs[i] + 8.0;
    for (i, mark) in marks(items).filter(|(i, _)| range.contains(i)) {
        let words = match mark {
            FlowMark::Segno | FlowMark::Coda => "",
            _ => mark.label(),
        };
        let sign = match mark {
            FlowMark::Segno => Some(SEGNO),
            FlowMark::Coda | FlowMark::ToCoda => Some(CODA),
            _ => None,
        };
        let words_width = words.chars().count() as f32 * TEXT_SIZE * 0.57;
        let width = words_width + if sign.is_some() { SIGN_WIDTH } else { 0.0 };

        let next = (i..range.end).find(|&i| is_barline(&items[i]) || is_played(&items[i]));
        let before = (range.start..i).rev().find(|&i| is_barline(&items[i]) || is_played(&items[i]));
        let barline = [next, before].into_iter().flatten().find(|&i| is_barline(&items[i]));
        let x1 = match barline {
            Some(barline) if !mark.is_target() => barline_x(barline) + 2.0 - width,
            _ => xs[i],
        };
        let baseline = ink_top(&out[drawn..], x1, x1 + width).unwrap_or(staff_top).min(staff_top) - GAP;
        let from = out.len();
        let mut text = |x: f32, y: f32, text: &str, size: f32, font: &str| {
            out.push(DrawPrimitive::Text {
                x,
                y,
                text: text.to_string(),
                size,
                color: "ink".to_string(),
                font: font.to_string(),
                align: "left".to_string(),
            });
        };
        if !words.is_empty() {
            text(x1, baseline, words, TEXT_SIZE, "italic");
        }
        if let Some(sign) = sign {
            // The coda sign reaches a little below its baseline.
            let y = baseline - if sign == CODA { 5.0 } else { 0.0 };
            text(x1 + words_width, y, sign, SIGN_SIZE, "smufl");
        }
        tags.add(Part::Mark, i, from..out.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditorCommand, EditorState};
    use crate::endings::{performance_order, routes, EndingPasses};
    use crate::layout::build_layout;
    use crate::model::{BarlineType, Duration};
    use crate::parts::extract;

    const MARKS: [(char, FlowMark); 8] = [
        ('S', FlowMark::Segno),
        ('O', FlowMark::Coda),
        ('F', FlowMark::Fine),
        ('T', FlowMark::ToCoda),
        ('D', FlowMark::DaCapo),
        ('C', FlowMark::DaCapoAlCoda),
        ('N', FlowMark::DalSegnoAlFine),
        ('A', FlowMark::DalSegnoAlCoda),
    ];

    /// Lowercase letters are rests, `|`, `[`, `]` and `!` barlines, digits endings, `*` an ending
    /// for after a jump, and capitals the marks above.
    fn items(sketch: &str) -> Vec<StaffItem> {
        let item = |c: char| match c {
            '|' => StaffItem::Barline(BarlineType::Single),
            '[' => StaffItem::Barline(BarlineType::RepeatStart),
            ']' => StaffItem::Barline(BarlineType::RepeatEnd),
            '!' => StaffItem::Barline(BarlineType::Double),
            '1'..='8' => StaffItem::Ending(EndingPasses::from_numbers([c as u8 - b'0'])),
            '*' => StaffItem::Ending(EndingPasses { numbers: 0, after_jump: true }),
            c if c.is_lowercase() => StaffItem::Rest(Duration::default()),
            c => StaffItem::Flow(MARKS.iter().find(|m| m.0 == c).unwrap().1),
        };
        sketch.chars().map(item).collect()
    }

    fn score(sketches: &[&str]) -> Score {
        let mut score = Score::new_starter();
        let blank = score.staves[0].clone();
        let staff = |sketch: &&str| Staff { items: items(sketch), ..blank.clone() };
        score.staves = sketches.iter().map(staff).collect();
        score
    }

    /// The letters of each staff in the order they are played.
    fn played(sketches: &[&str]) -> Vec<String> {
        let score = score(sketches);
        let staves = score.staves.iter().zip(routes(&score.staves)).zip(sketches);
        staves
            .map(|((staff, route), sketch)| {
                let order = performance_order(&staff.items, &route).into_iter();
                let names = order.map(|p| sketch.as_bytes()[p.index] as char);
                names.filter(char::is_ascii_lowercase).collect()
            })
            .collect()
    }

    #[test]
    fn jumps_lead_where_they_say() {
        for (sketch, expected) in [
            ("a|bF|cD|", "abcab"),
            ("a|bF|c|D", "abcab"), // after the barline
            ("a|b|cD|", "abcabc"),
            ("a|bT|cC!Od|e", "abcabde"),
            ("a|Sb|cF|dN|", "abcdbc"),
            ("a|Sb|cT|dA|Oe", "abcdbce"),
            ("a|bO|cC!Od", "abcabd"), // the first coda sign stands for "To Coda"
            ("a|bT|cN|", "abcabc"),   // neither Segno nor Fine
            ("a|bT|cC|", "abcabc"),   // no Coda
            ("aF|bT|O|c", "abc"),     // no jump
            ("a|bT|cC!Od|eF|f", "abcabde"),
            ("aD|bD|c", "aababc"),
            ("aTb|cC|Od", "abcad"), // in the middle of a bar
        ] {
            assert_eq!(played(&[sketch]), [expected], "{sketch}");
        }
    }

    #[test]
    fn repeats_are_not_taken_again_after_a_jump() {
        for (sketch, expected) in [
            ("[a|b]cD|", "ababcabc"),
            ("a]bF]cD|", "aabbcab"),
            ("a]bD]c", "aabbabc"), // once the repeat is done
            ("a|1b]2cF!dD|", "abacdac"),
            ("a|1b]2c]*dF!eD|", "abacead"),
            ("a]bT|cC!O[d]e", "aabcabdde"), // the coda is new music
        ] {
            assert_eq!(played(&[sketch]), [expected], "{sketch}");
        }
    }

    #[test]
    fn staves_share_their_marks() {
        assert_eq!(played(&["a|bF|cD|", "e|f|g|"]), ["abcab", "efgef"]);
        assert_eq!(played(&["a|bT|cC!Od", "e|f|g!h"]), ["abcabd", "efgefh"]);
        assert_eq!(played(&["a|Sb|c|d", "e|f|gN|h"]), ["abcbcd", "efgfgh"]);
        // A bar that is still empty on one of them
        assert_eq!(played(&["a|bF|cD|", "e||f|"]), ["abcab", "efe"]);
    }

    #[test]
    fn marks_go_to_the_ends_of_the_bar() {
        let mut ed = EditorState::new();
        ed.score = score(&["ab|cd|", "e|f|"]);
        ed.cursor = Cursor { staff_index: 1, item_index: 3, pos: 0 };
        let press = |ed: &mut EditorState, mark| ed.apply(EditorCommand::ToggleFlowMark { mark });
        press(&mut ed, FlowMark::Segno);
        press(&mut ed, FlowMark::DaCapo);
        assert_eq!(ed.score.staves[0].items, items("ab|ScdD|"));
        assert_eq!(ed.cursor.item_index, 3);
        // One jump replaces another, and the same one goes away
        press(&mut ed, FlowMark::DalSegnoAlFine);
        assert_eq!(ed.score.staves[0].items, items("ab|ScdN|"));
        assert_eq!(ed.status().flow_marks, [FlowMark::Segno, FlowMark::DalSegnoAlFine]);
        press(&mut ed, FlowMark::Segno);
        assert_eq!(ed.score.staves[0].items, items("ab|cdN|"));

        // Right after the last barline, an ending mark belongs to the bar before
        ed.cursor = Cursor { staff_index: 0, item_index: 7, pos: 0 };
        press(&mut ed, FlowMark::DalSegnoAlFine);
        assert_eq!((&ed.score.staves[0].items, ed.cursor.item_index), (&items("ab|cd|"), 6));
        press(&mut ed, FlowMark::Fine);
        press(&mut ed, FlowMark::Coda);
        assert_eq!((&ed.score.staves[0].items, ed.cursor.item_index), (&items("ab|cdF|O"), 8));
        // Not on a staff whose bar is still to be filled
        ed.score = score(&["ab|", "e|f"]);
        ed.cursor = Cursor { staff_index: 1, item_index: 3, pos: 0 };
        press(&mut ed, FlowMark::DaCapo);
        assert_eq!(ed.score.staves[1].items, items("e|fD"));
        for _ in 0..8 {
            ed.apply(EditorCommand::Undo);
        }
        assert_eq!(ed.score.staves[0].items, items("ab|cd|"));
    }

    #[test]
    fn markings_at_the_start_of_a_bar_leave_the_fermata_on_its_barline() {
        use crate::signatures::SignatureChange;
        let mut ed = EditorState::new();
        ed.score = score(&["a|b|"]);
        ed.score.staves[0].items.insert(2, StaffItem::Fermata);
        ed.cursor = Cursor { staff_index: 0, item_index: 3, pos: 0 };
        ed.apply(EditorCommand::ToggleFlowMark { mark: FlowMark::Segno });
        let change = SignatureChange::Key(2);
        ed.apply(EditorCommand::SetSignature { change, at_start: false, all_staves: true });
        ed.apply(EditorCommand::SetEnding { numbers: vec![1] });
        let mut expected = items("a|1Sb|");
        expected.insert(2, StaffItem::Fermata);
        expected.insert(4, StaffItem::KeySignature(2));
        assert_eq!(ed.score.staves[0].items, expected);
        assert_eq!(ed.cursor.item_index, 6);
    }

    #[test]
    fn a_sign_at_the_start_goes_after_the_signatures() {
        let mut ed = EditorState::new();
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::ToggleFlowMark { mark: FlowMark::Segno });
        assert_eq!(ed.score.staves[0].items[3], StaffItem::Flow(FlowMark::Segno));
        build_layout(&ed);
    }

    #[test]
    fn marks_outlive_their_staff_and_go_on_printed_parts() {
        let score = score(&["a|bT|cC!Od", "e|f|g!h"]);
        let shown = items("e|fT|gC!Oh");
        assert_eq!(extract(&score, &[1]).staves[0].items, shown);
        assert_eq!(extract(&score, &[0, 1]).staves[1].items, score.staves[1].items);

        let mut cursor = Cursor { staff_index: 0, item_index: 0, pos: 0 };
        let mut without = score.clone();
        let removed = without.staves.remove(0);
        adopt(&mut without, &mut cursor, &removed);
        assert_eq!(without.staves[0].items, shown);

        let mut swapped = score.clone();
        swapped.staves.swap(0, 1);
        move_to_top(&mut swapped, &mut cursor, 1);
        assert_eq!(swapped.staves[0].items, shown);
        assert_eq!(swapped.staves[1].items, items("a|b|c!d"));
    }

    #[test]
    fn reads_common_spellings() {
        for mark in FlowMark::ALL {
            assert_eq!(FlowMark::from_words(mark.label()), Some(mark));
        }
        assert_eq!(FlowMark::from_words("Da Capo al Fine"), Some(FlowMark::DaCapoAlFine));
        assert_eq!(FlowMark::from_words("dal segno"), Some(FlowMark::DalSegno));
        assert_eq!(FlowMark::from_words("finely"), None);
    }
}
