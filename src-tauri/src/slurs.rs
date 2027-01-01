//! Slurs: which notes one covers, and drawing it as a single curve.
//!
//! `NoteEvent::slur` says that a note is slurred to the next. Notes flagged one after the other
//! are under one slur, which ends on the first note without the flag.

use std::collections::HashMap;
use std::ops::Range;

use crate::arrange::{Part, Tags};
use crate::fermatas::ink_top;
use crate::hairpins::note_bottom;
use crate::layout::{DrawPrimitive, STEP_Y};
use crate::model::StaffItem;
use crate::voices::Placement;

/// Between the ink of a note and the slur.
const GAP: f32 = 5.0;
/// Width of a slur that has no note to end on yet.
const OPEN_WIDTH: f32 = 32.0;

/// Whether an item is slurred to the next note.
pub fn is_slurred(item: &StaffItem) -> bool {
    item.notes().iter().any(|n| n.slur)
}

/// The notes under each slur, as item indices, and whether it has a note to end on.
fn slurs(items: &[StaffItem]) -> Vec<(Vec<usize>, bool)> {
    let mut out = Vec::new();
    let mut current = Vec::new();
    for (i, item) in items.iter().enumerate().filter(|(_, item)| !item.notes().is_empty()) {
        if is_slurred(item) {
            current.push(i);
        } else if !current.is_empty() {
            current.push(i);
            out.push((std::mem::take(&mut current), true));
        }
    }
    if !current.is_empty() {
        out.push((current, false));
    }
    out
}

/// The space a note takes up as drawn, without signs and dots beside it.
pub(crate) struct NoteInk {
    x: f32,
    top: f32,
    bottom: f32,
}

impl NoteInk {
    /// `x` is the center of the notehead.
    pub(crate) fn of(drawn: &[DrawPrimitive], x: f32) -> Self {
        Self {
            x,
            top: ink_top(drawn, x - 3.0, x + 3.0).unwrap_or(0.0),
            bottom: drawn.iter().filter_map(|p| note_bottom(p, x, x)).fold(0.0, f32::max),
        }
    }
}

/// Draws the slurs over the notes in `range`. One that goes on beyond it runs to that edge.
pub(crate) fn draw_slurs(
    out: &mut Vec<DrawPrimitive>,
    items: &[StaffItem],
    range: Range<usize>,
    inks: &HashMap<usize, NoteInk>,
    placements: &[Placement],
    (left, right): (f32, f32),
    tags: &mut Tags,
) {
    for (notes, closed) in slurs(items) {
        let here: Vec<&NoteInk> = notes.iter().filter_map(|i| inks.get(i)).collect();
        let (Some(first), Some(last)) = (here.first(), here.last()) else { continue };
        let above = goes_above(items, &notes, placements);
        // Upwards is less in canvas coordinates.
        let dir = if above { -1.0 } else { 1.0 };
        let clear = |ink: &NoteInk| if above { ink.top - GAP } else { ink.bottom + GAP };

        let x1 = if notes[0] < range.start { (first.x - 28.0).max(left) } else { first.x };
        let x2 = match notes[notes.len() - 1] {
            end if end >= range.end => right.max(last.x + 12.0),
            _ if closed => last.x,
            _ => last.x + OPEN_WIDTH,
        };
        let (mut y1, mut y2) = (clear(first), clear(last));
        let width = (x2 - x1).max(1.0);

        // The curve reaches half as far out as its control point. It bends more to clear the
        // notes in the middle, and moves outwards when that would make it too round.
        let base = (10.0 + width * 0.08).min(32.0);
        let limit = base.max((width * 0.3).min(60.0));
        let inner = || {
            here.iter().filter(|ink| ink.x > x1 + 1.0 && ink.x < x2 - 1.0).map(|ink| {
                let t = (ink.x - x1) / width;
                let short_by = (clear(ink) - (y1 + (y2 - y1) * t)) * dir;
                (short_by, 2.0 * t * (1.0 - t))
            })
        };
        let bend = inner().map(|(short, share)| short / share).fold(base, f32::max).min(limit);
        let lift = inner().map(|(short, share)| short - bend * share).fold(0.0, f32::max);
        y1 += dir * lift;
        y2 += dir * lift;
        let start = notes.iter().copied().find(|i| inks.contains_key(i)).unwrap_or(notes[0]);
        tags.add(Part::Slur, start, out.len()..out.len() + 1);
        out.push(DrawPrimitive::ArcCurve {
            x1,
            y1,
            cx: (x1 + x2) * 0.5,
            cy: (y1 + y2) * 0.5 + dir * bend,
            x2,
            y2,
            color: "ink".to_string(),
            width: 1.5,
        });
    }
}

/// Slurs go opposite the stems, and above when these differ. With several voices on the staff
/// they stay on the side of their own voice.
fn goes_above(items: &[StaffItem], notes: &[usize], placements: &[Placement]) -> bool {
    let shared = notes.iter().filter(|&&i| placements[i].shared);
    if let Some(up) = shared.filter_map(|&i| placements[i].stem_up).next() {
        return up;
    }
    let stem_down = |i: &&usize| {
        if let (Some(up), false) = (placements[**i].stem_up, items[**i].is_grace()) {
            return !up;
        }
        let positions = || items[**i].notes().iter().map(|n| n.pos);
        !items[**i].is_grace() && positions().min().unwrap_or(0) + positions().max().unwrap_or(0) >= 0
    };
    notes.iter().any(|i| stem_down(&i))
}

