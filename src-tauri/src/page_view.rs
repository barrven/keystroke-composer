//! Where the music is on the editor's page: on one long line, or on pages as they are printed.
//!
//! Both are lines of music with the same coordinates (`MusicLine`). Code that turns a place on the
//! page into an item of the score, or the other way around, goes through `PageMap`, so that it
//! works in both views.

use std::ops::Range;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use crate::arrange::Movable;
use crate::editor::EditorState;
use crate::hairpins::{is_played, item_before, skip_marks};
use crate::layout::{
    draw_overlay, first_item_x, first_staff_top, CursorBox, DrawPrimitive, DrawnLine, Labeled, LayoutScene,
    NameLabel, Overlay, PageBox, STAFF_LINE_SPACING,
};
use crate::lyrics::StaffRows;
use crate::model::{Score, StaffItem};
use crate::pagination::{
    page_out, printed_title, PageOptions, Pages, PaperSize, STAFF_HEIGHTS,
};
use crate::spacing::system_item_xs;

/// Paper and staff size of the page view, which are those of the print panel.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PageSetup {
    pub paper: PaperSize,
    /// Height of a staff in millimeters.
    pub staff_mm: f32,
}

/// Points between two pages on the screen.
const PAGE_GAP: f32 = 18.0;
/// At this size of the page, paper is as large on the screen as it is in reality.
const PIXELS_PER_POINT: f32 = 96.0 / 72.0;

/// One line of music, with all its staves.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MusicLine {
    /// Where the line's own coordinates begin on the page, and their scale.
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    /// Top line of the first staff, in the line's own coordinates like all that follows.
    pub top_y: f32,
    /// Items of each staff that are on this line.
    pub ranges: Vec<Range<usize>>,
    /// X of every item of each staff plus the trailing slot. Those of other lines are at the ends.
    pub xs: Vec<Vec<f32>>,
    /// Ends of the staff lines.
    pub left: f32,
    pub right: f32,
    /// Highest and lowest point of what is drawn.
    pub ink: (f32, f32),
}

