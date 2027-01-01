//! Moving things on the page by hand.
//!
//! What was moved is kept as its distance from where it goes by itself, so it stays with its note
//! when the music changes. These distances are left out of the layout: whatever isn't moved stays
//! where it is, also next to something that was. They show on pages and in print, but not on one
//! long line, and not in parts, which have a layout of their own.
//!
//! `StaffLayout` refers to items by their index. `Followed` brings those up to date after every
//! command, so that the commands themselves don't need to know about them.

use std::mem::discriminant;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::editor::{EditorCommand, EditorState};
use crate::fermatas::arc_extent;
use crate::layout::{DrawPrimitive, STAFF_LINE_SPACING};
use crate::lyrics;
use crate::model::{Score, Staff, StaffItem};
use crate::page_view::shifted;

/// Parts of a layout unit in which distances are kept. Whole numbers compare and save exactly.
pub(crate) const PER_UNIT: f32 = 10.0;
/// Nothing can go further than this, which is more than the height of a page.
const FURTHEST: i32 = 30_000;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offset {
    pub dx: i32,
    pub dy: i32,
}

impl Offset {
    fn is_zero(&self) -> bool {
        *self == Offset::default()
    }

    pub(crate) fn units(self) -> (f32, f32) {
        (self.dx as f32 / PER_UNIT, self.dy as f32 / PER_UNIT)
    }
}

pub(crate) fn to_tenths(units: f32) -> i32 {
    (units * PER_UNIT).round() as i32
}

/// What about an item was moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Part {
    /// A dynamic, text, tempo or other mark, or a rest, by itself.
    Mark,
    /// Everything that sounds on the beat of a note, or the barline of all staves. Sideways only.
    Column,
    /// The slur, or the part of it on this line, that starts at a note.
    Slur,
    /// The crescendo or diminuendo, or the part of it on this line, that starts at a note or rest.
    Wedge,
    /// A syllable, with the number of its verse.
    Syllable(u8),
    /// The line of music that begins with the item. Up and down only.
    Line,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Move {
    pub index: usize,
    pub part: Part,
    #[serde(flatten)]
    pub by: Offset,
}

/// What was moved on a staff.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StaffLayout {
    pub moves: Vec<Move>,
    /// Added to the distance from the staff above, on every line.
    pub gap: i32,
}

impl StaffLayout {
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub(crate) fn of(&self, index: usize, part: Part) -> Offset {
        self.moves.iter().find(|m| (m.index, m.part) == (index, part)).map(|m| m.by).unwrap_or_default()
    }

    fn set(&mut self, index: usize, part: Part, by: Offset) {
        self.moves.retain(|m| (m.index, m.part) != (index, part));
        if !by.is_zero() {
            self.moves.push(Move { index, part, by });
        }
    }

    /// For a staff whose items are now somewhere else. Those without a place are gone.
    pub(crate) fn with_places(&self, place: impl Fn(usize) -> Option<usize>) -> Self {
        let moves = self.moves.iter().filter_map(|m| Some(Move { index: place(m.index)?, ..m.clone() }));
        Self { moves: moves.collect(), gap: self.gap }
    }
}

/// The texts around the music.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Heading {
    Title,
    Composer,
    Lyricist,
    Copyright,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadingMove {
    pub heading: Heading,
    #[serde(flatten)]
    pub by: Offset,
}

pub(crate) fn heading_offset(moves: &[HeadingMove], heading: Heading) -> Offset {
    moves.iter().find(|m| m.heading == heading).map(|m| m.by).unwrap_or_default()
}

/// Something on the page that can be moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Element {
    Heading { heading: Heading },
    Item { staff: usize, index: usize, part: Part },
    /// The distance between a staff and the one above it.
    Gap { staff: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ElementMove {
    pub element: Element,
    /// From where it goes by itself, in tenths of a scene unit.
    #[serde(flatten)]
    pub to: Offset,
}

/// Directions in which something can go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Axis {
    Both,
    Sideways,
    Upright,
}

impl Element {
    pub(crate) fn axis(self) -> Axis {
        match self {
            Element::Item { part: Part::Column, .. } => Axis::Sideways,
            Element::Item { part: Part::Line, .. } | Element::Gap { .. } => Axis::Upright,
            _ => Axis::Both,
        }
    }
}

/// Where an element is, for the mouse. Notes on one beat are one element in several places.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Movable {
    pub element: Element,
    pub axis: Axis,
    /// What to call it.
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Scene units that it goes for each unit it is moved by: less where a line is drawn smaller.
    pub scale: f32,
    /// How far it is from where it goes by itself, which can be less than was asked for.
    #[serde(flatten)]
    pub by: Offset,
}

