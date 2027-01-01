//! `ppp` to `fff`: entering them, and drawing them level with the wedges next to them.
//!
//! A dynamic is an item before the note or rest it is under, in the same bar. It takes no place of
//! its own, so the cursor steps over it, and it goes with that note.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::arrange::{Part, Tags};
use crate::hairpins::{
    before_starts, hairpins, is_level, is_played, layout_hairpins, note_bottom, HairpinShape,
    LEAST_WIDTH, NOTE_GAP,
};
use crate::layout::{head_center, DrawPrimitive, SMUF_EM};
use crate::model::{DynamicMarking, StaffItem};
use crate::texts::{is_text, owner_at};

/// The dynamics behind one key. Pressing it again goes on to the next one, and after the last
/// one takes the dynamic away.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynamicKey {
    Piano,
    Forte,
    MezzoPiano,
    MezzoForte,
}

impl DynamicKey {
    fn markings(self) -> &'static [DynamicMarking] {
        use DynamicMarking::*;
        match self {
            DynamicKey::Piano => &[P, Pp, Ppp],
            DynamicKey::Forte => &[F, Ff, Fff],
            DynamicKey::MezzoPiano => &[Mp],
            DynamicKey::MezzoForte => &[Mf],
        }
    }
}

/// Puts a dynamic under the note or rest at the cursor, or under the next one when there is none,
/// or changes or removes the one that is there. Returns what to tell the user, if anything.
pub fn press(items: &mut Vec<StaffItem>, cursor: &mut usize, key: DynamicKey) -> Option<String> {
    let markings = key.markings();
    change(items, cursor, |now| match markings.iter().position(|m| *m == now) {
        Some(i) => markings.get(i + 1).copied(),
        None => Some(markings[0]),
    }, markings[0])
}

/// Puts `marking` where `press` would, in place of the one that is there.
pub fn set(items: &mut Vec<StaffItem>, cursor: &mut usize, marking: DynamicMarking) {
    change(items, cursor, |_| Some(marking), marking);
}

/// Changes the dynamic at the cursor to what `next` says, or removes it, or adds `first`.
fn change(
    items: &mut Vec<StaffItem>,
    cursor: &mut usize,
    next: impl Fn(DynamicMarking) -> Option<DynamicMarking>,
    first: DynamicMarking,
) -> Option<String> {
    let owner = owner_at(items, *cursor);
    let Some(index) = levels_of(items, owner).next() else {
        items.insert(owner, StaffItem::Dynamic(first));
        if *cursor >= owner {
            *cursor += 1;
        }
        return None;
    };
    let StaffItem::Dynamic(now) = items[index] else { return None };
    match next(now) {
        Some(next) => {
            items[index] = StaffItem::Dynamic(next);
            None
        }
        None => {
            items.remove(index);
            if *cursor > index {
                *cursor -= 1;
            }
            Some("Dynamic removed".into())
        }
    }
}

/// The dynamics under the note or rest at `owner`, or under the trailing slot, last one first.
fn levels_of(items: &[StaffItem], owner: usize) -> impl Iterator<Item = usize> + '_ {
    marks_of(items, owner).filter(|&i| is_level(&items[i]))
}

/// The dynamics and texts of the note or rest at `owner`, last one first.
fn marks_of(items: &[StaffItem], owner: usize) -> impl Iterator<Item = usize> + '_ {
    let stops = |i: &usize| is_played(&items[*i]) || is_barline(&items[*i]);
    let marks = |i: &usize| is_level(&items[*i]) || is_text(&items[*i]);
    (0..owner).rev().take_while(move |i| !stops(i)).filter(marks)
}

/// The note, rest or trailing slot that the dynamic or text at `index` belongs to. `None` when it
/// stands before a barline, as imported ones can.
pub(crate) fn owner(items: &[StaffItem], index: usize) -> Option<usize> {
    let next = (index + 1..items.len()).find(|&i| is_played(&items[i]) || is_barline(&items[i]));
    match next {
        Some(i) if is_barline(&items[i]) => None,
        _ => Some(next.unwrap_or(items.len())),
    }
}

fn is_barline(item: &StaffItem) -> bool {
    matches!(item, StaffItem::Barline(_))
}