/// Further distance that slurs need from the highest or lowest note of a staff.
pub(crate) const ROOM: f32 = 3.0 * STEP_Y;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditorCommand, EditorState};
    use crate::layout::build_layout;
    use crate::model::{BarlineType, DynamicMarking, NoteEvent, Score};
    use crate::pagination::{print_pages, PrintOptions};

    fn note(pos: i32, slur: bool) -> StaffItem {
        StaffItem::Note(NoteEvent { pos, slur, ..NoteEvent::default() })
    }

    fn score(items: Vec<StaffItem>) -> Score {
        let mut score = Score::new_starter();
        score.staves[0].items.extend(items);
        score
    }

    /// Start, control point and end of each curve.
    fn arcs(primitives: &[DrawPrimitive]) -> Vec<[(f32, f32); 3]> {
        let arc = |p: &DrawPrimitive| match *p {
            DrawPrimitive::ArcCurve { x1, y1, cx, cy, x2, y2, .. } => Some([(x1, y1), (cx, cy), (x2, y2)]),
            _ => None,
        };
        primitives.iter().filter_map(arc).collect()
    }

    fn drawn(items: Vec<StaffItem>) -> (Vec<[(f32, f32); 3]>, Vec<DrawPrimitive>) {
        let mut ed = EditorState::new();
        ed.load_score(score(items), None);
        ed.apply(EditorCommand::JumpStaffEnd);
        let primitives = build_layout(&ed).primitives;
        (arcs(&primitives), primitives)
    }

    fn head_xs(primitives: &[DrawPrimitive]) -> Vec<f32> {
        let head = |p: &DrawPrimitive| match p {
            DrawPrimitive::Text { x, text, color, .. } if text == "\u{E0A4}" && color == "ink" => Some(x + 7.5),
            _ => None,
        };
        primitives.iter().filter_map(head).collect()
    }

    #[test]
    fn one_curve_covers_all_notes_of_a_slur() {
        let bar = StaffItem::Barline(BarlineType::Single);
        let (arcs, all) = drawn(vec![note(0, true), note(1, true), bar, note(2, true), note(1, false), note(0, true), note(0, false)]);
        let xs = head_xs(&all);
        let ends: Vec<_> = arcs.iter().map(|a| (a[0].0, a[2].0)).collect();
        assert_eq!(ends, [(xs[0], xs[3]), (xs[4], xs[5])]);
    }

    #[test]
    fn curves_go_opposite_the_stems_and_clear_the_notes_between() {
        for (outer, inner) in [(1, 9), (-2, -9), (1, -5), (0, 0)] {
            let items = vec![note(outer, true), note(inner, true), note(outer, true), note(outer, false)];
            let (arcs, all) = drawn(items);
            let [from, control, to] = arcs[0];
            let above = control.1 < from.1.min(to.1);
            assert_eq!(above, outer >= 0);
            let x = head_xs(&all)[1];
            let t = (x - from.0) / (to.0 - from.0);
            let y = (1.0 - t) * (1.0 - t) * from.1 + 2.0 * t * (1.0 - t) * control.1 + t * t * to.1;
            let head = all.iter().find_map(|p| match p {
                DrawPrimitive::Text { x: left, y, text, .. } if text == "\u{E0A4}" && left + 7.5 == x => Some(*y),
                _ => None,
            });
            let distance = if above { head.unwrap() - y } else { y - head.unwrap() };
            assert!(distance > STEP_Y, "{outer} {inner}: {distance}");
        }
    }

    #[test]
    fn dynamics_stay_below_a_slur() {
        let items = |slur| vec![note(-9, slur), StaffItem::Dynamic(DynamicMarking::P), note(-9, slur), note(-9, false)];
        let level = |slur| {
            let found = drawn(items(slur)).1.into_iter().find_map(|p| match p {
                DrawPrimitive::Text { y, size, .. } if size == crate::layout::SMUF_EM * 0.9 => Some(y),
                _ => None,
            });
            found.unwrap()
        };
        assert!(level(true) > level(false));
    }

    #[test]
    fn a_slur_continues_on_the_next_line() {
        let mut items = Vec::new();
        for bar in 0..40 {
            items.extend((0..4).map(|beat| note(0, bar < 39 || beat < 3)));
            items.push(StaffItem::Barline(BarlineType::Single));
        }
        let options: PrintOptions =
            serde_json::from_str(r#"{"paper":"Letter","staff_mm":7.0,"staves":[]}"#).unwrap();
        let (layout, _) = print_pages(&score(items), "", &options).unwrap();
        let blocks = layout.pages.iter().flat_map(|p| &p.blocks).filter(|b| b.scale != 1.0);
        let counts: Vec<_> = blocks.map(|b| arcs(&b.primitives).len()).collect();
        assert!(counts.len() > 1 && counts.iter().all(|&c| c == 1), "{counts:?}");
    }
}