impl Movable {
    pub(crate) fn new(element: Element, name: &str, (x1, y1, x2, y2): Box4, by: Offset) -> Self {
        /// Barlines are too thin to point at.
        const LEAST: f32 = 6.0;
        let name = name.to_string();
        let (beside, above) = ((LEAST - (x2 - x1)).max(0.0) * 0.5, (LEAST - (y2 - y1)).max(0.0) * 0.5);
        let (x1, y1, x2, y2) = (x1 - beside, y1 - above, x2 + beside, y2 + above);
        Self { element, axis: element.axis(), name, x: x1, y: y1, w: x2 - x1, h: y2 - y1, scale: 1.0, by }
    }
}

/// Left, top, right and bottom.
pub(crate) type Box4 = (f32, f32, f32, f32);

/// Which primitives show a part of an item.
#[derive(Debug, Clone)]
pub(crate) struct Tag {
    pub staff: usize,
    pub index: usize,
    pub part: Part,
    pub drawn: Range<usize>,
}

/// Collects the tags while a staff is drawn.
#[derive(Debug, Default)]
pub(crate) struct Tags {
    pub staff: usize,
    pub list: Vec<Tag>,
}

impl Tags {
    pub fn add(&mut self, part: Part, index: usize, drawn: Range<usize>) {
        if !drawn.is_empty() {
            self.list.push(Tag { staff: self.staff, index, part, drawn });
        }
    }
}

/// What the user calls an item or a part of it.
pub(crate) fn name_of(item: &StaffItem, part: Part) -> &'static str {
    match (part, item) {
        (Part::Slur, _) => "Slur",
        (Part::Wedge, _) => "Wedge",
        (Part::Syllable(_), _) => "Lyrics",
        (Part::Line, _) => "Line of music",
        (Part::Column, StaffItem::Barline(_)) => "Barline",
        (Part::Column, _) => "Notes on this beat",
        (Part::Mark, StaffItem::Dynamic(_)) => "Dynamic",
        (Part::Mark, StaffItem::Tempo(_)) => "Tempo",
        (Part::Mark, StaffItem::Text(_)) => "Text",
        (Part::Mark, StaffItem::Ending(_)) => "Ending",
        (Part::Mark, StaffItem::Fermata) => "Fermata",
        (Part::Mark, StaffItem::Rehearsal(_)) => "Rehearsal mark",
        (Part::Mark, StaffItem::Rest(_)) => "Rest",
        (Part::Mark, _) => "Sign",
    }
}

/// What a primitive covers, roughly where that depends on the font.
fn bounds(primitive: &DrawPrimitive) -> Box4 {
    match primitive {
        DrawPrimitive::Line { x1, y1, x2, y2, .. } => (x1.min(*x2), y1.min(*y2), x1.max(*x2), y1.max(*y2)),
        DrawPrimitive::Rect { x, y, w, h, .. } => (*x, *y, x + w, y + h),
        DrawPrimitive::Ellipse { cx, cy, rx, ry, .. } => (cx - rx, cy - ry, cx + rx, cy + ry),
        DrawPrimitive::ArcCurve { x1, y1, cy, x2, y2, .. } => {
            let (top, bottom) = arc_extent((*x1, *y1), *cy, (*x2, *y2), *x1, *x2).unwrap_or((*y1, *y2));
            (*x1, top, *x2, bottom)
        }
        DrawPrimitive::Text { x, y, text, size, font, align, .. } => {
            let (width, above, below) = match (font.as_str(), text.chars().next()) {
                // Segno and coda, dynamics, fermatas, rests, noteheads
                ("smufl", Some('\u{E047}' | '\u{E048}')) => (size * 0.6, size * 0.75, size * 0.1),
                ("smufl", Some('\u{E520}'..='\u{E54F}')) => {
                    (text.chars().count() as f32 * size * 0.42, size * 0.42, size * 0.14)
                }
                ("smufl", Some('\u{E4C0}'..='\u{E4CF}')) => (size * 0.6, size * 0.4, 0.0),
                ("smufl", Some('\u{E4E0}'..='\u{E4FF}')) => (size * 0.3, size * 0.3, size * 0.3),
                ("smufl", _) => (size * 0.31, size * 0.125, size * 0.125),
                _ => (lyrics::text_width(text) * size / lyrics::TEXT_SIZE, size * 0.75, size * 0.2),
            };
            let left = match align.as_str() {
                "center" => x - width * 0.5,
                "right" => x - width,
                _ => *x,
            };
            (left, y - above, left + width, y + below)
        }
        DrawPrimitive::NoteStem { notehead_x, y_start, y_end, .. } => {
            (*notehead_x, y_start.min(*y_end), notehead_x + STAFF_LINE_SPACING, y_start.max(*y_end))
        }
        DrawPrimitive::Brace { x, top, bottom, width, .. } => (x - width, *top, *x, *bottom),
        DrawPrimitive::Beam { x1, y1, x2, y2, .. } => (*x1, y1.min(*y2), *x2, y1.max(*y2)),
    }
}

