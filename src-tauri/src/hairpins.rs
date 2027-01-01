//! Crescendo and diminuendo wedges: what they cover, entering them, how loud notes under them
//! are, and their shape. `dynamics.rs` draws them.
//!
//! A wedge is a pair of `StaffItem::Dynamic` marks around the notes it covers. One without an end
//! mark goes on to the next dynamic, the next wedge or the end of the staff, so it grows while
//! notes are being entered.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::beaming::item_ticks;
use crate::fermatas::arc_extent;
use crate::layout::{DrawPrimitive, STAFF_LINE_SPACING, STEP_Y};
use crate::model::{DynamicMarking, StaffItem};
use crate::playback::{duration_ticks, dynamic_velocity};
use crate::texts::is_text;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HairpinKind {
    Crescendo,
    Diminuendo,
}

impl HairpinKind {
    fn start_mark(self) -> StaffItem {
        StaffItem::Dynamic(match self {
            HairpinKind::Crescendo => DynamicMarking::CrescendoStart,
            HairpinKind::Diminuendo => DynamicMarking::DiminuendoStart,
        })
    }

    fn end_mark(self) -> StaffItem {
        StaffItem::Dynamic(match self {
            HairpinKind::Crescendo => DynamicMarking::CrescendoEnd,
            HairpinKind::Diminuendo => DynamicMarking::DiminuendoEnd,
        })
    }

    fn started_by(item: &StaffItem) -> Option<Self> {
        match item {
            StaffItem::Dynamic(DynamicMarking::CrescendoStart) => Some(HairpinKind::Crescendo),
            StaffItem::Dynamic(DynamicMarking::DiminuendoStart) => Some(HairpinKind::Diminuendo),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            HairpinKind::Crescendo => "Crescendo",
            HairpinKind::Diminuendo => "Diminuendo",
        }
    }

    fn key(self) -> &'static str {
        match self {
            HairpinKind::Crescendo => "H",
            HairpinKind::Diminuendo => "Shift+H",
        }
    }
}

/// Whether an item is the start or end of a wedge, which has no place of its own on the staff.
pub fn is_hairpin_mark(item: &StaffItem) -> bool {
    HairpinKind::started_by(item).is_some() || is_end(item)
}

fn is_end(item: &StaffItem) -> bool {
    matches!(
        item,
        StaffItem::Dynamic(DynamicMarking::CrescendoEnd | DynamicMarking::DiminuendoEnd)
    )
}

/// Whether an item is `ppp` to `fff`.
pub(crate) fn is_level(item: &StaffItem) -> bool {
    matches!(item, StaffItem::Dynamic(_)) && !is_hairpin_mark(item)
}

/// Notes and rests, also grace notes, which take no time.
pub(crate) fn is_played(item: &StaffItem) -> bool {
    item.is_grace() || item_ticks(item) > 0
}

fn has_music(items: &[StaffItem]) -> bool {
    items.iter().any(is_played)
}

/// Marks that take no place of their own on the staff, which the cursor passes over.
pub(crate) fn takes_no_place(item: &StaffItem) -> bool {
    use StaffItem::{Dynamic, Fermata, LineBreak, Rehearsal, Text};
    matches!(item, Dynamic(_) | Text(_) | Fermata | LineBreak | Rehearsal(_))
}

/// Index of the nearest item before `index` that has a place of its own.
pub fn item_before(items: &[StaffItem], index: usize) -> Option<usize> {
    (0..index.min(items.len())).rev().find(|&i| !takes_no_place(&items[i]))
}

/// The first index from `index` on that has a place of its own, or the end of the staff.
pub fn skip_marks(items: &[StaffItem], index: usize) -> usize {
    (index..items.len()).find(|&i| !takes_no_place(&items[i])).unwrap_or(items.len())
}

/// A wedge as entered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Wedge {
    kind: HairpinKind,
    /// Index of its start mark.
    start: usize,
    /// Index of its end mark, or of whatever else stops it.
    end: usize,
    closed: bool,
}

fn wedges(items: &[StaffItem]) -> Vec<Wedge> {
    let starts = items.iter().enumerate().filter_map(|(i, item)| Some((i, HairpinKind::started_by(item)?)));
    starts
        .map(|(start, kind)| {
            let find = |stops: fn(&StaffItem) -> bool| {
                (start + 1..items.len()).find(|&i| stops(&items[i]))
            };
            let next_mark = find(is_hairpin_mark);
            match next_mark.filter(|&i| is_end(&items[i])) {
                Some(end) => Wedge { kind, start, end, closed: true },
                None => {
                    // A dynamic right at the start is where it starts from.
                    let first = find(is_played).unwrap_or(items.len());
                    let level = (first..items.len()).find(|&i| is_level(&items[i]));
                    let end = level.into_iter().chain(next_mark).min().unwrap_or(items.len());
                    Wedge { kind, start, end, closed: false }
                }
            }
        })
        .collect()
}