impl MusicLine {
    pub fn on_page(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.scale, self.y + y * self.scale)
    }

    fn from_page(&self, x: f32, y: f32) -> (f32, f32) {
        ((x - self.x) / self.scale, (y - self.y) / self.scale)
    }

    /// Whether the score goes on after this line on a staff with these items.
    pub fn goes_on(&self, staff: usize, items: &[StaffItem]) -> bool {
        self.ranges[staff].end < items.len()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PageMap {
    pub rows: StaffRows,
    pub lines: Vec<MusicLine>,
}

impl PageMap {
    /// The whole score on one line.
    pub fn strip(score: &Score) -> Self {
        let line = MusicLine {
            x: 0.0,
            y: 0.0,
            scale: 1.0,
            top_y: first_staff_top(score),
            ranges: score.staves.iter().map(|s| 0..s.items.len()).collect(),
            xs: system_item_xs(&score.staves, first_item_x(score)),
            left: score.metadata.margin_left,
            right: f32::MAX,
            ink: (f32::MIN, f32::MAX),
        };
        Self { rows: StaffRows::new(&score.staves), lines: vec![line] }
    }

    /// The line an item is on. The end of a staff is where more music would go.
    pub fn line_of(&self, staff: usize, index: usize) -> usize {
        let end = self.lines[0].xs[staff].len() - 1;
        let starts = |test: &dyn Fn(usize) -> bool| self.lines.iter().position(|l| test(l.ranges[staff].start));
        match index >= end {
            true => starts(&|start| start >= end),
            false => starts(&|start| start > index).map(|next| next - 1),
        }
        .unwrap_or(self.lines.len() - 1)
    }

    /// The line that shows the cursor. Right after a note that ends a line, it stays there.
    pub fn line_of_cursor(&self, items: &[StaffItem], staff: usize, index: usize, on_sign: bool) -> usize {
        let index = skip_marks(items, index);
        let line = self.line_of(staff, index);
        let after_note = || item_before(items, index).is_some_and(|i| is_played(&items[i]));
        let ends_line = line > 0 && !on_sign && index == self.lines[line].ranges[staff].start && after_note();
        line - usize::from(ends_line)
    }

    /// The line nearest to a point on the page, and the point in the line's own coordinates.
    pub fn at(&self, x: f32, y: f32) -> (&MusicLine, f32, f32) {
        let distance = |line: &MusicLine| {
            let (_, top) = line.on_page(0.0, line.ink.0);
            let (_, bottom) = line.on_page(0.0, line.ink.1);
            (top - y).max(y - bottom).max(0.0)
        };
        let nearest = self.lines.iter().min_by(|a, b| distance(a).total_cmp(&distance(b)));
        let line = nearest.expect("a page has a line");
        let (x, y) = line.from_page(x, y);
        (line, x, y)
    }
}

/// The score on pages, and where everything is on them.
#[derive(Debug)]
pub(crate) struct PagedScore {
    pages: Pages,
    map: Arc<PageMap>,
}

#[derive(Debug, PartialEq)]
struct CacheKey {
    score: Score,
    title: String,
    setup: PageSetup,
    bar_number_interval: u16,
    /// The staff whose filler rests show.
    staff: usize,
}

/// The pages as they were laid out last. Moving the cursor doesn't change them.
#[derive(Debug, Clone, Default)]
pub(crate) struct PageCache(Arc<Mutex<Option<(CacheKey, Arc<PagedScore>)>>>);

fn paged(editor: &EditorState, setup: PageSetup) -> Arc<PagedScore> {
    let title = printed_title(&editor.score, editor.file_path.as_deref());
    let fillers = crate::voices::group(&editor.score.staves, editor.cursor.staff_index);
    let key_matches = |key: &CacheKey| {
        key.setup == setup
            && key.bar_number_interval == editor.bar_number_interval
            // Without voices there is nothing that only shows on the staff with the cursor.
            && (key.staff == editor.cursor.staff_index || fillers.len() == 1 && !shows_fillers(&key.score, key.staff))
            && key.title == title
            && key.score == editor.score
    };
    let mut cache = editor.page_cache.0.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, paged)) = cache.as_ref().filter(|(key, _)| key_matches(key)) {
        return paged.clone();
    }
    let staff_mm = setup.staff_mm.clamp(*STAFF_HEIGHTS.start(), *STAFF_HEIGHTS.end());
    let options = PageOptions {
        paper: setup.paper,
        staff_mm,
        bar_number_interval: editor.bar_number_interval,
        fillers_of: Some(editor.cursor.staff_index),
    };
    let pages = page_out(&editor.score, &title, None, &options);
    let map = Arc::new(map_of(&pages, &editor.score));
    let paged = Arc::new(PagedScore { pages, map });
    let key = CacheKey {
        score: editor.score.clone(),
        title,
        setup,
        bar_number_interval: editor.bar_number_interval,
        staff: editor.cursor.staff_index,
    };
    *cache = Some((key, paged.clone()));
    paged
}

fn shows_fillers(score: &Score, staff: usize) -> bool {
    crate::voices::group(&score.staves, staff).len() > 1
}

/// Top of a page on the screen, in layout units.
fn page_top(pages: &Pages, page: usize) -> f32 {
    page as f32 * (pages.height + PAGE_GAP) / pages.scale
}

fn map_of(pages: &Pages, score: &Score) -> PageMap {
    let mut lines = Vec::new();
    for (number, page) in pages.pages.iter().enumerate() {
        for placed in &page.systems {
            let music = &placed.system.music;
            lines.push(MusicLine {
                x: placed.x / pages.scale,
                y: page_top(pages, number) + placed.y / pages.scale,
                scale: placed.scale / pages.scale,
                top_y: 0.0,
                ranges: music.ranges.clone(),
                xs: music.xs.clone(),
                left: 0.0,
                right: music.right,
                ink: placed.system.ink,
            });
        }
    }
    PageMap { rows: StaffRows::on_paper(&score.staves), lines }
}

impl EditorState {
    /// Where everything is on the page as it is shown now.
    pub(crate) fn page_map(&self) -> Arc<PageMap> {
        match self.page_view {
            Some(setup) => paged(self, setup).map.clone(),
            None => Arc::new(PageMap::strip(&self.score)),
        }
    }
}