/// Takes away the dynamics and texts of the note or rest at `index`, which is about to be deleted.
/// Returns its new index.
pub(crate) fn remove_marks_of(items: &mut Vec<StaffItem>, index: usize) -> usize {
    if !items.get(index).is_some_and(is_played) {
        return index;
    }
    let marks: Vec<usize> = marks_of(items, index).collect();
    for &mark in &marks {
        items.remove(mark);
    }
    index - marks.len()
}

/// Moves a place where something is about to be inserted from right before a note to before its
/// dynamic and texts, which stay with that note.
pub(crate) fn before_marks(items: &[StaffItem], at: usize) -> usize {
    if at >= items.len() {
        return at;
    }
    let run = before_starts(items, at);
    (run..at).find(|&i| is_level(&items[i]) || is_text(&items[i])).unwrap_or(at)
}

/// The room that the dynamics under a note need.
pub(crate) struct LevelRoom {
    /// The note, rest or trailing slot they are under.
    pub owner: usize,
    pub width: f32,
    /// Least distance to the dynamic before, with room for a wedge between them.
    pub gap: f32,
}

/// The room for all dynamics of a staff, from left to right.
pub(crate) fn level_rooms(items: &[StaffItem]) -> Vec<LevelRoom> {
    let mut rooms: Vec<LevelRoom> = Vec::new();
    let hairpins = hairpins(items);
    for (i, item) in items.iter().enumerate() {
        let StaffItem::Dynamic(marking) = item else { continue };
        let (Some((_, width)), Some(owner)) = (glyph(*marking), owner(items, i)) else { continue };
        if let Some(room) = rooms.last_mut().filter(|r| r.owner == owner) {
            room.width += 2.0 * (width + LEVEL_GAP);
            continue;
        }
        let since = rooms.last().map_or(0, |r| r.owner);
        let wedge = hairpins.iter().any(|h| since <= h.items.start && h.items.end <= owner);
        let gap = if wedge { AFTER_LEVEL + LEAST_WIDTH + BEFORE_LEVEL } else { LEVEL_GAP };
        rooms.push(LevelRoom { owner, width, gap });
    }
    rooms
}

/// SMuFL glyph of a dynamic and the width it needs in the widest of the music fonts. `None` for
/// the marks of a wedge.
fn glyph(marking: DynamicMarking) -> Option<(&'static str, f32)> {
    match marking {
        DynamicMarking::Ppp => Some(("\u{E52A}", 46.0)),
        DynamicMarking::Pp => Some(("\u{E52B}", 32.0)),
        DynamicMarking::P => Some(("\u{E520}", 20.0)),
        DynamicMarking::Mp => Some(("\u{E52C}", 36.0)),
        DynamicMarking::Mf => Some(("\u{E52D}", 38.0)),
        DynamicMarking::F => Some(("\u{E522}", 20.0)),
        DynamicMarking::Ff => Some(("\u{E52F}", 28.0)),
        DynamicMarking::Fff => Some(("\u{E530}", 39.0)),
        _ => None,
    }
}

/// From the middle of a line of dynamics and wedges to the baseline of the letters.
const BASELINE: f32 = 3.0;
/// Half the height of the letters.
const HALF_HEIGHT: f32 = 9.0;
/// Clear space between two dynamics, and between a dynamic and a wedge after or before it.
const LEVEL_GAP: f32 = 4.0;
const AFTER_LEVEL: f32 = 5.0;
const BEFORE_LEVEL: f32 = 6.0;