/// Ends a wedge that runs to the end of a staff, before more rests are added there.
pub(crate) fn close_last(items: &mut Vec<StaffItem>) {
    if let Some(wedge) = wedges(items).last().filter(|w| !w.closed && w.end == items.len()) {
        items.push(wedge.kind.end_mark());
    }
}

/// Moves a place where a selection starts or ends to before the wedges starting there and the
/// dynamic and texts of the note after it, so that they go with their notes.
pub(crate) fn before_starts(items: &[StaffItem], index: usize) -> usize {
    let starts = items[..index]
        .iter()
        .rev()
        .take_while(|i| HairpinKind::started_by(i).is_some() || is_level(i) || is_text(i));
    index - starts.count()
}

/// The marks in `range` of wedges that lie inside it, and those of wedges that reach out of it.
pub(crate) fn marks_in(items: &[StaffItem], range: &Range<usize>) -> (Vec<usize>, Vec<usize>) {
    let (mut whole, mut partial) = (Vec::new(), Vec::new());
    for wedge in wedges(items) {
        let last = if wedge.closed { wedge.end } else { wedge.start };
        let marks = [wedge.start, last].into_iter().filter(|i| range.contains(i));
        let stops_inside = wedge.end < range.end;
        if range.contains(&wedge.start) && stops_inside {
            whole.extend(marks);
        } else if wedge.closed || wedge.end > range.end {
            partial.extend(marks);
        }
    }
    (whole, partial)
}

/// A stretch of a staff that gets steadily louder or softer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hairpin {
    pub kind: HairpinKind,
    /// From the first note or rest it covers to right after the last one.
    pub items: Range<usize>,
}

/// Every wedge of a staff as drawn and played. One with a dynamic in the middle counts as two,
/// and one that covers no notes is left out.
pub fn hairpins(items: &[StaffItem]) -> Vec<Hairpin> {
    let mut out = Vec::new();
    for wedge in wedges(items) {
        let mut from = wedge.start + 1;
        let levels = (from..wedge.end).filter(|&i| is_level(&items[i]));
        for to in levels.chain([wedge.end]) {
            let first = (from..to).find(|&i| is_played(&items[i]));
            let last = (from..to).rev().find(|&i| is_played(&items[i]));
            if let (Some(first), Some(last)) = (first, last) {
                out.push(Hairpin { kind: wedge.kind, items: first..last + 1 });
            }
            from = to + 1;
        }
    }
    out
}

/// Starts a wedge at the cursor, or ends or changes the one that is there. Returns what to tell
/// the user, if anything.
pub fn toggle(items: &mut Vec<StaffItem>, cursor: &mut usize, kind: HairpinKind) -> Option<String> {
    let at = (*cursor).min(items.len());
    let all = wedges(items);

    // At its first note: take it away, or turn it around
    let starting = all.iter().find(|w| {
        let between = w.start.min(at)..w.start.max(at);
        !has_music(&items[between])
    });
    if let Some(wedge) = starting {
        if wedge.kind != kind {
            items[wedge.start] = kind.start_mark();
            if wedge.closed {
                items[wedge.end] = kind.end_mark();
            }
            return None;
        }
        if wedge.closed {
            remove(items, cursor, wedge.end);
        }
        remove(items, cursor, wedge.start);
        return Some(format!("{} removed", kind.name()));
    }

    let mut at = at;
    let around = all.iter().find(|w| w.start < at && (at <= w.end || !has_music(&items[w.end..at])));
    if let Some(wedge) = around {
        let at_end = wedge.closed && !has_music(&items[wedge.end.min(at)..wedge.end.max(at)]);
        if at_end && wedge.kind == kind {
            if at > wedge.end {
                remove(items, cursor, wedge.end);
                return Some(format!("{} goes on. Press {} again where it ends", kind.name(), kind.key()));
            }
            *cursor = wedge.end + 1; // what is entered next comes after it
            return None;
        }
        if at_end {
            at = at.max(wedge.end + 1);
        } else {
            // Ends here, before a barline that comes in between
            let last = (0..at).rev().find(|&i| is_played(&items[i]));
            // A fermata stays next to its note
            let end = last.map_or(at, |i| if items[i + 1..at].first() == Some(&StaffItem::Fermata) { i + 2 } else { i + 1 });
            if wedge.closed {
                if wedge.kind == kind {
                    items.remove(wedge.end);
                } else {
                    items[wedge.end] = kind.end_mark();
                }
            }
            items.insert(end, wedge.kind.end_mark());
            at += 1;
            if wedge.kind == kind {
                *cursor = at;
                return None;
            }
        }
    }

    items.insert(at, kind.start_mark());
    *cursor = at + 1;
    let ends = all.iter().any(|w| w.closed && w.start < at && at <= w.end);
    (!ends).then(|| format!("{} starts here. Press {} again where it ends", kind.name(), kind.key()))
}