/// A primitive moved by `by`.
pub(crate) fn shifted(primitive: &DrawPrimitive, by: (f32, f32)) -> DrawPrimitive {
    placed(primitive, by, 1.0)
}

/// A primitive of something that has its own origin and scale, where it is on the page.
fn placed(primitive: &DrawPrimitive, (dx, dy): (f32, f32), k: f32) -> DrawPrimitive {
    use DrawPrimitive::*;
    let mut out = primitive.clone();
    let x = |v: &mut f32| *v = dx + *v * k;
    let y = |v: &mut f32| *v = dy + *v * k;
    let size = |v: &mut f32| *v *= k;
    match &mut out {
        Line { x1, y1, x2, y2, width, .. } => {
            [x1, x2].into_iter().for_each(x);
            [y1, y2].into_iter().for_each(y);
            size(width);
        }
        Rect { x: left, y: top, w, h, radius, .. } => {
            x(left);
            y(top);
            [w, h, radius].into_iter().for_each(size);
        }
        Ellipse { cx, cy, rx, ry, stroke_width, .. } => {
            x(cx);
            y(cy);
            [rx, ry, stroke_width].into_iter().for_each(size);
        }
        ArcCurve { x1, y1, cx, cy, x2, y2, width, .. } => {
            [x1, cx, x2].into_iter().for_each(x);
            [y1, cy, y2].into_iter().for_each(y);
            size(width);
        }
        Text { x: left, y: baseline, size: height, .. } => {
            x(left);
            y(baseline);
            size(height);
        }
        NoteStem { notehead_x, y_start, y_end, scale, .. } => {
            x(notehead_x);
            [y_start, y_end].into_iter().for_each(y);
            size(scale);
        }
        Brace { x: left, top, bottom, width, .. } => {
            x(left);
            [top, bottom].into_iter().for_each(y);
            size(width);
        }
        Beam { x1, y1, x2, y2, thickness, scale, .. } => {
            [x1, x2].into_iter().for_each(x);
            [y1, y2].into_iter().for_each(y);
            [thickness, scale].into_iter().for_each(size);
        }
    }
    out
}

impl MusicLine {
    fn place_all<'a>(&'a self, primitives: &'a [DrawPrimitive]) -> impl Iterator<Item = DrawPrimitive> + 'a {
        primitives.iter().map(|p| placed(p, (self.x, self.y), self.scale))
    }

    fn place_cursor(&self, mut cursor: CursorBox) -> CursorBox {
        (cursor.x, cursor.y) = self.on_page(cursor.x, cursor.y);
        cursor.height *= self.scale;
        cursor
    }

    fn place_movable(&self, movable: &Movable) -> Movable {
        let (x, y) = self.on_page(movable.x, movable.y);
        let scale = movable.scale * self.scale;
        Movable { x, y, w: movable.w * self.scale, h: movable.h * self.scale, scale, ..movable.clone() }
    }

    fn place_label(&self, mut label: NameLabel) -> NameLabel {
        (label.x, label.y) = self.on_page(label.x, label.y);
        label.size *= self.scale;
        if let Labeled::Text { above_y, below_y, .. } = &mut label.what {
            for y in [above_y, below_y] {
                *y = self.on_page(0.0, *y).1;
            }
        }
        label
    }
}