pub(crate) fn bounds_of<'a>(primitives: impl IntoIterator<Item = &'a DrawPrimitive>) -> Box4 {
    let all = primitives.into_iter().map(bounds);
    all.reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))).unwrap_or_default()
}

pub(crate) fn shift(primitives: &mut [DrawPrimitive], (dx, dy): (f32, f32)) {
    for primitive in primitives {
        *primitive = shifted(primitive, (dx, dy));
    }
}

/// Least part of its width that a bar keeps.
const NARROWEST_BAR: f32 = 0.5;
/// Least distance between two beats, unless they were closer.
const CLOSEST: f32 = 14.0;

/// A beat or barline on a line, for all staves.
#[derive(Debug)]
pub(crate) struct Column {
    /// Its items, as staff and index in the score.
    pub items: Vec<(usize, usize)>,
    /// Which of them stands for all.
    pub holder: (usize, usize),
    pub dx: f32,
    is_bar: bool,
    is_note: bool,
    x: f32,
}

/// Moves the beats and barlines of a line. Each staff comes with its items, the range of those on
/// the line, and where they are. Returns the columns that can be moved.
pub(crate) fn move_columns(staves: &[Staff], ranges: &[Range<usize>], xs: &mut [&mut [f32]]) -> Vec<Column> {
    let is_bar = |i: &StaffItem| matches!(i, StaffItem::Barline(_));
    let is_note = |i: &StaffItem| !i.is_grace() && !i.notes().is_empty();
    let has_place = |i: &StaffItem| {
        use StaffItem::{Clef, KeySignature, Rest, Space, TimeSignature};
        is_bar(i) || is_note(i) || matches!(i, Clef(_) | KeySignature(_) | TimeSignature { .. } | Rest(_) | Space(_))
    };
    let mut columns: Vec<Column> = Vec::new();
    for (s, (staff, range)) in staves.iter().zip(ranges).enumerate() {
        for i in range.clone().filter(|&i| has_place(&staff.items[i])) {
            let (item, x) = (&staff.items[i], xs[s][i - range.start]);
            let (bar, note) = (is_bar(item), is_note(item));
            let same = columns.iter_mut().find(|c| (c.x - x).abs() < 0.05 && c.is_bar == bar);
            let column = match same {
                Some(column) => column,
                None => {
                    columns.push(Column { items: Vec::new(), holder: (s, i), dx: 0.0, is_bar: bar, is_note: note, x });
                    columns.last_mut().expect("just added")
                }
            };
            if note && !column.is_note {
                column.is_note = true;
                column.holder = (s, i);
            }
            column.items.push((s, i));
            let by = staff.layout.of(i, Part::Column).units().0;
            if (bar || note) && column.dx == 0.0 && by != 0.0 {
                (column.holder, column.dx) = ((s, i), by);
            }
        }
    }
    columns.sort_by(|a, b| a.x.total_cmp(&b.x));
    // The barline that ends the line stays at the edge of the page.
    let Some(end) = columns.iter().rposition(|c| c.is_bar).filter(|&i| i + 1 == columns.len()).or(columns.len().checked_sub(1)) else {
        return columns;
    };
    columns[end].dx = if columns[end].is_bar { 0.0 } else { columns[end].dx };
    if columns.iter().all(|c| c.dx == 0.0) {
        return movable_columns(columns, end);
    }

    // The bars on both sides of a barline that moves get wider and narrower.
    let edges: Vec<usize> = (0..=end).filter(|&i| i == 0 || i == end || columns[i].is_bar).collect();
    let old: Vec<f32> = columns.iter().map(|c| c.x).collect();
    let mut new = old.clone();
    for w in edges.windows(3).filter(|w| columns[w[1]].is_bar) {
        let [before, bar, after] = [w[0], w[1], w[2]];
        let least = new[before] + NARROWEST_BAR * (old[bar] - old[before]);
        let most = old[after] - NARROWEST_BAR * (old[after] - old[bar]);
        new[bar] = (old[bar] + columns[bar].dx).min(most).max(least);
    }
    for w in edges.windows(2) {
        let (a, b) = (w[0], w[1]);
        for i in a + 1..b {
            new[i] = new[a] + (old[i] - old[a]) * (new[b] - new[a]) / (old[b] - old[a]).max(1.0);
        }
    }
    for &bar in &edges {
        if columns[bar].is_bar {
            columns[bar].dx = new[bar] - old[bar];
        }
    }
    // Then the beats, as far as there is room.
    // Those going right start with the last, so that beats moved together make room for each other.
    let (right, left): (Vec<usize>, Vec<usize>) = (0..columns.len()).partition(|&i| columns[i].dx > 0.0);
    for i in right.into_iter().rev().chain(left) {
        let wanted = columns[i].dx;
        if columns[i].is_bar || wanted == 0.0 {
            continue;
        }
        let room = |a: f32, b: f32| (b - a - CLOSEST).max(0.0);
        let least = if i == 0 { -CLOSEST } else { -room(new[i - 1], new[i]) };
        let most = new.get(i + 1).map_or(f32::MAX, |&next| room(new[i], next));
        columns[i].dx = wanted.clamp(least, most);
        new[i] += columns[i].dx;
    }

    for (s, (staff, range)) in staves.iter().zip(ranges).enumerate() {
        // Marks and grace notes go along with what they come before.
        let mut by = 0.0;
        for i in range.clone().rev() {
            if has_place(&staff.items[i]) {
                let column = columns.iter().position(|c| c.items.contains(&(s, i)));
                by = column.map_or(0.0, |c| new[c] - old[c]);
            }
            xs[s][i - range.start] += by;
        }
    }
    movable_columns(columns, end)
}

