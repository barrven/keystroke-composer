//! Free text above or below a staff: entering it, the room it needs, and drawing it.
//!
//! A text is an item before the note or rest it stands at, like a dynamic: it takes no place of
//! its own, the cursor steps over it, and it goes with that note.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::arrange::{Part, Tags};
use crate::dynamics::owner;
use crate::fermatas::ink_top;
use crate::hairpins::{is_played, note_bottom};
use crate::layout::{head_center, DrawPrimitive, NOTEHEAD_HALF_WIDTH};
use crate::lyrics;
use crate::model::StaffItem;
use crate::selection::opening_end;
use crate::spacing::item_advance;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedText")]
pub struct StaffText {
    pub text: String,
    pub below: bool,
}

/// Older `.ksc` files have only the words, which were always drawn below the staff.
#[derive(Deserialize)]
#[serde(untagged)]
enum SavedText {
    Words(String),
    Placed { text: String, below: bool },
}

impl From<SavedText> for StaffText {
    fn from(saved: SavedText) -> Self {
        match saved {
            SavedText::Words(text) => Self::below(text),
            SavedText::Placed { text, below } => Self { text, below },
        }
    }
}

impl StaffText {
    pub fn above(text: impl Into<String>) -> Self {
        Self { text: text.into(), below: false }
    }

    pub fn below(text: impl Into<String>) -> Self {
        Self { text: text.into(), below: true }
    }
}

pub(crate) fn is_text(item: &StaffItem) -> bool {
    matches!(item, StaffItem::Text(_))
}

fn side(item: &StaffItem) -> Option<bool> {
    match item {
        StaffItem::Text(text) => Some(text.below),
        _ => None,
    }
}

/// The note or rest that a text entered at the cursor stands at, or the end of the staff.
pub(crate) fn owner_at(items: &[StaffItem], cursor: usize) -> usize {
    let from = cursor.max(opening_end(items)).min(items.len());
    (from..items.len()).find(|&i| is_played(&items[i])).unwrap_or(items.len())
}

/// The text on one side of the note or rest at `owner`. The nearest one when it has several.
pub(crate) fn text_of(items: &[StaffItem], owner: usize, below: bool) -> Option<usize> {
    let stops = |i: &usize| is_played(&items[*i]) || matches!(items[*i], StaffItem::Barline(_));
    (0..owner).rev().take_while(|i| !stops(i)).find(|&i| side(&items[i]) == Some(below))
}

/// Changes the text at `index`, or removes it when `text` is empty. When there is none, puts it
/// before the note or rest there. Returns what to tell the user, if anything.
pub fn set(
    items: &mut Vec<StaffItem>,
    cursor: &mut usize,
    index: usize,
    text: &str,
    below: bool,
) -> Option<String> {
    // One line, whatever was pasted
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let exists = items.get(index).is_some_and(is_text);
    if index > items.len() || (text.is_empty() && !exists) {
        return None;
    }
    if text.is_empty() {
        items.remove(index);
        if *cursor > index {
            *cursor -= 1;
        }
        return Some("Text removed".into());
    }
    let item = StaffItem::Text(StaffText { text, below });
    if exists {
        items[index] = item;
    } else {
        items.insert(index, item);
        if *cursor >= index {
            *cursor += 1;
        }
    }
    None
}

pub(crate) const TEXT_SIZE: f32 = 18.0;
/// Height of the letters over the baseline, and depth below it.
const ASCENT: f32 = TEXT_SIZE * 0.75;
const DESCENT: f32 = TEXT_SIZE * 0.25;
/// Clear space between the staff, or what is drawn there, and a text.
const GAP: f32 = 8.0;
const GAP_BELOW: f32 = 6.0;
/// Least distance from the staff to the baseline of a text below it.
const FIRST_BELOW: f32 = 26.0;
/// What each further line of text takes.
const ROW_ABOVE: f32 = ASCENT + GAP;
const ROW_BELOW: f32 = ASCENT + DESCENT + GAP_BELOW;