/// The editor's page in page view. It has the coordinates of the music, like the other view; the
/// client shows them smaller by `LayoutScene::scale`.
pub(crate) fn draw(editor: &EditorState, setup: PageSetup) -> LayoutScene {
    let score = &editor.score;
    let paged = paged(editor, setup);
    let PagedScore { pages, map } = &*paged;
    let units = 1.0 / pages.scale;
    let boxes: Vec<PageBox> = (0..pages.pages.len())
        .map(|i| PageBox { x: 0.0, y: page_top(pages, i), width: pages.width * units, height: pages.height * units })
        .collect();

    let mut primitives = Vec::new();
    let title = NameLabel {
        what: Labeled::Title,
        text: score.metadata.title.clone(),
        drawn: pages.title.text.clone(),
        x: pages.title.x * units,
        y: pages.title.y * units,
        size: pages.title.size * units,
        font: "title".to_string(),
        align: "center".to_string(),
    };
    let mut scene = LayoutScene {
        width: pages.width * units,
        height: boxes.last().map_or(0.0, |b| b.y + b.height),
        scale: pages.scale * PIXELS_PER_POINT,
        pages: boxes,
        staff_space: STAFF_LINE_SPACING,
        primitives: Vec::new(),
        bar_warnings: Vec::new(),
        lyric_field: None,
        cursor: Default::default(),
        caret: None,
        names: vec![title],
        text_at_cursor: Vec::new(),
        rehearsal_at_cursor: None,
        movables: Vec::new(),
    };


    if editor.arranging {
        let place = |v: f32| v * units;
        scene.movables.extend(pages.headings.iter().map(|m| {
            Movable { x: place(m.x), y: place(m.y), w: place(m.w), h: place(m.h), ..m.clone() }
        }));
    }
    let mut number = 0;
    for (i, page) in pages.pages.iter().enumerate() {
        primitives.extend(page.texts.iter().map(|p| placed(p, (0.0, page_top(pages, i)), units)));
        for placed in &page.systems {
            let system = &placed.system;
            let line = &map.lines[number];
            let music = &system.music;
            let drawn = DrawnLine {
                map,
                number,
                ink: music.staff_ink.iter().map(Vec::as_slice).collect(),
                texts: &music.texts,
                rehearsals: &music.rehearsals,
            };
            let overlay = draw_overlay(editor, &drawn);
            if editor.arranging {
                // Only the paper, without the cursor and the selection
                primitives.extend(line.place_all(&system.primitives));
                let movables = system.movables.iter().chain([&placed.handle]);
                scene.movables.extend(movables.map(|m| line.place_movable(m)));
                scene.cursor = overlay.cursor.map_or(scene.cursor, |c| line.place_cursor(c));
                number += 1;
                continue;
            }
            primitives.extend(line.place_all(&overlay.behind));
            primitives.extend(line.place_all(&system.primitives));
            primitives.extend(line.place_all(&overlay.on_top));
            scene.bar_warnings.extend(line.place_all(&overlay.bar_warnings));
            let labels = system.names.iter().cloned().chain(overlay.texts.clone()).chain(overlay.rehearsals.clone());
            scene.names.extend(labels.map(|label| line.place_label(label)));
            take_cursor(&mut scene, overlay, line);
            number += 1;
        }
    }
    scene.primitives = primitives;
    scene
}