fn movable_columns(columns: Vec<Column>, end: usize) -> Vec<Column> {
    let all = columns.into_iter().enumerate();
    all.filter(|(i, c)| c.is_note || c.is_bar && *i != end).map(|(_, c)| c).collect()
}

/// Where the line that starts at these items was moved to: the staff that says so, and how far.
pub(crate) fn line_offset(staves: &[Staff], starts: impl Iterator<Item = usize>) -> (usize, Offset) {
    let all = staves.iter().zip(starts).map(|(staff, start)| staff.layout.of(start, Part::Line));
    all.enumerate().find(|(_, by)| !by.is_zero()).unwrap_or_default()
}

fn offsets(score: &mut Score, ElementMove { element, to }: ElementMove) {
    let limit = |d: i32| d.clamp(-FURTHEST, FURTHEST);
    let to = match element.axis() {
        Axis::Both => Offset { dx: limit(to.dx), dy: limit(to.dy) },
        Axis::Sideways => Offset { dx: limit(to.dx), dy: 0 },
        Axis::Upright => Offset { dx: 0, dy: limit(to.dy) },
    };
    match element {
        Element::Heading { heading } => {
            let moves = &mut score.metadata.heading_moves;
            moves.retain(|m| m.heading != heading);
            if !to.is_zero() {
                moves.push(HeadingMove { heading, by: to });
            }
        }
        Element::Item { staff, index, part } => {
            if let Some(staff) = score.staves.get_mut(staff).filter(|s| index < s.items.len()) {
                staff.layout.set(index, part, to);
            }
        }
        Element::Gap { staff } => {
            if let Some(staff) = score.staves.get_mut(staff) {
                staff.layout.gap = to.dy;
            }
        }
    }
}

/// Whether anything in the score was moved by hand.
pub(crate) fn is_arranged(score: &Score) -> bool {
    !score.metadata.heading_moves.is_empty() || score.staves.iter().any(|s| !s.layout.is_empty())
}

pub(crate) fn clear(score: &mut Score) {
    score.metadata.heading_moves.clear();
    score.staves.iter_mut().for_each(|s| s.layout = StaffLayout::default());
}

impl EditorState {
    /// Puts things where they are wanted. With `goes_on`, as part of the undo step before.
    pub(crate) fn arrange(&mut self, moves: &[ElementMove], goes_on: bool) {
        if !goes_on {
            self.push_undo();
        }
        moves.iter().for_each(|&m| offsets(&mut self.score, m));
        self.dirty = true;
    }

    pub(crate) fn reset_arrangement(&mut self) {
        if is_arranged(&self.score) {
            self.push_undo();
            clear(&mut self.score);
            self.dirty = true;
        }
    }
}