/// Estimated on the generous side.
pub(crate) fn width(text: &str) -> f32 {
    lyrics::text_width(text) * TEXT_SIZE / lyrics::TEXT_SIZE
}

/// Height that the texts on one side of a staff take.
pub(crate) fn room(items: &[StaffItem], below: bool) -> f32 {
    let rows = rows(items, |item| match item {
        StaffItem::Text(text) if text.below == below && !text.text.trim().is_empty() => Some(width(&text.text)),
        _ => None,
    });
    rows as f32 * if below { ROW_BELOW } else { ROW_ABOVE }
}

/// Most lines that marks of these widths take on top of each other, because they would run into
/// each other side by side. Estimated from the least distance between their notes.
pub(crate) fn rows(items: &[StaffItem], width: impl Fn(&StaffItem) -> Option<f32>) -> usize {
    let mut x = 0.0;
    let mut placed: Vec<(f32, usize)> = Vec::new(); // right end and row
    let mut rows = 0;
    for item in items {
        if let Some(width) = width(item) {
            placed.retain(|(end, _)| *end >= x);
            let row = placed.iter().map(|(_, row)| *row).max().unwrap_or(0) + 1;
            placed.push((x + width, row));
            rows = rows.max(row);
        }
        x += item_advance(item);
    }
    rows
}

/// Left edge of the text at `index`, or of one to be put before the note there: the left edge of
/// the notehead.
pub(crate) fn left_edge(items: &[StaffItem], xs: &[f32], index: usize) -> f32 {
    let at = if items.get(index).is_some_and(is_text) { owner(items, index) } else { Some(index) };
    at.map_or(xs[index], |i| head_center(items.get(i), xs[i]) - NOTEHEAD_HALF_WIDTH)
}

/// Baseline of a text from `x1` to `x2`, clear of `drawn`, which is what has been drawn of its
/// staff so far.
pub(crate) fn baseline(
    drawn: &[DrawPrimitive],
    x1: f32,
    x2: f32,
    (staff_top, staff_bottom): (f32, f32),
    below: bool,
) -> f32 {
    if below {
        let lowest = drawn.iter().filter_map(|p| ink_bottom(p, x1, x2)).fold(0.0, f32::max);
        (staff_bottom + FIRST_BELOW).max(lowest + GAP_BELOW + ASCENT)
    } else {
        ink_top(drawn, x1, x2).unwrap_or(staff_top).min(staff_top) - GAP
    }
}

/// Lowest point between `x1` and `x2` of what a text below the staff stays clear of. Lyrics are not
/// part of it, because they go below the texts.
pub(crate) fn ink_bottom(primitive: &DrawPrimitive, x1: f32, x2: f32) -> Option<f32> {
    /// Half the width of the widest dynamic.
    const HALF_DYNAMIC: f32 = 23.0;
    let over = |from: f32, to: f32| from.min(to) <= x2 && from.max(to) >= x1;
    match primitive {
        DrawPrimitive::Text { x, y, text, font, .. }
            if font == "smufl" && matches!(text.chars().next(), Some('\u{E520}'..='\u{E54F}')) =>
        {
            over(x - HALF_DYNAMIC, x + HALF_DYNAMIC).then_some(y + 6.0)
        }
        // G clefs reach below the staff.
        DrawPrimitive::Text { x, y, text, size, font, .. }
            if font == "smufl" && matches!(text.chars().next(), Some('\u{E050}'..='\u{E05B}')) =>
        {
            over(*x, x + size * 0.7).then_some(y + size * 0.67)
        }
        DrawPrimitive::Text { x, y, text, size, font, align, .. } if font == "italic" && align == "left" => {
            over(*x, x + width(text)).then_some(y + size * 0.25)
        }
        // Wedges. The lines after words that are held are level.
        DrawPrimitive::Line { x1: a, x2: b, y1, y2, color, .. } if color != "staff" && y1 != y2 => {
            over(*a, *b).then_some(y1.max(*y2))
        }
        // Tuplet brackets
        DrawPrimitive::Line { x1: a, x2: b, y1, color, .. } if color == "muted" => over(*a, *b).then_some(*y1),
        _ => note_bottom(primitive, x1, x2),
    }
}