/// Takes over what a line has of the cursor, if the cursor is on it.
fn take_cursor(scene: &mut LayoutScene, overlay: Overlay, line: &MusicLine) {
    if let Some(mut field) = overlay.lyric_field {
        (field.x, field.y) = line.on_page(field.x, field.y);
        scene.lyric_field = Some(field);
    }
    if let Some(cursor) = overlay.cursor {
        scene.cursor = line.place_cursor(cursor);
    }
    if let Some(mut caret) = overlay.caret {
        (caret.x, caret.y) = line.on_page(caret.x, caret.y);
        caret.height *= line.scale;
        scene.caret = Some(caret);
    }
    scene.text_at_cursor.extend(overlay.text_at_cursor.into_iter().map(|l| line.place_label(l)));
    if let Some(label) = overlay.rehearsal_at_cursor {
        scene.rehearsal_at_cursor = Some(line.place_label(label));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arrange::{Element, ElementMove, Offset, Part};
    use crate::editor::EditorCommand;
    use crate::layout::{build_layout, head_center, overlaps::random_score};
    use crate::model::{BarlineType, DurationBase, TempoMark};
    use crate::pagination::{print_pages, PrintOptions};

    const SETUP: PageSetup = PageSetup { paper: PaperSize::Letter, staff_mm: 7.0 };

    fn run(ed: &mut EditorState, commands: &[EditorCommand]) {
        commands.iter().for_each(|c| ed.apply(c.clone()));
    }

    /// Two staves with quarter notes, several pages long.
    fn long_score(bars: usize) -> EditorState {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        run(&mut ed, &[InsertNote, InsertNote, InsertNote, InsertNote, InsertBarline]);
        for staff in &mut ed.score.staves {
            staff.items.truncate(3);
        }
        let bar = ed_bar();
        for staff in &mut ed.score.staves {
            (0..bars).for_each(|_| staff.items.extend(bar.clone()));
        }
        run(&mut ed, &[JumpStaffStart]);
        ed.page_view = Some(SETUP);
        ed
    }

    fn ed_bar() -> Vec<StaffItem> {
        let mut ed = EditorState::new();
        let start = ed.score.staves[0].items.len();
        run(&mut ed, &vec![EditorCommand::InsertNote; 4]);
        run(&mut ed, &[EditorCommand::InsertBarline]);
        ed.score.staves[0].items[start..].to_vec()
    }

    fn cursor(ed: &EditorState) -> (usize, usize) {
        (ed.cursor.staff_index, ed.cursor.item_index)
    }

    fn selected(ed: &EditorState) -> Vec<(usize, Range<usize>)> {
        ed.selection.as_ref().unwrap().ranges().collect()
    }

    /// Where an item of the score is on the page, on the middle line of its staff.
    fn center(ed: &EditorState, staff: usize, index: usize) -> (i32, i32) {
        let map = ed.page_map();
        let line = &map.lines[map.line_of(staff, index)];
        let x = head_center(ed.score.staves[staff].items.get(index), line.xs[staff][index]);
        let (x, y) = line.on_page(x, line.top_y + map.rows.tops[staff] + 2.0 * STAFF_LINE_SPACING);
        (x.round() as i32, y.round() as i32)
    }

    fn sheet_of(scene: &LayoutScene, y: f32) -> Option<usize> {
        scene.pages.iter().position(|p| p.y <= y && y <= p.y + p.height)
    }

    #[test]
    fn pages_look_as_they_are_printed() {
        for seed in 1..=12 {
            let mut ed = random_score(seed);
            ed.page_view = Some(SETUP);
            ed.score.metadata.composer = "Somebody".into();
            // After a plain barline at the end, the editor keeps room for the cursor.
            for staff in &mut ed.score.staves {
                if let Some(end @ StaffItem::Barline(BarlineType::Single)) = staff.items.last_mut() {
                    *end = StaffItem::Barline(BarlineType::Final);
                }
            }
            let options = PrintOptions {
                paper: SETUP.paper,
                staff_mm: SETUP.staff_mm,
                staves: Vec::new(),
                bar_number_interval: ed.bar_number_interval,
            };
            let title = printed_title(&ed.score, None);
            let (printed, _) = print_pages(&ed.score, &title, &options).unwrap();
            let scene = build_layout(&ed);
            assert_eq!(scene.pages.len(), printed.pages.len());
            let scale = scene.scale / PIXELS_PER_POINT;
            for (page, sheet) in printed.pages.iter().zip(&scene.pages) {
                for block in &page.blocks {
                    for primitive in &block.primitives {
                        // Filler rests only show in the editor; the rest is there, where it is printed.
                        let at = (block.x / scale, sheet.y + block.y / scale);
                        let wanted = placed(primitive, at, block.scale / scale);
                        let near = |p: &DrawPrimitive| match (p, &wanted) {
                            (
                                DrawPrimitive::Text { x, y, text, size, .. },
                                DrawPrimitive::Text { x: x2, y: y2, text: text2, size: size2, .. },
                            ) => text == text2 && (x - x2).abs() + (y - y2).abs() + (size - size2).abs() < 0.1,
                            (DrawPrimitive::Text { .. }, _) | (_, DrawPrimitive::Text { .. }) => false,
                            _ => true,
                        };
                        assert!(scene.primitives.iter().any(near), "{seed}: {wanted:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_cursor_stays_on_the_staff_after_a_full_last_line() {
        for bars in 1..=24 {
            let mut ed = long_score(bars);
            let staff = &ed.score.staves[ed.cursor.staff_index];
            assert_eq!(staff.items.last(), Some(&StaffItem::Barline(BarlineType::Single)));
            ed.cursor.item_index = staff.items.len();
            let scene = build_layout(&ed);
            let right = (scene.primitives.iter())
                .filter_map(|p| match p {
                    DrawPrimitive::Line { x1, y1, x2, y2, .. } if y1 == y2 => Some(x1.max(*x2)),
                    _ => None,
                })
                .fold(0.0, f32::max);
            assert!(scene.cursor.x < right, "{bars} bars: {} is past {right}", scene.cursor.x);
        }
    }

    #[test]
    fn a_click_goes_to_the_note_under_it_on_every_line() {
        let mut ed = long_score(60);
        let scene = build_layout(&ed);
        assert!(scene.pages.len() > 1, "{}", scene.pages.len());
        for staff in 0..2 {
            for index in 3..ed.score.staves[staff].items.len() {
                let (x, y) = center(&ed, staff, index);
                let is_note = is_played(&ed.score.staves[staff].items[index]);
                if !is_note {
                    continue;
                }
                ed.apply(EditorCommand::PointAt { x: x - 4, y, extend: false });
                assert_eq!(cursor(&ed), (staff, index));
                let caret = build_layout(&ed).caret.unwrap();
                assert!(caret.x < x as f32 && (x as f32 - caret.x) < 40.0 && caret.y < y as f32);
                ed.apply(EditorCommand::HighlightAt { x, y });
                assert_eq!(ed.selection.as_ref().unwrap().on_staff(staff), Some(index..index + 1));
            }
        }
    }

    #[test]
    fn a_click_behind_a_line_stays_on_it() {
        let mut ed = long_score(30);
        let map = ed.page_map();
        for line in &map.lines {
            let (x, y) = line.on_page(line.right + 30.0, line.top_y + 20.0);
            ed.apply(EditorCommand::PointAt { x: x as i32, y: y as i32, extend: false });
            let caret = build_layout(&ed).caret.unwrap();
            assert!((line.y..line.y + 48.0).contains(&(caret.y + 10.0)), "{caret:?} {}", line.y);
        }
        assert_eq!(cursor(&ed), (0, ed.score.staves[0].items.len()));
    }

    #[test]
    fn the_cursor_is_always_on_paper() {
        for seed in 1..=30 {
            let mut ed = random_score(seed);
            ed.page_view = Some(SETUP);
            ed.cursor.item_index = 0;
            for staff in 0..ed.score.staves.len() {
                ed.cursor.staff_index = staff;
                ed.apply(EditorCommand::JumpStaffStart);
                let mut last = (0.0, 0.0);
                for _ in 0..200 {
                    let scene = build_layout(&ed);
                    let (x, y) = (scene.cursor.x, scene.cursor.y + 40.0);
                    assert!(sheet_of(&scene, y).is_some() && x > 0.0 && x < scene.width, "{seed}: {x} {y}");
                    // To the right, or down to another line
                    assert!(y > last.1 + 60.0 || x >= last.0 - 30.0, "{seed}: {last:?} {x} {y}");
                    last = (x, y);
                    let before = (cursor(&ed), ed.on_sign);
                    ed.apply(EditorCommand::MoveRight);
                    if before == (cursor(&ed), ed.on_sign) {
                        break;
                    }
                }
            }
        }
    }

    #[test]
    fn dragging_over_several_lines_selects_all_between() {
        let mut ed = long_score(40);
        let map = ed.page_map();
        let (first, last) = (map.lines[0].ranges[0].end - 3, map.lines[2].ranges[0].start + 1);
        let (from, to) = (center(&ed, 0, first), center(&ed, 0, last));
        ed.apply(EditorCommand::SelectArea { x1: from.0 - 5, y1: from.1, x2: to.0 + 5, y2: to.1 });
        let down = selected(&ed);
        assert_eq!(down, [(0, first..last + 1)]);
        ed.apply(EditorCommand::SelectArea { x1: to.0 + 5, y1: to.1, x2: from.0 - 5, y2: from.1 });
        assert_eq!(selected(&ed), down);
        // One frame on each of the three lines
        let scene = build_layout(&ed);
        let is_frame = |p: &&DrawPrimitive| matches!(p, DrawPrimitive::Rect { fill: Some(f), .. } if f == "selection");
        assert_eq!(scene.primitives.iter().filter(is_frame).count(), 3);
        // Both staves
        let to = center(&ed, 1, last);
        ed.apply(EditorCommand::SelectArea { x1: from.0 - 5, y1: from.1, x2: to.0 + 5, y2: to.1 });
        assert_eq!(selected(&ed), [(0, first..last + 1), (1, first..last + 1)]);
    }

    #[test]
    fn shift_click_reaches_other_lines() {
        let mut ed = long_score(30);
        let second = ed.page_map().lines[1].ranges[0].start;
        let (x, y) = center(&ed, 0, 5);
        ed.apply(EditorCommand::PointAt { x: x - 4, y, extend: false });
        let (x, y) = center(&ed, 0, second);
        ed.apply(EditorCommand::PointAt { x, y, extend: true });
        assert_eq!(selected(&ed), [(0, 5..second + 1)]);
    }

    #[test]
    fn notes_entered_at_the_end_of_a_line_stay_before_the_cursor() {
        let mut ed = long_score(1);
        ed.apply(EditorCommand::JumpStaffEnd);
        let mut lines = 1;
        for n in 0..60 {
            run(&mut ed, &[EditorCommand::InsertNote]);
            let note = center(&ed, 0, ed.cursor.item_index - 1);
            let caret = build_layout(&ed).caret.unwrap();
            assert!(caret.x > note.0 as f32 && (caret.y - note.1 as f32).abs() < 60.0, "{n}: {note:?} {caret:?}");
            if n % 4 == 3 {
                ed.apply(EditorCommand::InsertBarline);
            }
            lines = lines.max(ed.page_map().lines.len());
        }
        assert!(lines > 2);
    }

    #[test]
    fn a_repeat_sign_that_opens_a_line_can_be_reached() {
        let mut ed = long_score(30);
        let start = ed.page_map().lines[1].ranges[0].start;
        for staff in &mut ed.score.staves {
            staff.items[start - 1] = StaffItem::Barline(BarlineType::RepeatStart);
        }
        let map = ed.page_map();
        let opens = map.lines.iter().position(|l| l.ranges[0].start == start - 1).expect("a break before it");
        // Before the sign, notes still go on the line above.
        (ed.cursor.item_index, ed.on_sign) = (start - 1, false);
        let line = |ed: &EditorState| {
            let y = build_layout(ed).cursor.y + 50.0;
            map.lines.iter().position(|l| (l.y..l.y + 48.0).contains(&y)).unwrap()
        };
        assert_eq!(line(&ed), opens - 1);
        ed.apply(EditorCommand::MoveRight);
        assert!(ed.on_sign);
        assert_eq!(line(&ed), opens);
        let left = map.lines[opens].on_page(20.0, 24.0);
        ed.apply(EditorCommand::PointAt { x: left.0 as i32, y: left.1 as i32, extend: false });
        assert_eq!((cursor(&ed), ed.on_sign), ((0, start - 1), true));
    }

    #[test]
    fn the_playhead_goes_from_line_to_line() {
        let ed = long_score(30);
        let map = ed.page_map();
        let steps = &ed.playhead()[1].steps;
        assert_eq!(steps.len(), 120);
        let notes = (0..ed.score.staves[1].items.len()).filter(|&i| is_played(&ed.score.staves[1].items[i]));
        for (step, note) in steps.iter().zip(notes) {
            let (x, y) = center(&ed, 1, note);
            assert!((step.x - x as f32).abs() < 1.0 && (step.y + 36.0 - y as f32).abs() < 1.0);
        }
        assert!(map.lines.len() > 3);
    }

    /// The view is only for showing: the same keys give the same score.
    #[test]
    fn entering_works_the_same_in_both_views() {
        use EditorCommand::*;
        let commands = [
            InsertNote, InsertNote, MoveLeft, InsertBarline, InsertRest, ToggleFermata, JumpMeasureRight, MoveRight,
            InsertBarRests { bars: 3 }, JumpMeasureLeft, ToggleLineBreak, StaffDown, InsertNote, DeleteBefore,
            ToggleRehearsalMark, SetDurationBase { base: DurationBase::Eighth }, InsertNote, StartLyrics,
            TypeLyrics { text: "la la la ".into() }, Undo, CycleBarline, JumpStaffEnd, SelectAll, Copy, Paste,
        ];
        for seed in 1..=10 {
            let mut strip = random_score(seed);
            let mut pages = random_score(seed);
            pages.page_view = Some(SETUP);
            let mut dice = seed;
            for _ in 0..60 {
                dice = dice.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let command = &commands[(dice >> 33) as usize % commands.len()];
                strip.apply(command.clone());
                pages.apply(command.clone());
                build_layout(&pages);
            }
            assert!(strip.score == pages.score && cursor(&strip) == cursor(&pages), "{seed}");
        }
    }

    #[test]
    fn names_and_marks_can_be_found_on_the_page() {
        let mut ed = long_score(30);
        let second = ed.page_map().lines[1].ranges[0].start;
        let text = crate::texts::StaffText { text: "dolce".into(), below: false };
        ed.score.staves[0].items.insert(second, StaffItem::Text(text));
        ed.score.staves[0].items.insert(second, StaffItem::Tempo(TempoMark { bpm: 90, words: String::new() }));
        run(&mut ed, &[EditorCommand::SetRehearsalMark { bar: 9, text: "A".into() }]);
        let scene = build_layout(&ed);
        for name in scene.names.iter().filter(|n| !matches!(n.what, Labeled::Rehearsal { .. })) {
            let drawn = name.draw("ink");
            assert!(scene.primitives.contains(&drawn), "{name:?}");
        }
        let kinds = |test: fn(&Labeled) -> bool| scene.names.iter().filter(|n| test(&n.what)).count();
        assert_eq!(kinds(|w| matches!(w, Labeled::Title)), 1);
        assert_eq!(kinds(|w| matches!(w, Labeled::Staff { .. })), 2);
        assert_eq!(kinds(|w| matches!(w, Labeled::Text { .. })), 1);
        assert_eq!(kinds(|w| matches!(w, Labeled::Rehearsal { bar: 9 })), 1);
        assert_eq!(scene.text_at_cursor.len(), 2);
        assert!(scene.rehearsal_at_cursor.is_some());
    }

    #[test]
    fn lyrics_are_found_on_every_line() {
        let mut ed = long_score(30);
        for item in [6, ed.page_map().lines[2].ranges[1].start] {
            ed.lyric_verse = None;
            let (x, _) = center(&ed, 1, item);
            let map = ed.page_map();
            let line = &map.lines[map.line_of(1, item)];
            let (_, y) = line.on_page(0.0, line.top_y + map.rows.lyrics[1] - 5.0);
            ed.apply(EditorCommand::EditLyricAt { x, y: y as i32, or_note: false });
            assert_eq!(cursor(&ed), (1, item));
            let field = build_layout(&ed).lyric_field.unwrap();
            assert!((field.x - x as f32).abs() < 1.0 && (field.y - y).abs() < 8.0);
        }
    }

    /// How long a key takes: `cargo test --release timing -- --ignored --nocapture`.
    #[test]
    #[ignore = "for measuring"]
    fn timing() {
        for (bars, staves) in [(100, 2), (200, 4), (300, 12)] {
            let mut ed = long_score(bars);
            for _ in 2..staves {
                let staff = ed.score.staves[0].clone();
                ed.score.staves.push(staff);
            }
            for view in [None, Some(SETUP)] {
                ed.page_view = view;
                build_layout(&ed);
                for (what, command) in [("move", EditorCommand::MoveRight), ("enter", EditorCommand::InsertNote)] {
                    let start = std::time::Instant::now();
                    for _ in 0..3 {
                        ed.apply(command.clone());
                        build_layout(&ed);
                    }
                    println!("{bars} bars, {staves} staves, pages {}: {what} {:?}", view.is_some(), start.elapsed() / 3);
                }
                ed.arranging = view.is_some();
                let start = std::time::Instant::now();
                for dx in [10, 20, 30] {
                    let element = Element::Item { staff: 0, index: 5, part: Part::Column };
                    let moves = vec![ElementMove { element, to: Offset { dx, dy: 0 } }];
                    ed.apply(EditorCommand::Arrange { moves, goes_on: dx > 10 });
                    build_layout(&ed);
                }
                println!("{bars} bars, {staves} staves, pages {}: drag {:?}", view.is_some(), start.elapsed() / 3);
                ed.arranging = false;
            }
        }
    }
}