enum Shape {
    Level(&'static str),
    Hairpin(HairpinShape),
}

struct Piece {
    items: Range<usize>,
    x1: f32,
    x2: f32,
    /// Where its middle goes.
    y: f32,
    shape: Shape,
}

/// Draws the dynamics and wedges of a staff that are in `range`. `xs` covers the whole staff, and
/// `out[drawn..]` is what has been drawn of this staff so far, which they stay clear of. Those
/// that follow each other directly are at the same height.
pub(crate) fn draw_dynamics(
    out: &mut Vec<DrawPrimitive>,
    drawn: usize,
    items: &[StaffItem],
    range: Range<usize>,
    xs: &[f32],
    staff_bottom: f32,
    tags: &mut Tags,
) {
    let mut levels: Vec<Piece> = Vec::new();
    for i in range.clone().rev() {
        let StaffItem::Dynamic(marking) = items[i] else { continue };
        let Some((text, width)) = glyph(marking) else { continue };
        let center = match owner(items, i) {
            Some(owner) => head_center(items.get(owner), xs[owner]),
            None => xs[i],
        };
        // A second one under the same note goes to the left of the first.
        let end = levels.last().map_or(f32::MAX, |next| next.x1 - LEVEL_GAP);
        let x2 = (center + width * 0.5).min(end);
        levels.push(Piece { items: i..i + 1, x1: x2 - width, x2, y: 0.0, shape: Shape::Level(text) });
    }
    let mut pieces: Vec<Piece> = Vec::new();
    for (covered, mut shape) in layout_hairpins(items, &range, xs) {
        let before = levels.iter().find(|l| owner(items, l.items.start) == Some(covered.start));
        let after = levels.iter().rev().find(|l| l.items.start >= covered.end);
        if let Some(level) = before {
            shape.x1 = shape.x1.max(level.x2 + AFTER_LEVEL);
        }
        if let Some(wedge) = pieces.last() {
            shape.x1 = shape.x1.max(wedge.x2 + LEVEL_GAP);
        }
        if let Some(level) = after {
            shape.x2 = shape.x2.min(level.x1 - BEFORE_LEVEL);
        }
        shape.x2 = shape.x2.max(shape.x1 + LEAST_WIDTH);
        pieces.push(Piece { items: covered, x1: shape.x1, x2: shape.x2, y: 0.0, shape: Shape::Hairpin(shape) });
    }
    pieces.append(&mut levels);
    pieces.sort_by_key(|p| p.items.start);

    for piece in &mut pieces {
        let notes = out[drawn..].iter().filter_map(|p| note_bottom(p, piece.x1, piece.x2));
        let half = match &piece.shape {
            Shape::Level(_) => HALF_HEIGHT,
            Shape::Hairpin(_) => HairpinShape::HALF_OPENING,
        };
        let lowest = notes.fold(0.0, f32::max);
        piece.y = (staff_bottom + 25.0).max(lowest + NOTE_GAP + half);
    }

    let adjacent = |a: &Piece, b: &Piece| {
        !items[a.items.end.min(b.items.start)..b.items.start].iter().any(is_played)
    };
    for row in pieces.chunk_by_mut(adjacent) {
        let y = row.iter().map(|p| p.y).fold(0.0, f32::max);
        for piece in row {
            let from = out.len();
            match &piece.shape {
                Shape::Level(text) => out.push(DrawPrimitive::Text {
                    x: (piece.x1 + piece.x2) * 0.5,
                    y: y + BASELINE,
                    text: text.to_string(),
                    size: SMUF_EM * 0.9,
                    color: "ink".to_string(),
                    font: "smufl".to_string(),
                    align: "center".to_string(),
                }),
                Shape::Hairpin(shape) => shape.draw(out, y),
            }
            let part = if matches!(piece.shape, Shape::Level(_)) { Part::Mark } else { Part::Wedge };
            tags.add(part, piece.items.start, from..out.len());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditorCommand, EditorState};
    use crate::hairpins::HairpinKind;
    use crate::layout::build_layout;
    use crate::model::{BarlineType, ClefType, Duration, DurationBase, NoteEvent};
    use crate::selection::Extent;
    use crate::spacing::system_item_xs;
    use DynamicKey::{Forte, MezzoForte, MezzoPiano, Piano};

    fn note() -> StaffItem {
        StaffItem::Note(NoteEvent { duration: Duration::default(), ..Default::default() })
    }

    fn level(marking: DynamicMarking) -> StaffItem {
        StaffItem::Dynamic(marking)
    }

    #[test]
    fn the_same_key_steps_through_its_dynamics_and_removes_the_last() {
        for (key, steps) in [
            (Piano, vec![DynamicMarking::P, DynamicMarking::Pp, DynamicMarking::Ppp]),
            (Forte, vec![DynamicMarking::F, DynamicMarking::Ff, DynamicMarking::Fff]),
            (MezzoPiano, vec![DynamicMarking::Mp]),
            (MezzoForte, vec![DynamicMarking::Mf]),
        ] {
            let mut items = vec![note(), note()];
            let mut cursor = 1;
            for step in steps {
                assert_eq!(press(&mut items, &mut cursor, key), None);
                // The cursor stays on its note, which the dynamic is under.
                assert_eq!((&items, cursor), (&vec![note(), level(step), note()], 2));
            }
            assert!(press(&mut items, &mut cursor, key).is_some());
            assert_eq!((items, cursor), (vec![note(), note()], 1));
        }
    }

    #[test]
    fn another_key_replaces_the_dynamic_of_that_note() {
        let mut items = vec![note(), level(DynamicMarking::Ff), note()];
        press(&mut items, &mut 2, Piano);
        assert_eq!(items, [note(), level(DynamicMarking::P), note()]);
        // The note before it gets one of its own.
        press(&mut items, &mut 0, Forte);
        assert_eq!(items[..3], [level(DynamicMarking::F), note(), level(DynamicMarking::P)]);
        // One before the barline belongs to the bar before.
        let bar = StaffItem::Barline(BarlineType::Single);
        let mut items = vec![note(), level(DynamicMarking::F), bar.clone(), note()];
        press(&mut items, &mut 3, Piano);
        assert_eq!(items[1..], [level(DynamicMarking::F), bar, level(DynamicMarking::P), note()]);
    }

    /// Four quarter notes with the cursor on the third.
    fn on_third_note() -> (EditorState, usize) {
        let mut ed = EditorState::new();
        let first = ed.score.staves[0].items.len();
        for _ in 0..4 {
            ed.apply(EditorCommand::InsertNote);
        }
        ed.cursor.item_index = first + 2;
        (ed, first)
    }

    fn note_xs(ed: &EditorState) -> Vec<f32> {
        let xs = system_item_xs(&ed.score.staves, 0.0).remove(0);
        let items = ed.score.staves[0].items.iter().zip(xs);
        items.filter(|(i, _)| is_played(i)).map(|(i, x)| head_center(Some(i), x)).collect()
    }

    #[test]
    fn a_chosen_dynamic_replaces_the_one_there() {
        let mut items = vec![note(), note()];
        let mut cursor = 1;
        for marking in [DynamicMarking::Pp, DynamicMarking::Fff, DynamicMarking::Fff] {
            set(&mut items, &mut cursor, marking);
            assert_eq!(items, [note(), level(marking), note()]);
            assert_eq!(cursor, 2);
        }
    }

    #[test]
    fn a_dynamic_is_centered_under_its_note_and_moves_no_notes() {
        let (mut ed, _) = on_third_note();
        let before = note_xs(&ed);
        for key in [Piano, Forte, MezzoForte] {
            ed.apply(EditorCommand::PressDynamic { key });
            assert_eq!(note_xs(&ed), before);
        }
        let offset = crate::layout::first_item_x(&ed.score);
        let mf = build_layout(&ed).primitives.into_iter().find_map(|p| match p {
            DrawPrimitive::Text { x, text, .. } if text == "\u{E52D}" => Some(x),
            _ => None,
        });
        assert!((mf.unwrap() - offset - before[2]).abs() < 0.01);
    }

    #[test]
    fn neighbors_only_move_apart_when_their_dynamics_would_touch() {
        let items = |wedge: bool| {
            let short = StaffItem::Note(NoteEvent {
                duration: Duration { base: DurationBase::Sixteenth, ..Default::default() },
                ..Default::default()
            });
            let mut items = vec![level(DynamicMarking::Ppp), short.clone(), level(DynamicMarking::Fff), short];
            if wedge {
                items.insert(1, StaffItem::Dynamic(DynamicMarking::CrescendoStart));
            }
            items
        };
        for wedge in [false, true] {
            let mut ed = EditorState::new();
            ed.score.staves[0].items.extend(items(wedge));
            let xs = note_xs(&ed);
            let least = if wedge { LEAST_WIDTH + 11.0 } else { LEVEL_GAP };
            assert!(xs[1] - xs[0] >= (46.0 + 39.0) * 0.5 + least - 0.01);
        }
    }

    #[test]
    fn the_cursor_steps_over_a_dynamic_and_it_goes_with_its_note() {
        let (mut ed, first) = on_third_note();
        ed.apply(EditorCommand::PressDynamic { key: Piano });
        assert_eq!(ed.cursor.item_index, first + 3);
        ed.apply(EditorCommand::MoveLeft);
        assert_eq!(ed.cursor.item_index, first + 1);
        ed.apply(EditorCommand::MoveRight);
        assert_eq!(ed.cursor.item_index, first + 3);

        // A note entered before it doesn't take the dynamic over.
        ed.apply(EditorCommand::InsertNote);
        let p = level(DynamicMarking::P);
        assert_eq!(ed.score.staves[0].items[first + 3], p);
        ed.apply(EditorCommand::DeleteAt);
        assert_eq!(ed.score.staves[0].items[first..].len(), 4);
        assert!(!ed.score.staves[0].items.contains(&p));
        assert_eq!(ed.cursor.item_index, first + 3);
        ed.apply(EditorCommand::Undo);
        ed.apply(EditorCommand::MoveRight);
        ed.apply(EditorCommand::DeleteBefore);
        assert!(!ed.score.staves[0].items.contains(&p));
        assert_eq!(ed.cursor.item_index, first + 3);
    }

    #[test]
    fn the_first_note_of_a_bar_keeps_its_dynamic_when_one_is_entered_before_it() {
        let mut ed = EditorState::new();
        let first = ed.score.staves[0].items.len();
        ed.apply(EditorCommand::PressDynamic { key: Forte });
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::JumpStaffStart);
        ed.apply(EditorCommand::InsertNote);
        assert_eq!(ed.score.staves[0].items[first + 1], level(DynamicMarking::F));
        assert!(is_played(&ed.score.staves[0].items[first]));
    }

    #[test]
    fn with_a_selection_the_first_selected_note_gets_the_dynamic() {
        let (mut ed, first) = on_third_note();
        ed.apply(EditorCommand::Extend { to: Extent::Right });
        ed.apply(EditorCommand::PressDynamic { key: Piano });
        assert_eq!(ed.score.staves[0].items[first + 2], level(DynamicMarking::P));
        ed.apply(EditorCommand::PressDynamic { key: Piano });
        assert_eq!(ed.score.staves[0].items[first + 2], level(DynamicMarking::Pp));
    }

    #[test]
    fn a_dynamic_never_goes_before_the_first_clef() {
        let mut items = vec![StaffItem::Clef(ClefType::Treble), note()];
        let mut cursor = 0;
        press(&mut items, &mut cursor, Forte);
        assert_eq!((&items[1], cursor), (&level(DynamicMarking::F), 0));
    }

    /// Baselines of the dynamics and middles of the wedges, after entering `p`, a crescendo over
    /// two notes at `pos`, and `f` on a note in the middle of the staff.
    fn heights(pos: i32) -> (Vec<f32>, Vec<f32>) {
        let mut ed = EditorState::new();
        ed.apply(EditorCommand::PressDynamic { key: Piano });
        ed.apply(EditorCommand::ToggleHairpin { kind: HairpinKind::Crescendo });
        ed.cursor.pos = pos;
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::InsertNote);
        ed.cursor.pos = 0;
        ed.apply(EditorCommand::PressDynamic { key: Forte });
        ed.apply(EditorCommand::InsertNote);
        let (mut levels, mut wedges) = (Vec::new(), Vec::new());
        for p in build_layout(&ed).primitives {
            match p {
                DrawPrimitive::Text { y, text, .. } if text == "\u{E520}" || text == "\u{E522}" => {
                    levels.push(y)
                }
                DrawPrimitive::Line { x1, y1, x2, y2, .. } if x1 != x2 && y1 != y2 => wedges.push(y1),
                _ => {}
            }
        }
        (levels, wedges)
    }

    #[test]
    fn dynamics_are_level_with_their_wedge_and_clear_of_low_notes() {
        let (levels, wedges) = heights(2);
        assert_eq!((levels.len(), wedges.len()), (2, 2));
        let (low_levels, low_wedges) = heights(-9);
        assert!(low_levels[0] > levels[0] + 10.0);
        for (levels, wedges) in [(levels, wedges), (low_levels, low_wedges)] {
            assert_eq!(levels[0], levels[1]);
            assert!(wedges.iter().all(|y| (y + BASELINE - levels[0]).abs() < 0.01));
        }
    }

    #[test]
    fn entering_a_dynamic_is_one_undo_step() {
        let mut ed = EditorState::new();
        let before = ed.score.clone();
        ed.apply(EditorCommand::PressDynamic { key: Forte });
        assert!(ed.dirty && ed.score != before);
        ed.apply(EditorCommand::Undo);
        assert_eq!(ed.score, before);
    }
}