fn remove(items: &mut Vec<StaffItem>, cursor: &mut usize, index: usize) {
    items.remove(index);
    if *cursor > index {
        *cursor -= 1;
    }
}

/// Takes away wedges whose notes have all been deleted.
pub fn remove_empty(items: &mut Vec<StaffItem>, cursor: &mut usize) {
    for wedge in wedges(items).into_iter().rev() {
        if wedge.closed && !has_music(&items[wedge.start..wedge.end]) {
            remove(items, cursor, wedge.end);
            remove(items, cursor, wedge.start);
        }
    }
}

/// How much a wedge changes the velocity when no dynamic says where it leads: two steps, as from
/// `p` to `mf`.
const DEFAULT_CHANGE: u8 = 27;

/// The loudness of a staff while its items are played in order.
pub struct Loudness {
    level: u8,
    ramps: Vec<Ramp>,
    /// The ramp being played, and the level it started from.
    current: Option<(usize, u8)>,
    /// Time from the start of the staff to each item, not counting repeats.
    ticks: Vec<u64>,
}

struct Ramp {
    hairpin: Hairpin,
    /// The dynamic it leads to, if there is one.
    target: Option<u8>,
}

impl Ramp {
    fn end_level(&self, from: u8) -> u8 {
        match self.hairpin.kind {
            HairpinKind::Crescendo => {
                let to = self.target.filter(|t| *t > from);
                to.unwrap_or((from + DEFAULT_CHANGE).min(loudest()).max(from))
            }
            HairpinKind::Diminuendo => {
                let to = self.target.filter(|t| *t < from);
                to.unwrap_or(from.saturating_sub(DEFAULT_CHANGE).max(softest()).min(from))
            }
        }
    }
}

fn loudest() -> u8 {
    dynamic_velocity(DynamicMarking::Fff).unwrap_or(127)
}

fn softest() -> u8 {
    dynamic_velocity(DynamicMarking::Ppp).unwrap_or(1)
}

impl Loudness {
    pub fn new(items: &[StaffItem], level: u8) -> Self {
        let mut now = 0;
        let mut ticks = vec![0];
        for item in items {
            now += match item {
                StaffItem::Rest(d) | StaffItem::Space(d) => duration_ticks(*d),
                _ if item.is_grace() => 0,
                _ => item.notes().first().map_or(0, |n| duration_ticks(n.duration)),
            };
            ticks.push(now);
        }
        let ramps = hairpins(items)
            .into_iter()
            .map(|hairpin| {
                let after = &items[hairpin.items.end..];
                let target = after.iter().take_while(|i| !is_played(i)).find_map(|item| match item {
                    StaffItem::Dynamic(d) => dynamic_velocity(*d),
                    _ => None,
                });
                Ramp { hairpin, target }
            })
            .collect();
        Self { level, ramps, current: None, ticks }
    }

    /// Velocity on reaching the item at `index`. Call it for every item, in playing order.
    pub fn reach(&mut self, index: usize, item: &StaffItem) -> u8 {
        if let Some((i, from)) = self.current {
            let ramp = &self.ramps[i];
            if !ramp.hairpin.items.contains(&index) {
                if index >= ramp.hairpin.items.end {
                    self.level = ramp.end_level(from);
                }
                self.current = None;
            }
        }
        if self.current.is_none() {
            let ramp = self.ramps.iter().position(|r| r.hairpin.items.contains(&index));
            self.current = ramp.map(|i| (i, self.level));
        }
        if let Some((i, from)) = self.current {
            let ramp = &self.ramps[i];
            let Range { start, end } = ramp.hairpin.items;
            let (start, end) = (self.ticks[start], self.ticks[end]);
            let done = (self.ticks[index] - start) as f32 / (end - start).max(1) as f32;
            let change = f32::from(ramp.end_level(from)) - f32::from(from);
            self.level = (f32::from(from) + change * done).round() as u8;
        }
        if let StaffItem::Dynamic(d) = item {
            self.level = dynamic_velocity(*d).unwrap_or(self.level);
        }
        self.level
    }
}

