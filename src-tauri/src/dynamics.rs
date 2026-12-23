//! `ppp` to `fff`: entering them, and drawing them level with the wedges next to them.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::hairpins::{is_level, is_played, layout_hairpins, note_bottom, HairpinShape, NOTE_GAP};
use crate::layout::{DrawPrimitive, SMUF_EM};
use crate::model::{DynamicMarking, StaffItem};
use crate::selection::music_start;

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

/// Puts a dynamic at the cursor, or changes or removes the one that is there. Returns what to
/// tell the user, if anything.
pub fn press(items: &mut Vec<StaffItem>, cursor: &mut usize, key: DynamicKey) -> Option<String> {
    let markings = key.markings();
    let at = (*cursor).clamp(music_start(items).min(items.len()), items.len());
    let Some(index) = level_at(items, at) else {
        items.insert(at, StaffItem::Dynamic(markings[0]));
        *cursor = at + 1;
        return None;
    };
    let current = markings.iter().position(|m| items[index] == StaffItem::Dynamic(*m));
    match current.map_or(Some(&markings[0]), |i| markings.get(i + 1)) {
        Some(next) => {
            items[index] = StaffItem::Dynamic(*next);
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

/// The dynamic between the notes, rests or barlines around `at`.
fn level_at(items: &[StaffItem], at: usize) -> Option<usize> {
    let stops = |i: &usize| is_played(&items[*i]) || matches!(items[*i], StaffItem::Barline(_));
    let before = (0..at).rev().take_while(|i| !stops(i)).find(|&i| is_level(&items[i]));
    before.or_else(|| (at..items.len()).take_while(|i| !stops(i)).find(|&i| is_level(&items[i])))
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

pub(crate) fn dynamic_width(marking: DynamicMarking) -> f32 {
    glyph(marking).map_or(0.0, |(_, width)| width)
}

/// From the middle of a line of dynamics and wedges to the baseline of the letters.
const BASELINE: f32 = 3.0;
/// Half the height of the letters.
const HALF_HEIGHT: f32 = 9.0;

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
) {
    let mut pieces: Vec<Piece> = layout_hairpins(items, &range, xs)
        .into_iter()
        .map(|(items, shape)| Piece { items, x1: shape.x1, x2: shape.x2, y: 0.0, shape: Shape::Hairpin(shape) })
        .collect();
    for i in range {
        let StaffItem::Dynamic(marking) = items[i] else { continue };
        if let Some((text, width)) = glyph(marking) {
            pieces.push(Piece { items: i..i + 1, x1: xs[i], x2: xs[i] + width, y: 0.0, shape: Shape::Level(text) });
        }
    }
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditorCommand, EditorState};
    use crate::hairpins::HairpinKind;
    use crate::layout::build_layout;
    use crate::model::{BarlineType, ClefType, Duration, NoteEvent};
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
                // The cursor stays on its note.
                assert_eq!((&items, cursor), (&vec![note(), level(step), note()], 2));
            }
            assert!(press(&mut items, &mut cursor, key).is_some());
            assert_eq!((items, cursor), (vec![note(), note()], 1));
        }
    }

    #[test]
    fn another_key_replaces_the_dynamic_wherever_the_cursor_is_at_it() {
        for mut cursor in [1, 2] {
            let mut items = vec![note(), level(DynamicMarking::Ff), note()];
            press(&mut items, &mut cursor, Piano);
            assert_eq!(items, [note(), level(DynamicMarking::P), note()]);
        }
        // One before the barline belongs to the bar before.
        let bar = StaffItem::Barline(BarlineType::Single);
        let mut items = vec![note(), level(DynamicMarking::F), bar.clone(), note()];
        press(&mut items, &mut 3, Piano);
        assert_eq!(items[1..], [level(DynamicMarking::F), bar, level(DynamicMarking::P), note()]);
    }

    #[test]
    fn a_dynamic_never_goes_before_the_first_clef() {
        let mut items = vec![StaffItem::Clef(ClefType::Treble), note()];
        let mut cursor = 0;
        press(&mut items, &mut cursor, Forte);
        assert_eq!(items[1], level(DynamicMarking::F));
        assert_eq!(cursor, 2);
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
        assert!(low_levels[0] > levels[0] + 20.0);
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