/// The items as they were before a command, to find them again after it.
pub(crate) struct Followed {
    /// Id, items and layout of every staff.
    staves: Vec<(u32, Vec<StaffItem>, StaffLayout)>,
    /// Staff id and index of the cursor.
    cursor: (u32, usize),
}

impl Followed {
    /// `None` if there is nothing to follow.
    pub fn before(editor: &EditorState, cmd: &EditorCommand) -> Option<Self> {
        use EditorCommand::{Arrange, NewScore, Redo, ResetArrangement, Undo};
        let replaces = matches!(cmd, Undo | Redo | NewScore | Arrange { .. } | ResetArrangement);
        if replaces || editor.score.staves.iter().all(|s| s.layout.moves.is_empty()) {
            return None;
        }
        let staves = editor.score.staves.iter().zip(editor.staff_ids());
        Some(Self {
            staves: staves.map(|(s, &id)| (id, s.items.clone(), s.layout.clone())).collect(),
            cursor: (editor.staff_ids()[editor.cursor.staff_index], editor.cursor.item_index),
        })
    }

    pub fn follow(self, editor: &mut EditorState) {
        let ids = editor.staff_ids().to_vec();
        let now = (ids[editor.cursor.staff_index], editor.cursor.item_index);
        for (staff, id) in editor.score.staves.iter_mut().zip(ids) {
            let Some((_, items, layout)) = self.staves.iter().find(|(old, ..)| *old == id) else {
                staff.layout = StaffLayout::default();
                continue;
            };
            if layout.moves.is_empty() || *items == staff.items {
                continue;
            }
            let at = |(staff, index): (u32, usize)| if staff == id { index } else { usize::MAX };
            let places = places(items, &staff.items, at(self.cursor).min(at(now)));
            staff.layout = layout.with_places(|index| places.get(index).copied().flatten());
        }
    }
}