/// Half the height of the open end.
const HALF_OPENING: f32 = 5.5;
/// How far open a wedge is where it goes on to the next line of music.
const OPEN_AT_BREAK: f32 = 0.65;
const OPEN_AFTER_BREAK: f32 = 0.35;
pub(crate) const LEAST_WIDTH: f32 = 14.0;
/// Clear space between the notes and what is under them.
pub(crate) const NOTE_GAP: f32 = 5.0;

/// How much lower lyrics must go under a low note to clear a wedge or dynamic.
pub(crate) const ROOM_UNDER_NOTES: f32 = 2.0 * HALF_OPENING + NOTE_GAP + 4.0;

/// The part of a wedge that is on one line of music.
pub(crate) struct HairpinShape {
    pub x1: f32,
    pub x2: f32,
    /// How far open it is at each end, from 0 to 1.
    open: (f32, f32),
}

impl HairpinShape {
    pub const HALF_OPENING: f32 = HALF_OPENING;

    pub fn draw(&self, out: &mut Vec<DrawPrimitive>, y: f32) {
        for side in [-HALF_OPENING, HALF_OPENING] {
            out.push(DrawPrimitive::Line {
                x1: self.x1,
                y1: y + side * self.open.0,
                x2: self.x2,
                y2: y + side * self.open.1,
                color: "ink".to_string(),
                width: 1.3,
            });
        }
    }
}

/// The wedges of a staff as far as they are in `range`, each with the items it covers there.
/// `xs` covers the whole staff.
pub(crate) fn layout_hairpins(
    items: &[StaffItem],
    range: &Range<usize>,
    xs: &[f32],
) -> Vec<(Range<usize>, HairpinShape)> {
    let mut out = Vec::new();
    for Hairpin { kind, items: covered } in hairpins(items) {
        let here = covered.start.max(range.start)..covered.end.min(range.end);
        let Some(first) = here.clone().find(|&i| is_played(&items[i])) else {
            continue;
        };
        let last = here.rev().find(|&i| is_played(&items[i])).unwrap_or(first);
        let comes_in = has_music(&items[covered.start..first]);
        let goes_on = has_music(&items[last + 1..covered.end]);

        let x1 = xs[first] + if comes_in { -4.0 } else { 8.0 };
        let x2 = xs[last + 1] + 2.0;

        let (from, to) = match (comes_in, goes_on) {
            (false, false) => (0.0, 1.0),
            (false, true) => (0.0, OPEN_AT_BREAK),
            (true, false) => (OPEN_AFTER_BREAK, 1.0),
            (true, true) => (OPEN_AFTER_BREAK, OPEN_AT_BREAK),
        };
        let open = match kind {
            HairpinKind::Crescendo => (from, to),
            HairpinKind::Diminuendo => (1.0 - from, 1.0 - to),
        };
        out.push((first..last + 1, HairpinShape { x1, x2, open }));
    }
    out
}