/// Where a text was drawn.
#[derive(Debug, Clone)]
pub(crate) struct DrawnText {
    pub staff: usize,
    pub index: usize,
    pub x: f32,
    pub y: f32,
}

/// Draws the texts in `range` clear of `out[drawn..]`, which is what has been drawn of this staff
/// so far. A text that would go past the end of the line at `right` begins earlier.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_texts(
    out: &mut Vec<DrawPrimitive>,
    drawn: usize,
    (staff, items): (usize, &[StaffItem]),
    range: Range<usize>,
    xs: &[f32],
    (left, right): (f32, f32),
    staff_ys: (f32, f32),
    tags: &mut Tags,
) -> Vec<DrawnText> {
    let mut texts = Vec::new();
    for index in range {
        let StaffItem::Text(StaffText { text, below }) = &items[index] else { continue };
        if text.trim().is_empty() {
            continue;
        }
        let x = left_edge(items, xs, index).min(right - width(text)).max(left);
        let y = baseline(&out[drawn..], x, x + width(text), staff_ys, *below);
        tags.add(Part::Mark, index, out.len()..out.len() + 1);
        out.push(DrawPrimitive::Text {
            x,
            y,
            text: text.clone(),
            size: TEXT_SIZE,
            color: "ink".to_string(),
            font: "italic".to_string(),
            align: "left".to_string(),
        });
        texts.push(DrawnText { staff, index, x, y });
    }
    texts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditorCommand, EditorState};
    use crate::layout::{build_layout, LayoutScene, Labeled, NameLabel};
    use crate::model::DynamicMarking;

    /// Types a text at the cursor, as the client does.
    fn type_text(ed: &mut EditorState, text: &str, below: bool) {
        let label = build_layout(ed).text_at_cursor[usize::from(below)].clone();
        let Labeled::Text { staff, index, .. } = label.what else { panic!("{label:?}") };
        ed.apply(EditorCommand::SetText { staff, index, text: text.into(), below });
    }

    fn texts(ed: &EditorState) -> Vec<(usize, &str, bool)> {
        let items = ed.score.staves[0].items.iter().enumerate();
        let text = |(i, item)| match item {
            &StaffItem::Text(StaffText { ref text, below }) => Some((i, text.as_str(), below)),
            _ => None,
        };
        items.filter_map(text).collect()
    }

    fn label<'a>(scene: &'a LayoutScene, text: &str) -> &'a NameLabel {
        scene.names.iter().find(|n| n.text == text).expect(text)
    }

    fn notes(count: usize) -> EditorState {
        let mut ed = EditorState::new();
        (0..count).for_each(|_| ed.apply(EditorCommand::InsertNote));
        ed
    }

    #[test]
    fn goes_with_the_note_after_the_cursor() {
        let mut ed = notes(2);
        ed.apply(EditorCommand::MoveLeft);
        type_text(&mut ed, " pizz.  now ", false);
        type_text(&mut ed, "a tempo", true);
        assert_eq!(texts(&ed), [(4, "pizz. now", false), (5, "a tempo", true)]);

        // Typing there again changes the one on that side.
        type_text(&mut ed, "arco", false);
        assert_eq!(texts(&ed), [(4, "arco", false), (5, "a tempo", true)]);

        // The cursor steps over them, and a note entered here goes before them.
        ed.apply(EditorCommand::InsertNote);
        assert_eq!(texts(&ed), [(5, "arco", false), (6, "a tempo", true)]);
        ed.apply(EditorCommand::MoveRight);
        assert_eq!(ed.cursor.item_index, ed.score.staves[0].items.len());

        // Deleting the note takes them along, and undo brings all back.
        ed.apply(EditorCommand::DeleteBefore);
        assert_eq!(texts(&ed), []);
        ed.apply(EditorCommand::Undo);
        assert_eq!(texts(&ed).len(), 2);
        type_text(&mut ed, "", false); // nothing at the end of the staff
        assert_eq!(texts(&ed).len(), 2);
        ed.apply(EditorCommand::MoveLeft);
        type_text(&mut ed, "", false);
        assert_eq!(texts(&ed), [(5, "a tempo", true)]);
        ed.apply(EditorCommand::Undo);
        assert_eq!(texts(&ed).len(), 2);
    }

    #[test]
    fn typed_before_its_note_it_belongs_to_the_next_one() {
        let mut ed = notes(0);
        type_text(&mut ed, "Solo", false);
        ed.apply(EditorCommand::InsertNote);
        assert!(matches!(ed.score.staves[0].items[3..], [StaffItem::Text(_), StaffItem::Note(_)]));
    }

    #[test]
    fn is_copied_with_its_note() {
        use crate::selection::Extent;
        let mut ed = notes(1);
        ed.apply(EditorCommand::MoveLeft);
        type_text(&mut ed, "dolce", true);
        ed.apply(EditorCommand::Extend { to: Extent::Right });
        ed.apply(EditorCommand::Copy);
        ed.apply(EditorCommand::ClearSelection);
        ed.apply(EditorCommand::JumpStaffEnd);
        ed.apply(EditorCommand::Paste);
        assert_eq!(texts(&ed), [(3, "dolce", true), (5, "dolce", true)]);
    }

    #[test]
    fn keeps_clear_of_the_staff_the_notes_and_other_texts() {
        let mut ed = notes(3);
        let before = build_layout(&ed);
        ed.apply(EditorCommand::JumpStaffStart);
        type_text(&mut ed, "a long text over several notes", false);
        type_text(&mut ed, "below the staff", true);
        ed.apply(EditorCommand::SetDynamic { marking: DynamicMarking::F });
        ed.apply(EditorCommand::MoveRight);
        type_text(&mut ed, "another one", false);
        let scene = build_layout(&ed);

        let staff_tops: Vec<f32> = (scene.primitives.iter())
            .filter_map(|p| match p {
                DrawPrimitive::Line { y1, color, .. } if color == "staff" => Some(*y1),
                _ => None,
            })
            .collect();
        let (top, bottom, next) = (staff_tops[0], staff_tops[4], staff_tops[5]);
        let first = label(&scene, "a long text over several notes");
        let second = label(&scene, "another one");
        assert!(first.y < top && second.y < first.y - ASCENT, "{} {}", first.y, second.y);
        let under = label(&scene, "below the staff");
        assert!(under.y - ASCENT > bottom + 20.0, "clear of the dynamic: {}", under.y);
        assert!(under.y < next - 40.0);

        // The notes stay where they are.
        let heads = |scene: &LayoutScene| -> Vec<f32> {
            let head = |p: &DrawPrimitive| match p {
                DrawPrimitive::NoteStem { notehead_x, .. } => Some(*notehead_x),
                _ => None,
            };
            scene.primitives.iter().filter_map(head).collect()
        };
        assert_eq!(heads(&before), heads(&scene));
    }

    #[test]
    fn the_page_is_wide_enough_for_a_long_text() {
        let mut ed = notes(1);
        ed.view_width = 300.0;
        let long = "word ".repeat(60);
        type_text(&mut ed, &long, false);
        let scene = build_layout(&ed);
        let label = label(&scene, long.trim());
        assert!(label.x + width(&label.text) <= scene.width);
    }

    #[test]
    fn opens_texts_from_older_files() {
        let old = r#"{"kind":"Text","data":"dolce"}"#;
        assert_eq!(serde_json::from_str::<StaffItem>(old).unwrap(), StaffItem::Text(StaffText::below("dolce")));
        let new = StaffItem::Text(StaffText::above("dolce"));
        let saved = serde_json::to_string(&new).unwrap();
        assert_eq!(serde_json::from_str::<StaffItem>(&saved).unwrap(), new);
    }
}