/// Where each of the old items is now. Of several equal ones, those before `edited` stay.
fn places(old: &[StaffItem], new: &[StaffItem], edited: usize) -> Vec<Option<usize>> {
    /// More pairs than this to compare would take too long.
    const MOST: usize = 4_000_000;
    let same = |a: &StaffItem, b: &StaffItem| a == b;
    let alike = |a: &StaffItem, b: &StaffItem| {
        discriminant(a) == discriminant(b) || !a.notes().is_empty() && !b.notes().is_empty()
    };
    let mut out = vec![None; old.len()];
    let mut start = old.iter().zip(new).take_while(|(a, b)| same(a, b)).count();
    if old.len() != new.len() {
        start = start.min(edited);
    }
    let left = (old.len() - start).min(new.len() - start);
    let tail = old.iter().rev().zip(new.iter().rev()).take(left).take_while(|(a, b)| same(a, b)).count();
    (0..start).for_each(|i| out[i] = Some(i));
    (1..=tail).for_each(|i| out[old.len() - i] = Some(new.len() - i));
    let (a, b) = (&old[start..old.len() - tail], &new[start..new.len() - tail]);

    // Items that were changed and not added or removed
    let pair = |out: &mut Vec<Option<usize>>, from: Range<usize>, to: Range<usize>| {
        if from.len() == to.len() {
            for (i, j) in from.zip(to).filter(|&(i, j)| alike(&a[i], &b[j])) {
                out[start + i] = Some(start + j);
            }
        }
    };
    if a.len() == b.len() || a.len() * b.len() > MOST {
        pair(&mut out, 0..a.len(), 0..b.len());
        return out;
    }
    // Longest common subsequence
    let width = b.len() + 1;
    let mut longest = vec![0u16; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            longest[i * width + j] = match same(&a[i], &b[j]) {
                true => longest[(i + 1) * width + j + 1] + 1,
                false => longest[(i + 1) * width + j].max(longest[i * width + j + 1]),
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let (mut from, mut to) = (0, 0);
    while i < a.len() && j < b.len() {
        if same(&a[i], &b[j]) {
            pair(&mut out, from..i, to..j);
            out[start + i] = Some(start + j);
            (i, j) = (i + 1, j + 1);
            (from, to) = (i, j);
        } else if longest[(i + 1) * width + j] >= longest[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    pair(&mut out, from..a.len(), to..b.len());
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{build_layout, overlaps::random_score, LayoutScene};
    use crate::model::{BarlineType, DynamicMarking};
    use crate::page_view::PageSetup;
    use crate::pagination::{print_pages, PaperSize, PrintOptions};
    use EditorCommand::*;

    const SETUP: PageSetup = PageSetup { paper: PaperSize::Letter, staff_mm: 7.0 };

    fn run(ed: &mut EditorState, commands: &[EditorCommand]) {
        commands.iter().for_each(|c| ed.apply(c.clone()));
    }

    /// Both staves with bars of four quarter notes, and a dynamic on the second note.
    fn score(bars: usize) -> EditorState {
        let mut ed = EditorState::new();
        let bar = [InsertNote, InsertNote, InsertNote, InsertNote, InsertBarline];
        for staff in 0..2 {
            ed.cursor.staff_index = staff;
            ed.cursor.item_index = 3;
            (0..bars).for_each(|_| run(&mut ed, &bar));
        }
        ed.score.staves[0].items.insert(4, StaffItem::Dynamic(DynamicMarking::F));
        ed.score.metadata.title = "A Title".into();
        ed.cursor = Default::default();
        ed.page_view = Some(SETUP);
        ed.arranging = true;
        ed
    }

    fn item(staff: usize, index: usize, part: Part) -> Element {
        Element::Item { staff, index, part }
    }

    fn arrange(ed: &mut EditorState, element: Element, dx: i32, dy: i32) {
        ed.apply(Arrange { moves: vec![ElementMove { element, to: Offset { dx, dy } }], goes_on: false });
    }

    fn all(scene: &LayoutScene, element: Element) -> Vec<&Movable> {
        scene.movables.iter().filter(|m| m.element == element).collect()
    }

    fn place(ed: &EditorState, element: Element) -> Movable {
        let scene = build_layout(ed);
        all(&scene, element).first().unwrap_or_else(|| panic!("no {element:?}")).to_owned().clone()
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.06
    }

    #[test]
    fn a_mark_moves_and_nothing_else_does() {
        let mut ed = score(2);
        let before = build_layout(&ed);
        let dynamic = item(0, 4, Part::Mark);
        arrange(&mut ed, dynamic, 55, -120);
        let after = build_layout(&ed);
        assert_eq!(before.movables.len(), after.movables.len());
        for (a, b) in before.movables.iter().zip(&after.movables) {
            let (dx, dy) = if a.element == dynamic { (5.5, -12.0) } else { (0.0, 0.0) };
            assert!(near(a.x + dx, b.x) && near(a.y + dy, b.y), "{a:?} {b:?}");
        }
        assert_eq!(after.primitives.iter().filter(|p| !before.primitives.contains(p)).count(), 1);
        run(&mut ed, &[Undo]);
        assert_eq!(build_layout(&ed).movables, before.movables);
    }

    #[test]
    fn a_drag_is_one_undo_step() {
        let mut ed = score(1);
        let title = Element::Heading { heading: Heading::Title };
        for dx in 1..5 {
            let to = Offset { dx: dx * 10, dy: 0 };
            ed.apply(Arrange { moves: vec![ElementMove { element: title, to }], goes_on: dx > 1 });
        }
        assert_eq!(place(&ed, title).by.dx, 40);
        run(&mut ed, &[Undo]);
        assert!(!is_arranged(&ed.score));
        run(&mut ed, &[Redo, ResetArrangement]);
        assert!(!is_arranged(&ed.score));
        run(&mut ed, &[Undo]);
        assert_eq!(place(&ed, title).by.dx, 40);
    }

    #[test]
    fn notes_on_a_beat_move_together_and_keep_their_order() {
        let mut ed = score(4);
        let note = item(0, 5, Part::Column); // the second note
        let scene = build_layout(&ed);
        let before: Vec<f32> = all(&scene, note).iter().map(|m| m.x).collect();
        assert_eq!(before.len(), 2, "one on each staff");
        arrange(&mut ed, note, 50, 999);
        let scene = build_layout(&ed);
        for (a, b) in before.iter().zip(all(&scene, note)) {
            assert!(near(a + 5.0, b.x), "{a} {b:?}");
            assert_eq!(b.by, Offset { dx: 50, dy: 0 });
        }
        // Not past the next one, and it says how far it went
        arrange(&mut ed, note, 20_000, 0);
        let (moved, next) = (place(&ed, note), place(&ed, item(0, 6, Part::Column)));
        assert!(moved.x + 10.0 < next.x && moved.by.dx < 2_000, "{moved:?} {next:?}");
        // Several make room for each other.
        run(&mut ed, &[ResetArrangement]);
        let notes = [5, 6].map(|i| item(0, i, Part::Column));
        let before = notes.map(|n| place(&ed, n).x);
        let to = Offset { dx: 200, dy: 0 };
        ed.apply(Arrange { moves: notes.map(|element| ElementMove { element, to }).to_vec(), goes_on: false });
        for (note, x) in notes.into_iter().zip(before) {
            assert!(near(place(&ed, note).x, x + 20.0), "{x} {:?}", place(&ed, note));
        }
        // Seen from the other staff, it is the same element.
        assert!(all(&build_layout(&ed), item(1, 4, Part::Column)).is_empty());
    }

    #[test]
    fn a_barline_makes_one_bar_wider_and_the_other_narrower() {
        let mut ed = score(4);
        let barline = item(0, 8, Part::Column);
        assert_eq!(ed.score.staves[0].items[8], StaffItem::Barline(BarlineType::Single));
        let xs = |ed: &EditorState| -> Vec<f32> {
            [3, 7, 8, 9, 12].map(|i| place(ed, item(0, i, Part::Column)).x).to_vec()
        };
        let before = xs(&ed);
        arrange(&mut ed, barline, 200, 0);
        let after = xs(&ed);
        assert!(near(before[0], after[0]), "{before:?} {after:?}");
        assert!(after[1] > before[1] && near(before[2] + 20.0, after[2]) && after[3] > before[3]);
        assert!(after[4] - after[3] < before[4] - before[3]);
        // The barline at the end of the line stays at the edge.
        let last = ed.score.staves[0].items.len() - 1;
        assert!(all(&build_layout(&ed), item(0, last, Part::Column)).is_empty());
    }

    #[test]
    fn lines_and_staves_move_up_and_down() {
        let mut ed = score(30);
        let scene = build_layout(&ed);
        let lines: Vec<Movable> =
            scene.movables.iter().filter(|m| matches!(m.element, Element::Item { part: Part::Line, .. })).cloned().collect();
        assert!(lines.len() > 3);
        arrange(&mut ed, lines[1].element, 70, 100);
        for (i, line) in lines.iter().enumerate() {
            let dy = if i == 1 { 10.0 } else { 0.0 };
            let now = place(&ed, line.element);
            assert!(near(now.y, line.y + dy) && near(now.x, line.x), "{i}");
        }
        // Not off the paper
        arrange(&mut ed, lines[1].element, 0, -29_000);
        assert!(place(&ed, lines[1].element).y > 0.0);

        let gap = Element::Gap { staff: 1 };
        let distance = |ed: &EditorState| place(ed, gap).y - place(ed, lines[0].element).y;
        let before = distance(&ed);
        arrange(&mut ed, gap, 0, 150);
        assert!(near(distance(&ed), before + 15.0));
        arrange(&mut ed, gap, 0, -9_000);
        assert!(distance(&ed) >= 4.0 * STAFF_LINE_SPACING);
    }

    #[test]
    fn it_prints_as_it_shows() {
        let mut ed = score(6);
        arrange(&mut ed, item(0, 4, Part::Mark), 300, 300);
        let heading = Element::Heading { heading: Heading::Title };
        arrange(&mut ed, heading, -500, 40);
        let options =
            PrintOptions { paper: SETUP.paper, staff_mm: SETUP.staff_mm, staves: vec![], bar_number_interval: 0 };
        let printed = |ed: &EditorState, staves: Vec<usize>| {
            print_pages(&ed.score, "A Title", &PrintOptions { staves, ..options.clone() }).unwrap().0
        };
        let text = |layout: &crate::pagination::PrintLayout, wanted: &str| {
            let blocks = layout.pages[0].blocks.iter();
            let mut found = blocks.flat_map(|b| b.primitives.iter().map(move |p| (b, p))).filter_map(|(b, p)| match p {
                DrawPrimitive::Text { x, y, text, .. } if text == wanted => Some((b.x + x * b.scale, b.y + y * b.scale)),
                _ => None,
            });
            found.next().unwrap()
        };
        let layout = printed(&ed, vec![]);
        let scale = layout.staff_mm * 72.0 / 25.4 / (4.0 * STAFF_LINE_SPACING);
        let scene = build_layout(&ed);
        for wanted in ["A Title", "\u{E522}"] {
            let (x, y) = text(&layout, wanted);
            let shown = scene.primitives.iter().any(|p| matches!(p, DrawPrimitive::Text { x: a, y: b, text, .. }
                if text == wanted && near(a * scale, x) && near(b * scale, y)));
            assert!(shown, "{wanted}");
        }
        let title = scene.names.iter().find(|n| n.drawn == "A Title").unwrap();
        assert!(near(title.x * scale, text(&layout, "A Title").0));
        // A part has its own layout.
        let part = printed(&ed, vec![0]);
        clear(&mut ed.score);
        assert_eq!(part, printed(&ed, vec![0]));
    }

    #[test]
    fn what_was_moved_stays_with_its_item() {
        let mut ed = score(3);
        let (dynamic, later) = (item(0, 4, Part::Mark), item(0, 11, Part::Column));
        arrange(&mut ed, dynamic, 30, 0);
        arrange(&mut ed, later, 20, 0);
        let at = |ed: &EditorState| -> Vec<(usize, i32)> {
            ed.score.staves[0].layout.moves.iter().map(|m| (m.index, m.by.dx)).collect()
        };
        assert_eq!(at(&ed), [(4, 30), (11, 20)]);
        // A note like those around it, in front of both
        ed.cursor.item_index = 3;
        run(&mut ed, &[InsertNote]);
        assert_eq!(at(&ed), [(5, 30), (12, 20)]);
        run(&mut ed, &[DeleteBefore]);
        assert_eq!(at(&ed), [(4, 30), (11, 20)]);
        // Between them
        ed.cursor.item_index = 7;
        run(&mut ed, &[InsertRest]);
        assert_eq!(at(&ed), [(4, 30), (12, 20)]);
        // Changed but still there
        run(&mut ed, &[SelectAll, ToggleAccent, Transpose { by: crate::selected_notes::Interval::Steps(1) }]);
        assert_eq!(at(&ed), [(4, 30), (12, 20)]);
        run(&mut ed, &[Undo, Undo, Undo]);
        assert_eq!(at(&ed), [(4, 30), (11, 20)]);
        // Gone together with the item
        run(&mut ed, &[SelectAll, DeleteAt]);
        assert_eq!(at(&ed), []);
    }

    #[test]
    fn staves_take_it_along() {
        use crate::score_setup::SetupChange;
        let mut ed = score(1);
        arrange(&mut ed, item(0, 4, Part::Mark), 30, 0);
        run(&mut ed, &[EditSetup { change: SetupChange::MoveStaff { staff: 0, up: false } }]);
        assert!(ed.score.staves[0].layout.is_empty());
        assert_eq!(ed.score.staves[1].layout.of(4, Part::Mark).dx, 30);
    }

    #[test]
    fn rests_for_several_bars_do_not_get_in_the_way() {
        let mut ed = EditorState::new();
        ed.page_view = Some(SETUP);
        run(&mut ed, &[InsertBarRests { bars: 5 }, InsertNote, PressDynamic { key: crate::dynamics::DynamicKey::Forte }]);
        ed.cursor.item_index = 0;
        run(&mut ed, &[MoveUp]);
        ed.arranging = true;
        let index = ed.score.staves[0].items.iter().position(|i| matches!(i, StaffItem::Dynamic(_)));
        let Some(index) = index else { panic!("no dynamic in {:?}", ed.score.staves[0].items) };
        let dynamic = item(0, index, Part::Mark);
        let before = place(&ed, dynamic);
        arrange(&mut ed, dynamic, 100, 0);
        assert!(near(place(&ed, dynamic).x, before.x + 10.0));
    }

    #[test]
    fn everything_says_where_it_is_and_can_be_moved() {
        for seed in 1..=12 {
            let mut ed = random_score(seed);
            run(&mut ed, &[MoveLeft]); // puts marks and voices in order
            ed.page_view = Some(SETUP);
            ed.arranging = true;
            let scene = build_layout(&ed);
            for element in scene.movables.iter().map(|m| m.element).step_by(11) {
                let before = place(&ed, element);
                assert!(before.w > 0.0 && before.h > 0.0, "{seed}: {before:?}");
                arrange(&mut ed, element, 40, 40);
                let after = place(&ed, element);
                let moved = (after.x - before.x, after.y - before.y);
                let by = (after.by.dx as f32 / PER_UNIT * after.scale, after.by.dy as f32 / PER_UNIT * after.scale);
                // Other spacing or distances can take more or less room over the line.
                let sideways = (moved.0 - by.0).abs() < 0.2;
                let upright = (moved.1 - by.1).abs() < 0.2
                    || matches!(element, Element::Gap { .. } | Element::Item { part: Part::Column, .. });
                assert!(sideways && upright, "{seed}: {before:?} {after:?}");
                run(&mut ed, &[Undo]);
            }
        }
    }
}