/// Lowest point of a primitive if it is part of a note between `x1` and `x2`.
pub(crate) fn note_bottom(primitive: &DrawPrimitive, x1: f32, x2: f32) -> Option<f32> {
    let inside = |from: f32, to: f32| to >= x1 - STAFF_LINE_SPACING && from <= x2;
    match primitive {
        DrawPrimitive::NoteStem { notehead_x, y_start, y_end, .. } => {
            inside(*notehead_x, *notehead_x).then_some(y_start.max(*y_end))
        }
        DrawPrimitive::Beam { x1: from, x2: to, y1, y2, .. } => {
            inside(*from, *to).then_some(y1.max(*y2))
        }
        DrawPrimitive::Text { x, y, text, font, .. } if font == "smufl" => {
            // Noteheads, accidentals and articulations
            let of_note = matches!(
                text.chars().next(),
                Some('\u{E0A0}'..='\u{E0FF}' | '\u{E260}'..='\u{E26F}' | '\u{E4A0}'..='\u{E4BF}')
            );
            (of_note && inside(*x, *x)).then_some(y + STEP_Y)
        }
        // Tuplet brackets and numbers
        DrawPrimitive::Line { x1: a, x2: b, y1, y2, color, .. } if color == "muted" => {
            inside(*a, *b).then_some(y1.max(*y2))
        }
        DrawPrimitive::Text { x, y, font, align, .. } if font == "italic" && align == "center" => {
            (x + 5.0 >= x1 && x - 5.0 <= x2).then_some(*y)
        }
        DrawPrimitive::ArcCurve { x1: a, y1, cy, x2: b, y2, .. } => {
            arc_extent((*a, *y1), *cy, (*b, *y2), x1, x2).map(|(_, bottom)| bottom)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{draw_music, SystemSlice};
    use crate::lyrics::StaffRows;
    use crate::model::{BarlineType, Duration, NoteEvent, Score};
    use crate::spacing::system_item_xs;
    use HairpinKind::{Crescendo, Diminuendo};

    /// Builds items from a sketch: `n` is a quarter note, `|` a barline, `<` and `>` start a
    /// wedge, `(` and `)` end a crescendo and a diminuendo, `p` and `f` are dynamics.
    fn items(sketch: &str) -> Vec<StaffItem> {
        let item = |c| match c {
            'n' => StaffItem::Note(NoteEvent { duration: Duration::default(), ..Default::default() }),
            '|' => StaffItem::Barline(BarlineType::Single),
            '<' => Crescendo.start_mark(),
            '(' => Crescendo.end_mark(),
            '>' => Diminuendo.start_mark(),
            ')' => Diminuendo.end_mark(),
            'p' => StaffItem::Dynamic(DynamicMarking::P),
            'f' => StaffItem::Dynamic(DynamicMarking::F),
            _ => panic!("{c}"),
        };
        sketch.chars().map(item).collect()
    }

    /// Presses the key for `kind` with the cursor at `_` and returns the result the same way.
    fn press(sketch: &str, kind: HairpinKind) -> String {
        let mut cursor = sketch.find('_').unwrap();
        let mut all = items(&sketch.replace('_', ""));
        toggle(&mut all, &mut cursor, kind);
        let mut out: String = all
            .iter()
            .map(|item| "n|<(>)pf".chars().find(|c| items(&c.to_string())[0] == *item).unwrap())
            .collect();
        out.insert(cursor, '_');
        out
    }

    fn spans(sketch: &str) -> Vec<(HairpinKind, Range<usize>)> {
        hairpins(&items(sketch)).into_iter().map(|h| (h.kind, h.items)).collect()
    }

    fn velocities(sketch: &str) -> Vec<u8> {
        let all = items(sketch);
        let mut loudness = Loudness::new(&all, 79);
        let levels: Vec<_> = all.iter().enumerate().map(|(i, item)| loudness.reach(i, item)).collect();
        all.iter().zip(levels).filter(|(item, _)| is_played(item)).map(|(_, level)| level).collect()
    }

    #[test]
    fn a_wedge_covers_the_notes_between_its_marks() {
        assert_eq!(spans("n<nn(n"), [(Crescendo, 2..4)]);
        assert_eq!(spans("<nn|(n>n|n)"), [(Crescendo, 1..3), (Diminuendo, 7..10)]);
        assert_eq!(spans("<(n"), []);
        assert_eq!(spans("nn(n)"), []);
    }

    #[test]
    fn a_wedge_without_an_end_stops_at_the_next_dynamic() {
        assert_eq!(spans("n<nnn"), [(Crescendo, 2..5)]);
        assert_eq!(spans("<pnnfn"), [(Crescendo, 2..4)]);
        assert_eq!(spans("<nn>nn"), [(Crescendo, 1..3), (Diminuendo, 4..6)]);
        // With an end of its own, it goes on after the dynamic.
        assert_eq!(spans("<nnfn(n"), [(Crescendo, 1..3), (Crescendo, 4..5)]);
    }

    #[test]
    fn the_same_key_starts_and_ends_a_wedge() {
        assert_eq!(press("nn_", Crescendo), "nn<_");
        assert_eq!(press("nn<nn_", Crescendo), "nn<nn(_");
        assert_eq!(press("n_nnn", Diminuendo), "n>_nnn");
        assert_eq!(press("n>nn_n", Diminuendo), "n>nn)_n");
        // The end goes before the barline.
        assert_eq!(press("n<nn|_n", Crescendo), "n<nn(|_n");
    }

    #[test]
    fn wedges_can_be_shortened_lengthened_and_removed() {
        assert_eq!(press("<nn_nn(n", Crescendo), "<nn(_nnn");
        assert_eq!(press("<nn(_nn", Crescendo), "<nn_nn");
        assert_eq!(press("<nn(|_nn", Crescendo), "<nn|_nn");
        assert_eq!(press("n<_nn(n", Crescendo), "n_nnn");
        assert_eq!(press("n_<nn", Crescendo), "n_nn");
        // Back on the last note's place after deleting it and entering another
        assert_eq!(press("<nn_(", Crescendo), "<nn(_");
    }

    #[test]
    fn the_other_key_turns_a_wedge_around() {
        assert_eq!(press("n<_nn(n", Diminuendo), "n>_nn)n");
        assert_eq!(press("<nn_nn(n", Diminuendo), "<nn(>_nn)n");
        assert_eq!(press("<nn_", Diminuendo), "<nn(>_");
        assert_eq!(press("<nn(_n", Diminuendo), "<nn(>_n");
        assert_eq!(press("<nn|_n", Diminuendo), "<nn(|>_n");
    }

    #[test]
    fn deleting_all_notes_removes_the_wedge() {
        let mut all = items("n<(n>)<n(");
        let mut cursor = 3;
        remove_empty(&mut all, &mut cursor);
        assert_eq!((all, cursor), (items("nn<n("), 1));
    }

    #[test]
    fn notes_get_louder_up_to_the_next_dynamic() {
        assert_eq!(velocities("p<nnnn(fnn"), [52, 62, 73, 83, 93, 93]);
        assert_eq!(velocities("f>nn)pn"), [93, 73, 52]);
        // Also when the dynamic is written before the end mark
        assert_eq!(velocities("p<nnf(n"), [52, 73, 93]);
        // A dynamic in the other direction comes as a surprise after the wedge.
        assert_eq!(velocities("p<nn(pn"), [52, 66, 52]);
    }

    #[test]
    fn without_a_dynamic_the_level_changes_by_two_steps_and_stays() {
        assert_eq!(velocities("p<nnn(nn"), [52, 61, 70, 79, 79]);
        assert_eq!(velocities("p<nnn(>nnn)n"), [52, 61, 70, 79, 70, 61, 52]);
        assert_eq!(velocities("f<n(<n(<n(n"), [93, 120, 120, 120]);
    }

    /// The lines of all wedges on a staff as (x1, opening at x1, x2, opening at x2).
    fn drawn(sketch: &str, range: Range<usize>) -> Vec<(f32, f32, f32, f32)> {
        let mut score = Score::new_starter();
        score.staves.truncate(1);
        score.staves[0].items = items(sketch);
        let slice = SystemSlice {
            item_ranges: &[range],
            item_xs: &system_item_xs(&score.staves, 0.0),
            top_y: 0.0,
            rows: &StaffRows::new(&score.staves),
            placements: &crate::voices::placements(&score.staves),
            left: 0.0,
            right: 1000.0,
            fillers_of: None,
            on_paper: true,
            bar_number_interval: 0,
        };
        let lines: Vec<_> = draw_music(&score, &slice)
            .primitives
            .into_iter()
            .filter_map(|p| match p {
                DrawPrimitive::Line { x1, y1, x2, y2, .. } if y1 != y2 && x1 != x2 => Some((x1, y1, x2, y2)),
                _ => None,
            })
            .collect();
        lines.chunks(2).map(|c| (c[0].0, c[1].1 - c[0].1, c[0].2, c[1].3 - c[0].3)).collect()
    }

    #[test]
    fn wedges_open_and_close() {
        let open = 2.0 * HALF_OPENING;
        let [crescendo, diminuendo] = drawn("<nn(>nn)", 0..8)[..] else { panic!() };
        assert_eq!((crescendo.1, crescendo.3), (0.0, open));
        assert_eq!((diminuendo.1, diminuendo.3), (open, 0.0));
        assert!(crescendo.0 < crescendo.2 && crescendo.2 < diminuendo.0);
    }

    #[test]
    fn a_wedge_across_a_line_break_stays_partly_open() {
        let [first] = drawn("<nn|nn(n", 0..4)[..] else { panic!() };
        let [second] = drawn("<nn|nn(n", 4..8)[..] else { panic!() };
        assert!(first.1 == 0.0 && first.3 > second.1 && second.1 > 0.0);
        assert_eq!(second.3, 2.0 * HALF_OPENING);
        // One that ends at the barline has nothing on the next line.
        assert_eq!(drawn("<nn|(n", 4..6), []);
        assert_eq!(drawn("<nn|(n", 0..4)[0].3, 2.0 * HALF_OPENING);
    }
}
