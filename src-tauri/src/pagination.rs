//! Breaks a score into systems and pages for printing and PDF export.
//!
//! The music itself is drawn by `layout::draw_music`, the same code the editor uses. This module
//! only decides which bars go on which line, repeats the clef and key at the start of each line,
//! stretches the lines to the page width and stacks them on pages.

use std::collections::BTreeSet;
use std::ops::{Range, RangeInclusive};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::arrange::{self, bounds_of, Column, Element, Heading, Movable, Part, Tag, Tags};
use crate::bar_numbers;
use crate::beaming::{beamed_items, item_ticks};
use crate::fermatas::marks_end;
use crate::rehearsal::{self, DrawnMark};
use crate::line_breaks;
use crate::multi_rests;
use crate::hairpins::is_played;
use crate::layout::{draw_music, item_span, DrawPrimitive, Labeled, NameLabel, SystemSlice, GROUP_SIGN_ROOM, STAFF_LINE_SPACING};
use crate::lyrics::StaffRows;
use crate::model::{BarlineType, Score, Staff, StaffItem, StaffJoin};
use crate::parts::{extract, list_parts, part_name, select};
use crate::spacing::system_item_xs;
use crate::texts::DrawnText;
use crate::staff_groups;
use crate::voices::{self, placements, shares_staff, Placement};

/// Staff heights that can be asked for, in millimeters.
pub(crate) const STAFF_HEIGHTS: RangeInclusive<f32> = 3.0..=15.0;
const POINTS_PER_MM: f32 = 72.0 / 25.4;
/// Height at which `SYSTEM_GAP` applies; other sizes get gaps in proportion.
const COMMON_STAFF_MM: f32 = 7.0;
const MARGIN: f32 = 42.0;
/// Room for the page number and copyright line, inside the bottom margin.
const FOOTER: f32 = 12.0;
/// Points between the ink of two systems, and how much more a full or a last page may add.
const SYSTEM_GAP: f32 = 16.0;
const MAX_EXTRA_GAP: f32 = 40.0;
const LAST_PAGE_EXTRA_GAP: f32 = 12.0;
/// Kept free in the editor after the last barline, for the cursor in the next bar.
const CURSOR_ROOM: f32 = 36.0;
/// Lines that are moved by hand stay this far from the edge of the paper.
const PAPER_EDGE: f32 = 12.0;
/// A last line is stretched to the full width only up to this factor.
const MAX_LAST_STRETCH: f32 = 1.5;
/// Layout units from the left end of the staff lines to the first item, as in the editor.
const FIRST_ITEM_X: f32 = 16.0;
const STAFF_NAME_SIZE: f32 = 26.0;
/// Tempo marks, triplet numbers and the like are sized for the screen and need this on paper.
const SMALL_TEXT: f32 = 14.0;
pub(crate) const SMALL_TEXT_SCALE: f32 = 1.4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaperSize {
    Letter,
    A4,
}

impl PaperSize {
    /// Width and height in points (1/72 inch).
    pub fn points(self) -> (f32, f32) {
        match self {
            PaperSize::Letter => (612.0, 792.0),
            PaperSize::A4 => (595.28, 841.89),
        }
    }
}

/// What to print, and how large.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PrintOptions {
    pub paper: PaperSize,
    /// Height of a staff in millimeters.
    pub staff_mm: f32,
    /// Staves of the part to print; all of them when empty.
    pub staves: Vec<usize>,
    /// From the settings, not from the frontend.
    #[serde(skip)]
    pub bar_number_interval: u16,
}

/// A score laid out on pages. All sizes are in points.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PrintLayout {
    pub width: f32,
    pub height: f32,
    /// Height of a staff in millimeters: less than asked for when a system would not fit on a page.
    pub staff_mm: f32,
    /// Staff space of the primitives, before a block's `scale`.
    pub staff_space: f32,
    pub pages: Vec<PrintPage>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PrintPage {
    pub blocks: Vec<PrintBlock>,
}

/// How to lay out pages, for printing or the editor.
pub(crate) struct PageOptions {
    pub paper: PaperSize,
    pub staff_mm: f32,
    pub bar_number_interval: u16,
    /// As in `SystemSlice`: only the editor shows any.
    pub fillers_of: Option<usize>,
}

/// A score laid out on pages, with what the editor needs to find its way on them. Sizes are in
/// points.
#[derive(Debug)]
pub(crate) struct Pages {
    pub width: f32,
    pub height: f32,
    /// Points per layout unit.
    pub scale: f32,
    pub pages: Vec<Page>,
    /// The title as drawn. It has its place also when it is empty.
    pub title: TitlePlace,
    /// The texts around the music that can be moved.
    pub headings: Vec<Movable>,
}

/// A text that is centered at `x`.
#[derive(Debug)]
pub(crate) struct TitlePlace {
    pub text: String,
    pub x: f32,
    pub y: f32,
    pub size: f32,
}

#[derive(Debug, Default)]
pub(crate) struct Page {
    /// The heading, or the page number.
    pub texts: Vec<DrawPrimitive>,
    pub systems: Vec<PlacedSystem>,
}

#[derive(Debug)]
pub(crate) struct PlacedSystem {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub system: System,
    /// What moves the whole line, for the mouse. In the line's own coordinates.
    pub handle: Movable,
}

/// Primitives with their own origin and scale: one system, or the text around the music.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PrintBlock {
    pub x: f32,
    pub y: f32,
    pub scale: f32,
    pub primitives: Vec<DrawPrimitive>,
}

/// Title to print: a score that was never given one goes by its file name.
pub fn printed_title(score: &Score, file_path: Option<&str>) -> String {
    let title = score.metadata.title.trim();
    if !title.is_empty() && title != Score::new_starter().metadata.title {
        return title.to_string();
    }
    file_path
        .and_then(|p| Path::new(p).file_stem())
        .map_or_else(|| title.to_string(), |s| s.to_string_lossy().into_owned())
}

/// Lays out the whole score, or the part that `options` ask for. Returns the name of the part too.
pub fn print_pages(
    score: &Score,
    title: &str,
    options: &PrintOptions,
) -> Result<(PrintLayout, Option<String>), String> {
    if !STAFF_HEIGHTS.contains(&options.staff_mm) {
        return Err("That staff size can't be printed".to_string());
    }
    if options.staves.is_empty() {
        return Ok((paginate(score, title, None, options), None));
    }
    let parts = list_parts(score);
    let Some(part) = parts.iter().find(|p| p.staves == options.staves) else {
        let chosen = parts.iter().filter(|p| p.staves.iter().all(|s| options.staves.contains(s)));
        if chosen.flat_map(|p| &p.staves).ne(&options.staves) {
            return Err("That part is no longer in the score".to_string());
        }
        // Several parts together look like the page does with only them on it.
        return Ok((paginate(&select(score, &options.staves).score, title, None, options), None));
    };
    let staves = extract(score, &part.staves);
    let layout = paginate(&staves, title, Some(&part.name), options);
    Ok((layout, Some(part.name.clone())))
}

fn paginate(
    score: &Score,
    title: &str,
    part: Option<&str>,
    options: &PrintOptions,
) -> PrintLayout {
    let PrintOptions { paper, staff_mm, bar_number_interval, .. } = *options;
    let options = PageOptions { paper, staff_mm, bar_number_interval, fillers_of: None };
    let pages = page_out(&multi_rests::collapse(score), title, part, &options);
    let print_page = |page: Page| {
        let texts = PrintBlock { x: 0.0, y: 0.0, scale: 1.0, primitives: page.texts };
        let systems = page.systems.into_iter().map(|placed| PrintBlock {
            x: placed.x,
            y: placed.y,
            scale: placed.scale,
            primitives: placed.system.primitives,
        });
        PrintPage { blocks: std::iter::once(texts).chain(systems).collect() }
    };
    PrintLayout {
        width: pages.width,
        height: pages.height,
        staff_mm: pages.scale / scale_for(1.0),
        staff_space: STAFF_LINE_SPACING,
        pages: pages.pages.into_iter().map(print_page).collect(),
    }
}

/// Lays out a score in which the rests to be drawn together are joined already.
pub(crate) fn page_out(
    score: &Score,
    title: &str,
    part: Option<&str>,
    options: &PageOptions,
) -> Pages {
    let PageOptions { paper, staff_mm, .. } = *options;
    let (width, height) = paper.points();
    let content_width = width - 2.0 * MARGIN;
    let bottom = height - MARGIN - FOOTER;
    let (heading, mut title, first_top, headings) = draw_heading(score, title, part, (width, height));

    // Scores with many staves are drawn smaller, so that a system always fits on a page.
    let mut scale = scale_for(staff_mm);
    let system_gap = SYSTEM_GAP * staff_mm / COMMON_STAFF_MM;
    let layout = |scale: f32| layout_lines(score, content_width / scale, options);
    let mut systems = layout(scale);
    for _ in 0..4 {
        let tallest = systems.iter().map(|s| s.height() * scale).fold(0.0, f32::max);
        if tallest <= bottom - first_top {
            break;
        }
        scale *= 0.98 * (bottom - first_top) / tallest;
        systems = layout(scale);
    }

    let mut pages = vec![Page { texts: heading, systems: Vec::new() }];
    let mut top = first_top;
    let mut rest = systems.into_iter().peekable();
    while rest.peek().is_some() {
        let mut on_page: Vec<System> = Vec::new();
        let mut used = 0.0;
        while let Some(next) = rest.peek() {
            let gap = if on_page.is_empty() { 0.0 } else { system_gap };
            let needed = gap + next.height() * scale;
            if !on_page.is_empty() && used + needed > bottom - top {
                break;
            }
            used += needed;
            on_page.extend(rest.next());
        }
        let gaps = on_page.len().saturating_sub(1).max(1) as f32;
        let max_extra = if rest.peek().is_some() { MAX_EXTRA_GAP } else { LAST_PAGE_EXTRA_GAP };
        let gap = system_gap + ((bottom - top - used) / gaps).clamp(0.0, max_extra);

        let page = pages.last_mut().expect("starts with one page");
        let mut y = top;
        for system in on_page {
            let block_scale = scale * system.scale;
            let (ink_top, ink_bottom) = system.ink;
            // Moving a line by hand leaves the others where they are.
            let starts = system.music.ranges.iter().map(|r| r.start);
            let (holder, by) = arrange::line_offset(&score.staves, starts);
            let highest = PAPER_EDGE - y;
            let lowest = height - PAPER_EDGE - (y + (ink_bottom - ink_top) * block_scale);
            let dy = (by.units().1 * scale).min(lowest).max(highest);
            let index = system.music.ranges.get(holder).map_or(0, |r| r.start);
            let element = Element::Item { staff: holder, index, part: Part::Line };
            let area = (0.0, 0.0, system.music.right, 4.0 * STAFF_LINE_SPACING);
            let by = arrange::Offset { dx: 0, dy: arrange::to_tenths(dy / scale) };
            page.systems.push(PlacedSystem {
                x: MARGIN + system.indent * scale,
                y: y - ink_top * block_scale + dy,
                scale: block_scale,
                system,
                // Counts in units of the page, whatever the scale of the line.
                handle: Movable { scale: scale / block_scale, ..Movable::new(element, "Line of music", area, by) },
            });
            y += (ink_bottom - ink_top) * block_scale + gap;
        }
        if rest.peek().is_some() {
            let mut number = (pages.len() + 1).to_string();
            if let Some(part) = part {
                number = format!("{part} \u{2013} {number}"); // loose pages of several parts
            }
            let size = fitting_size(&number, 10.0, content_width);
            pages.push(Page {
                texts: vec![text(width / 2.0, height - MARGIN + 4.0, &number, size, "serif", "center")],
                systems: Vec::new(),
            });
            top = MARGIN;
        }
    }

    let moves = &score.metadata.heading_moves;
    let mut movable = Vec::new();
    for (heading, at) in headings {
        let by = arrange::heading_offset(moves, heading);
        let (dx, dy) = by.units();
        let moved = (dx * scale, dy * scale);
        let text = &mut pages[0].texts[at..at + 1];
        arrange::shift(text, moved);
        if heading == Heading::Title {
            title.x += moved.0;
            title.y += moved.1;
        }
        let name = match heading {
            Heading::Title => "Title",
            Heading::Composer => "Composer",
            Heading::Lyricist => "Lyricist",
            Heading::Copyright => "Copyright",
        };
        movable.push(Movable::new(Element::Heading { heading }, name, bounds_of(&*text), by));
    }
    Pages { width, height, scale, pages, title, headings: movable }
}

/// Points per layout unit that make a staff this high.
fn scale_for(staff_mm: f32) -> f32 {
    staff_mm * POINTS_PER_MM / (4.0 * STAFF_LINE_SPACING)
}

fn text(x: f32, y: f32, text: &str, size: f32, font: &str, align: &str) -> DrawPrimitive {
    DrawPrimitive::Text {
        x,
        y,
        text: text.to_string(),
        size,
        color: "ink".to_string(),
        font: font.to_string(),
        align: align.to_string(),
    }
}

/// Generous estimate of how wide a text is: the fonts are only known to the frontend.
fn text_width(text: &str, size: f32) -> f32 {
    let ems: f32 = text
        .chars()
        .map(|c| if (c as u32) < 0x2E80 { 0.56 } else { 1.0 }) // CJK is full width
        .sum();
    ems * size
}

/// Largest size up to `size` at which the text fits.
fn fitting_size(content: &str, size: f32, width: f32) -> f32 {
    size * (width / text_width(content, size).max(1.0)).min(1.0)
}

/// Title, part, composer and copyright of the first page, and where the music starts below them.
fn draw_heading(
    score: &Score,
    title: &str,
    part: Option<&str>,
    (width, height): (f32, f32),
) -> (Vec<DrawPrimitive>, TitlePlace, f32, Vec<(Heading, usize)>) {
    let content = width - 2.0 * MARGIN;
    let mut primitives = Vec::new();
    let mut headings = Vec::new();
    let mut y = MARGIN;
    let title = TitlePlace {
        text: title.to_string(),
        x: width / 2.0,
        y: y + 18.0,
        size: fitting_size(title, 22.0, content),
    };
    if !title.text.is_empty() {
        headings.push((Heading::Title, primitives.len()));
        primitives.push(text(title.x, title.y, &title.text, title.size, "title", "center"));
        y += 32.0;
    }
    let composer = score.metadata.composer.trim();
    // The part goes on the left of the composer's line.
    let shares_line = part.is_some() || !score.metadata.lyricist.trim().is_empty();
    let side = if shares_line { content * 0.48 } else { content };
    if let Some(part) = part {
        let size = fitting_size(part, 13.0, side);
        primitives.push(text(MARGIN, y + 8.0, part, size, "serif", "left"));
    }
    if !composer.is_empty() {
        let size = fitting_size(composer, 11.0, side);
        headings.push((Heading::Composer, primitives.len()));
        primitives.push(text(width - MARGIN, y + 8.0, composer, size, "serif", "right"));
    }
    if part.is_some() || !composer.is_empty() {
        y += 18.0;
    }
    let lyricist = score.metadata.lyricist.trim();
    if !lyricist.is_empty() {
        // On the left of the composer's line, unless the part is there.
        let below = part.is_some() || composer.is_empty();
        y += if below { 15.0 } else { 0.0 };
        let words = format!("Words: {lyricist}");
        let size = fitting_size(&words, 11.0, content * 0.48);
        headings.push((Heading::Lyricist, primitives.len()));
        primitives.push(text(MARGIN, y - 10.0, &words, size, "serif", "left"));
    }
    let copyright = score.metadata.copyright.trim();
    if !copyright.is_empty() {
        let size = fitting_size(copyright, 8.5, content);
        headings.push((Heading::Copyright, primitives.len()));
        primitives.push(text(width / 2.0, height - MARGIN + 4.0, copyright, size, "serif", "center"));
    }
    (primitives, title, y + 6.0, headings)
}

/// One line of music, drawn with its first staff's top line at y = 0.
#[derive(Debug)]
pub(crate) struct System {
    pub primitives: Vec<DrawPrimitive>,
    /// Space left of the staff lines, for the staff names.
    indent: f32,
    /// Below 1 only when a single bar is wider than the page.
    scale: f32,
    /// Highest and lowest point of what is drawn.
    pub ink: (f32, f32),
    /// The names before the first line.
    pub names: Vec<NameLabel>,
    pub music: LineMusic,
    tags: Vec<Tag>,
    /// What can be moved on the line, apart from the line itself.
    pub movables: Vec<Movable>,
}

/// What is where on a line, for the editor.
#[derive(Debug)]
pub(crate) struct LineMusic {
    /// Items of each staff on this line.
    pub ranges: Vec<Range<usize>>,
    /// X of every item of the score and the trailing slots. What is on other lines is at the ends
    /// of this one.
    pub xs: Vec<Vec<f32>>,
    pub right: f32,
    /// What is drawn of each staff.
    pub staff_ink: Vec<Vec<DrawPrimitive>>,
    pub texts: Vec<DrawnText>,
    pub rehearsals: Vec<(usize, DrawnMark)>,
}

impl System {
    /// Moves what was moved by hand, and finds what can be.
    fn arrange(&mut self, staves: &[Staff], tops: &[f32], columns: &[Column]) {
        for Tag { staff, index, part, drawn } in &self.tags {
            let (staff, index, part) = (*staff, *index, *part);
            let item = &staves[staff].items[index];
            let drawn = &mut self.primitives[drawn.clone()];
            let (element, by) = if part == Part::Column {
                let Some(column) = columns.iter().find(|c| c.items.contains(&(staff, index))) else { continue };
                let (staff, index) = column.holder;
                let by = arrange::Offset { dx: arrange::to_tenths(column.dx), dy: 0 };
                (Element::Item { staff, index, part }, by)
            } else {
                let by = staves[staff].layout.of(index, part);
                let (dx, dy) = by.units();
                arrange::shift(drawn, (dx, dy));
                let texts = self.music.texts.iter_mut().filter(|t| (t.staff, t.index) == (staff, index));
                texts.for_each(|t| (t.x, t.y) = (t.x + dx, t.y + dy));
                let marks = self.music.rehearsals.iter_mut().filter(|(s, m)| (*s, m.index) == (staff, index));
                marks.for_each(|(_, m)| (m.x, m.y) = (m.x + dx, m.y + dy));
                (Element::Item { staff, index, part }, by)
            };
            // Notes are where their heads are. The beat can be wide enough without the stems.
            let heads = |p: &&DrawPrimitive| item.notes().is_empty() || matches!(p, DrawPrimitive::Text { .. });
            let area = match part {
                Part::Column => bounds_of(drawn.iter().filter(heads)),
                _ => bounds_of(&*drawn),
            };
            self.movables.push(Movable::new(element, arrange::name_of(item, part), area, by));
        }
        for voices in voices::groups(staves).into_iter().skip(1) {
            let staff = voices.start;
            let by = arrange::Offset { dx: 0, dy: staves[staff].layout.gap };
            let area = (0.0, tops[staff], self.music.right, tops[staff] + 4.0 * STAFF_LINE_SPACING);
            self.movables.push(Movable::new(Element::Gap { staff }, "Distance between staves", area, by));
        }
    }

    fn height(&self) -> f32 {
        (self.ink.1 - self.ink.0) * self.scale
    }
}

/// Index of the first item after a possible line break, for every staff.
type Cut = Vec<usize>;

/// Places where all staves have a barline on the same beat, so that a line can end there. Starts
/// with the start of the score and ends with its end.
fn possible_breaks(staves: &[Staff]) -> Vec<Cut> {
    struct Bars {
        /// Beat of each barline, its number among the barlines on that beat, and its index.
        bars: Vec<((u32, u32), usize)>,
        ticks: u32,
        beams: Vec<Vec<usize>>,
    }
    let lanes: Vec<Bars> = staves
        .iter()
        .map(|staff| {
            let mut bars: Vec<((u32, u32), usize)> = Vec::new();
            let mut ticks = 0;
            for (i, item) in staff.items.iter().enumerate() {
                if is_barline(item) {
                    let nth = match bars.last() {
                        Some(((tick, nth), _)) if *tick == ticks => nth + 1,
                        _ => 0,
                    };
                    bars.push(((ticks, nth), i));
                }
                ticks += item_ticks(item);
            }
            Bars {
                bars,
                ticks,
                beams: beamed_items(staff),
            }
        })
        .collect();
    let moments: BTreeSet<(u32, u32)> =
        lanes.iter().flat_map(|l| l.bars.iter().map(|b| b.0)).collect();

    let mut cuts: Vec<Cut> = vec![vec![0; staves.len()]];
    for moment in moments {
        let cut: Option<Cut> = lanes
            .iter()
            .zip(staves)
            .map(|(lane, staff)| {
                let at = match lane.bars.binary_search_by_key(&moment, |b| b.0) {
                    Ok(n) => break_at(staff, lane.bars[n].1),
                    // This staff has already ended.
                    Err(n) if n == lane.bars.len() && lane.ticks <= moment.0 => staff.items.len(),
                    Err(_) => return None,
                };
                (!splits_beam(&lane.beams, at)).then_some(at)
            })
            .collect();
        if let Some(cut) = cut {
            if has_music(staves, &cuts[cuts.len() - 1], &cut) {
                cuts.push(cut);
            }
        }
    }
    let end: Cut = staves.iter().map(|s| s.items.len()).collect();
    if cuts.len() > 1 && !has_music(staves, &cuts[cuts.len() - 1], &end) {
        cuts.pop(); // Markings after the last barline stay with it.
    }
    cuts.push(end);
    cuts
}

fn with_items(staff: &Staff, items: Vec<StaffItem>) -> Staff {
    Staff {
        name: staff.name.clone(),
        instrument: staff.instrument.clone(),
        transposition: staff.transposition,
        voice: staff.voice,
        joined: staff.joined,
        layout: Default::default(), // what was moved is moved once all is drawn
        items,
    }
}

fn is_barline(item: &StaffItem) -> bool {
    matches!(item, StaffItem::Barline(_))
}

/// Where a line break at a barline falls: after it, but a repeat starts on the new line.
fn break_at(staff: &Staff, barline: usize) -> usize {
    match staff.items[barline] {
        StaffItem::Barline(BarlineType::RepeatStart) => barline,
        _ => marks_end(&staff.items, barline),
    }
}

fn splits_beam(beams: &[Vec<usize>], at: usize) -> bool {
    beams.iter().any(|g| g[0] < at && at <= g[g.len() - 1])
}

/// Adds breaks where the staves have no common barline for longer than a line. That happens after
/// a bar with the wrong number of beats on one staff. These breaks go by bar instead of by beat,
/// so the staves are together again on the new line.
fn add_uneven_breaks(staves: &[Staff], cuts: Vec<Cut>, width: f32) -> Vec<Cut> {
    let mut out: Vec<Cut> = Vec::new();
    for end in cuts {
        if let Some(start) = out.last().cloned() {
            let openings: Vec<_> = staves.iter().zip(&start).map(|(s, &at)| opening(s, at)).collect();
            if Line::new(staves, &openings, &end).right > width {
                let bars: Vec<Vec<usize>> = staves
                    .iter()
                    .zip(start.iter().zip(&end))
                    .map(|(staff, (&from, &to))| {
                        let barlines = (from..to).filter(|&i| is_barline(&staff.items[i]));
                        let mut at: Vec<_> = barlines.map(|i| break_at(staff, i)).collect();
                        at.dedup();
                        at.retain(|&i| i > from);
                        at
                    })
                    .collect();
                let beams: Vec<_> = staves.iter().map(beamed_items).collect();
                for n in 0..bars.iter().map(Vec::len).max().unwrap_or(0) {
                    let cut: Cut = bars.iter().zip(&end).map(|(b, &to)| *b.get(n).unwrap_or(&to)).collect();
                    let whole = !beams.iter().zip(&cut).any(|(b, &at)| splits_beam(b, at));
                    if whole && has_music(staves, &out[out.len() - 1], &cut) && has_music(staves, &cut, &end) {
                        out.push(cut);
                    }
                }
            }
        }
        out.push(end);
    }
    out
}

fn has_music(staves: &[Staff], from: &Cut, to: &Cut) -> bool {
    staves.iter().zip(from.iter().zip(to)).any(|(staff, (&a, &b))| {
        staff.items[a..b].iter().any(|i| is_barline(i) || is_played(i))
    })
}

/// How a line starts on one staff.
struct Opening {
    /// First item of the score on this line.
    start: usize,
    /// Clef and key in force, then whatever comes before the last sign at the start of the line.
    items: Vec<StaffItem>,
    /// Which items of the score on this line those in `items` are. The others repeat earlier ones.
    sources: Vec<Option<usize>>,
    /// First item of the score that is not in `items`.
    resume: usize,
}

fn opening(staff: &Staff, start: usize) -> Opening {
    let mut clef = None;
    let mut key = None;
    for (i, item) in staff.items[..start].iter().enumerate() {
        match item {
            StaffItem::Clef(_) => clef = Some((i, item)),
            StaffItem::KeySignature(_) => key = Some((i, item)),
            _ => {}
        }
    }
    let mut time = None;
    let mut repeat = None;
    let mut others = Vec::new();
    let mut resume = start;
    let upcoming = staff.items[start..].iter().take_while(|i| {
        matches!(i, StaffItem::Barline(BarlineType::RepeatStart)) || !(is_barline(i) || is_played(i))
    });
    let is_sign = |i: &StaffItem| {
        use StaffItem::{Barline, Clef, KeySignature, TimeSignature};
        matches!(i, Clef(_) | KeySignature(_) | TimeSignature { .. } | Barline(_))
    };
    // Marks after the last sign are drawn with the music, to keep clear of its notes.
    let signs_end = start + upcoming.enumerate().filter(|(_, i)| is_sign(i)).last().map_or(0, |(i, _)| i + 1);
    for (i, item) in staff.items[..signs_end].iter().enumerate().skip(start) {
        match item {
            StaffItem::Clef(_) => clef = Some((i, item)),
            StaffItem::KeySignature(_) => key = Some((i, item)),
            StaffItem::TimeSignature { .. } => time = Some((i, item)),
            StaffItem::Barline(BarlineType::RepeatStart) if repeat.is_none() => repeat = Some((i, item)),
            // An ending's bracket is drawn from its place in the score.
            StaffItem::Ending(_) => break,
            _ if is_barline(item) || is_played(item) => break,
            _ => others.push((i, item)),
        }
        resume += 1;
    }
    let signs = [clef, key, time, repeat].into_iter().flatten().chain(others);
    let (sources, items) = signs.map(|(i, item)| ((i >= start).then_some(i), item.clone())).unzip();
    Opening { start, items, sources, resume }
}

/// Positions of the items on one line before it is stretched. Each staff holds its opening items
/// followed by its part of the score.
struct Line {
    ranges: Vec<Range<usize>>,
    xs: Vec<Vec<f32>>,
    right: f32,
    /// Every distinct x, with whether a note or rest starts there. Only the space after those
    /// stretches, so clefs and markings stay next to their note.
    columns: Vec<(f32, bool)>,
}

impl Line {
    fn new(staves: &[Staff], openings: &[Opening], end: &Cut) -> Self {
        let mut ranges = Vec::new();
        let parts: Vec<Staff> = staves
            .iter()
            .zip(openings.iter().zip(end))
            .map(|(staff, (opening, &end))| {
                let range = opening.resume.min(end)..end;
                let mut items = opening.items.clone();
                items.extend_from_slice(&staff.items[range.clone()]);
                ranges.push(range);
                with_items(staff, items)
            })
            .collect();
        let xs = system_item_xs(&parts, FIRST_ITEM_X);

        let mut columns: Vec<(f32, bool)> = Vec::new();
        let mut right = FIRST_ITEM_X;
        for (part, xs) in parts.iter().zip(&xs) {
            for (item, &x) in part.items.iter().zip(xs) {
                columns.push((x, item_ticks(item) > 0));
            }
            right = right.max(match part.items.last() {
                Some(StaffItem::Barline(kind)) => xs[xs.len() - 2] + barline_right(*kind),
                _ => xs[xs.len() - 1],
            });
        }
        columns.sort_by(|a, b| a.0.total_cmp(&b.0));
        columns.dedup_by(|b, a| {
            let same = b.0 == a.0;
            a.1 |= same && b.1;
            same
        });
        columns.push((right, false));
        Self {
            ranges,
            xs,
            right,
            columns,
        }
    }

    fn stretchable(&self) -> f32 {
        self.columns
            .windows(2)
            .filter(|w| w[0].1)
            .map(|w| (w[1].0 - w[0].0).max(0.0))
            .sum()
    }

    /// Factor for the space after notes that makes the line `width` wide.
    fn stretch_to(&self, width: f32) -> f32 {
        1.0 + (width - self.right) / self.stretchable().max(1.0)
    }

    fn stretch(&mut self, factor: f32) {
        let mut moved = Vec::with_capacity(self.columns.len());
        let mut shift = 0.0;
        for (i, &(x, _)) in self.columns.iter().enumerate() {
            if i > 0 && self.columns[i - 1].1 {
                shift += (x - self.columns[i - 1].0).max(0.0) * (factor - 1.0);
            }
            moved.push(x + shift);
        }
        let columns = &self.columns[..self.columns.len() - 1];
        for x in self.xs.iter_mut().flatten() {
            // Trailing slots have no column of their own; nothing is drawn there.
            let i = columns.partition_point(|c| c.0 <= *x).saturating_sub(1);
            *x = moved.get(i).map_or(*x, |m| m + (*x - self.columns[i].0));
        }
        self.right += shift;
    }
}

/// Distance from a barline item's x to the right edge of its ink.
fn barline_right(kind: BarlineType) -> f32 {
    8.0 + match kind {
        BarlineType::Final => 3.8,
        BarlineType::Double => 2.8,
        _ => 0.6,
    }
}

/// The names to write before the first line, what each names, and the middle of the staff or staves
/// that it is for. Staves of one instrument that are joined have their name between them.
fn staff_labels(staves: &[Staff]) -> Vec<(&str, Labeled, f32)> {
    let tops = StaffRows::on_paper(staves).tops;
    let rows: Vec<usize> = voices::groups(staves).iter().map(|voices| voices.start).collect();
    let middle = |row: usize| tops[rows[row]] + 2.0 * STAFF_LINE_SPACING;
    let mut labels = Vec::new();
    for group in staff_groups::groups(&staff_groups::joins(staves)) {
        let name = |row: usize| staves[rows[row]].name.trim();
        let first = part_name(name(group.start));
        if group.len() > 1 && group.clone().all(|row| part_name(name(row)) == first) {
            let middle = (middle(group.start) + middle(group.end - 1)) * 0.5;
            labels.push((first, Labeled::Group { staff: group.start }, middle));
        } else {
            labels.extend(group.map(|row| (name(row), Labeled::Staff { staff: row }, middle(row))));
        }
    }
    labels.retain(|(name, ..)| !name.is_empty());
    labels
}

/// Distance from the staff lines to the staff names.
fn name_gap(staves: &[Staff]) -> f32 {
    let joined = staves.iter().any(|s| s.joined != StaffJoin::Apart);
    if joined { 8.0 + GROUP_SIGN_ROOM } else { 14.0 }
}

/// Staff names, right-aligned before the first line, and the room they take.
fn name_indent(staves: &[Staff], width: f32) -> f32 {
    let labels = staff_labels(staves);
    let widest = labels.iter().map(|(name, ..)| text_width(name, STAFF_NAME_SIZE)).fold(0.0, f32::max);
    if widest == 0.0 { 0.0 } else { (widest + name_gap(staves)).min(width * 0.25) }
}

/// Breaks a score into lines as they are printed.
#[cfg(test)]
pub(crate) fn layout_systems(score: &Score, width: f32, bar_number_interval: u16) -> Vec<System> {
    let options = PageOptions {
        paper: PaperSize::Letter,
        staff_mm: COMMON_STAFF_MM,
        bar_number_interval,
        fillers_of: None,
    };
    layout_lines(&multi_rests::collapse(score), width, &options)
}

/// Breaks the score into lines of `width` layout units, choosing the breaks that need the least
/// stretching overall. Every line but the first starts with its bar number.
fn layout_lines(score: &Score, width: f32, options: &PageOptions) -> Vec<System> {
    let staves = &score.staves;
    if staves.is_empty() {
        return Vec::new();
    }
    let cuts = add_uneven_breaks(staves, possible_breaks(staves), width);
    let last = cuts.len() - 1;
    let indent = name_indent(staves, width);
    let room = |start: usize| if start == 0 { width - indent } else { width };
    let openings: Vec<Vec<Opening>> = cuts[..last]
        .iter()
        .map(|cut| staves.iter().zip(cut).map(|(s, &at)| opening(s, at)).collect())
        .collect();

    // Lines also end where the score says so.
    let wanted = line_breaks::places(staves);
    let starts_line: Vec<bool> = cuts
        .iter()
        .map(|cut| wanted.iter().any(|&(staff, barline)| break_at(&staves[staff], barline) == cut[staff]))
        .collect();

    // best[j]: least cost of filling lines up to break j, and where the last of them starts.
    let mut best: Vec<(f32, usize)> = vec![(f32::INFINITY, 0); cuts.len()];
    best[0].0 = 0.0;
    for start in 0..last {
        for end in start + 1..=last {
            let line = Line::new(staves, &openings[start], &cuts[end]);
            let fits = line.right <= room(start);
            if !fits && end > start + 1 {
                break;
            }
            let cost = if !fits {
                100.0
            } else if end == last {
                // Avoid leaving a single short bar on the last line.
                (0.5 - line.right / room(start)).max(0.0).powi(2)
            } else {
                (line.stretch_to(room(start)).min(10.0) - 1.0).powi(2)
            };
            if best[start].0 + cost < best[end].0 {
                best[end] = (best[start].0 + cost, start);
            }
            if !fits || starts_line[end] {
                break;
            }
        }
    }
    let mut breaks = vec![last];
    while breaks[breaks.len() - 1] > 0 {
        breaks.push(best[breaks[breaks.len() - 1]].1);
    }
    breaks.reverse();

    let drawing = Drawing { score, rows: StaffRows::on_paper(staves), placements: placements(staves), options };
    let mut previous_stretch = 1.0;
    breaks
        .windows(2)
        .map(|w| {
            let (start, end) = (w[0], w[1]);
            let room = room(start);
            let mut line = Line::new(staves, &openings[start], &cuts[end]);
            // In the editor, a plain barline is followed by the bar to enter next.
            let goes_on = |i: &StaffItem| options.fillers_of.is_some() && *i == StaffItem::Barline(BarlineType::Single);
            let next_bar = end == last && staves.iter().any(|s| s.items.last().is_some_and(goes_on));
            let (filled, tightest) = if next_bar { (room - CURSOR_ROOM, 0.9) } else { (room, 1.0) };
            let mut stretch = line.stretch_to(filled).max(tightest);
            if end == last && stretch > MAX_LAST_STRETCH {
                stretch = previous_stretch;
            }
            previous_stretch = stretch.min(MAX_LAST_STRETCH);
            line.stretch(stretch);
            let first: Vec<usize> = openings[start].iter().map(|o| o.items.len()).collect();
            let mut xs: Vec<&mut [f32]> = line.xs.iter_mut().zip(first).map(|(xs, n)| &mut xs[n..]).collect();
            let columns = arrange::move_columns(staves, &line.ranges, &mut xs);
            let closed = staves
                .iter()
                .any(|s| s.items.last().is_some_and(|i| is_barline(i) && !goes_on(i)));
            if end == last && !closed {
                line.right = line.right.max(room); // still being written
            }
            let number = bar_numbers::number_at(&staves[0].items, openings[start][0].resume);
            let number = (start > 0).then(|| number.to_string());
            let mut system = draw_line(&drawing, &openings[start], &line, end == last, number);
            system.scale = (room / line.right).min(1.0);
            if start == 0 {
                system.indent = indent;
                system.names = staff_names(staves, indent);
                system.primitives.extend(system.names.iter().map(|name| name.draw("ink")));
            }
            system.ink = ink_extent(&system.primitives);
            system.arrange(staves, &drawing.rows.tops, &columns);
            system
        })
        .collect()
}

/// Baseline of the bar number: just over the clef, or over an ending bracket that comes in from
/// the line before.
fn bar_number_y(primitives: &[DrawPrimitive]) -> f32 {
    let brackets = primitives.iter().filter_map(|p| match p {
        DrawPrimitive::Line { x1, y1, y2, .. } if *x1 <= 0.0 && y1 == y2 && *y1 < 0.0 => {
            Some(y1 - 6.0)
        }
        _ => None,
    });
    brackets.fold(-22.0, f32::min)
}

/// What all lines of a score are drawn with.
struct Drawing<'a> {
    score: &'a Score,
    rows: StaffRows,
    placements: Vec<Vec<Placement>>,
    options: &'a PageOptions,
}

/// `number` is that of the first bar, when it is to be shown.
fn draw_line(
    Drawing { score, rows, placements, options }: &Drawing,
    openings: &[Opening],
    line: &Line,
    is_last: bool,
    number: Option<String>,
) -> System {
    // The opening items repeat what is in force, so they are drawn as a small score of their own.
    let only = |items: Vec<Vec<StaffItem>>| Score {
        metadata: score.metadata.clone(),
        staves: score.staves.iter().zip(items).map(|(s, i)| with_items(s, i)).collect(),
        tempo_map: score.tempo_map.clone(),
    };
    let draw = |score: &Score, placements: &[Vec<Placement>], item_ranges: &[Range<usize>], item_xs: &[Vec<f32>]| {
        draw_music(
            score,
            &SystemSlice {
                item_ranges,
                item_xs,
                top_y: 0.0,
                rows,
                placements,
                left: 0.0,
                right: line.right,
                fillers_of: options.fillers_of,
                on_paper: true,
                bar_number_interval: options.bar_number_interval,
            },
        )
    };
    let ranges: Vec<_> = openings.iter().map(|o| 0..o.items.len()).collect();
    let opening_score = only(openings.iter().map(|o| o.items.clone()).collect());
    let opening_music = draw(&opening_score, &self::placements(&opening_score.staves), &ranges, &line.xs);
    let opening = &opening_music.primitives;
    let mut primitives = opening.clone();
    // Every part repeats the staff lines; keep one copy.
    let mut add = |part: Vec<DrawPrimitive>| -> Vec<usize> {
        // Where each of them is now
        let mut places = vec![primitives.len()];
        for primitive in part {
            if !opening.contains(&primitive) {
                primitives.push(primitive);
            }
            places.push(primitives.len());
        }
        places
    };
    let opening_tags = opening_music.tags.iter().filter(|t| t.part != Part::Column);
    let mut tags: Vec<Tag> = opening_tags
        .filter_map(|t| Some(Tag { index: openings[t.staff].sources[t.index]?, ..t.clone() }))
        .collect();

    let xs: Vec<Vec<f32>> = (score.staves.iter().zip(openings))
        .zip(line.ranges.iter().zip(&line.xs))
        .map(|((staff, Opening { items, .. }), (range, xs))| {
            let mut all = vec![0.0; range.start];
            all.extend_from_slice(&xs[items.len()..items.len() + range.len()]);
            all.resize(staff.items.len() + 1, line.right);
            all
        })
        .collect();
    let music = draw(score, placements, &line.ranges, &xs);
    let now_at = add(music.primitives.clone());
    let new_tags = music.tags.into_iter().map(|t| Tag { drawn: now_at[t.drawn.start]..now_at[t.drawn.end], ..t });
    tags.extend(new_tags.filter(|t| !t.drawn.is_empty()));

    // A line that ends before a repeat sign, or after a staff has run out, still gets a barline.
    if !is_last {
        let closing: Vec<Vec<StaffItem>> = score
            .staves
            .iter()
            .zip(&line.ranges)
            .enumerate()
            .map(|(i, (staff, range))| match staff.items[range.clone()].last() {
                Some(StaffItem::Barline(_)) => Vec::new(),
                _ if shares_staff(&score.staves, i) => Vec::new(),
                _ => vec![StaffItem::Barline(BarlineType::Single)],
            })
            .collect();
        let ranges: Vec<_> = closing.iter().map(|c| 0..c.len()).collect();
        let x = line.right - barline_right(BarlineType::Single);
        let closing = only(closing);
        add(draw(&closing, &self::placements(&closing.staves), &ranges, &vec![vec![x; 2]; ranges.len()]).primitives);
    }

    for primitive in &mut primitives {
        if let DrawPrimitive::Text { size, .. } = primitive {
            if *size < SMALL_TEXT {
                *size *= SMALL_TEXT_SCALE;
            }
        }
    }

    let number = number.map(|n| text(0.0, bar_number_y(&primitives), &n, bar_numbers::PRINT_SIZE, "italic", "left"));
    primitives.extend(number.clone());
    // Above everything else over their staff
    let mut staff_ink = Vec::new();
    let mut rehearsals = Vec::new();
    for (i, staff) in score.staves.iter().enumerate() {
        let mut drawn = opening.get(opening_music.staves[i].clone()).unwrap_or_default().to_vec();
        drawn.extend_from_slice(&music.primitives[music.staves[i].clone()]);
        drawn.extend(number.clone().filter(|_| i == 0));
        let lane = rehearsal::Lane {
            drawn: &drawn,
            items: &staff.items,
            range: openings[i].start..line.ranges[i].end,
            xs: &xs[i],
            edges: (0.0, line.right),
            staff_top: rows.tops[i],
        };
        let mut marks = Tags { staff: i, list: Vec::new() };
        rehearsals.extend(lane.draw(&mut primitives, &mut marks).into_iter().map(|mark| (i, mark)));
        tags.append(&mut marks.list);
        staff_ink.push(drawn);
    }

    let opening_texts = opening_music.texts.into_iter().filter_map(|text| {
        let index = openings[text.staff].sources[text.index]?;
        Some(DrawnText { index, ..text })
    });
    let music = LineMusic {
        ranges: openings.iter().zip(&line.ranges).map(|(o, range)| o.start..range.end).collect(),
        xs: (score.staves.iter().zip(openings).zip(&line.ranges).zip(line.xs.iter().zip(xs)))
            .map(|(((staff, opening), range), (line_xs, xs))| places(staff, opening, range, line_xs, xs))
            .collect(),
        right: line.right,
        staff_ink,
        texts: opening_texts.chain(music.texts).collect(),
        rehearsals,
    };
    System {
        primitives,
        indent: 0.0,
        scale: 1.0,
        ink: (0.0, 0.0),
        names: Vec::new(),
        music,
        tags,
        movables: Vec::new(),
    }
}

/// Where the editor finds the items of a staff on a line. `xs` has those in `range`, and `line_xs`
/// also those in the opening.
fn places(staff: &Staff, opening: &Opening, range: &Range<usize>, line_xs: &[f32], mut xs: Vec<f32>) -> Vec<f32> {
    let signs = opening.items.iter().zip(line_xs);
    let end = signs.map(|(item, &x)| item_span(Some(item), x).1).fold(0.0, f32::max);
    // Items before this line end where its opening signs do, as if the music went on from there.
    let barline_end = item_span(Some(&StaffItem::Barline(BarlineType::Single)), 0.0).1;
    xs[..range.start].fill(end - barline_end);
    for (source, &x) in opening.sources.iter().zip(line_xs) {
        if let Some(index) = source {
            xs[*index] = x;
        }
    }
    if range.end == staff.items.len() {
        xs[range.end] = line_xs[line_xs.len() - 1];
    }
    xs
}

fn staff_names(staves: &[Staff], indent: f32) -> Vec<NameLabel> {
    let gap = name_gap(staves);
    let label = |(name, what, middle): (&str, Labeled, f32)| {
        let size = fitting_size(name, STAFF_NAME_SIZE, indent - gap);
        NameLabel {
            what,
            text: name.to_string(),
            drawn: name.to_string(),
            x: -gap,
            y: middle + size * 0.33,
            size,
            font: "serif".to_string(),
            align: "right".to_string(),
        }
    };
    staff_labels(staves).into_iter().map(label).collect()
}

/// Highest and lowest point that the primitives reach.
fn ink_extent(primitives: &[DrawPrimitive]) -> (f32, f32) {
    primitives
        .iter()
        .map(|p| match p {
            DrawPrimitive::Line { y1, y2, .. } => (y1.min(*y2), y1.max(*y2)),
            DrawPrimitive::Rect { y, h, .. } => (*y, y + h),
            DrawPrimitive::Ellipse { cy, ry, .. } => (cy - ry, cy + ry),
            DrawPrimitive::ArcCurve { y1, cy, y2, .. } => {
                let middle = (y1 + 2.0 * cy + y2) / 4.0;
                (y1.min(*y2).min(middle), y1.max(*y2).max(middle))
            }
            DrawPrimitive::Text { y, text, size, font, .. } if font == "smufl" => {
                let space = size / 4.0;
                match text.chars().next() {
                    Some('\u{E050}'..='\u{E05B}') => (y - 4.5 * space, y + 2.7 * space), // G clefs
                    Some('\u{E047}' | '\u{E048}') => (y - 3.7 * space, y + 0.7 * space), // segno, coda
                    Some('\u{E4C0}') => (y - 1.8 * space, *y), // fermata
                    _ => (y - space, y + space),
                }
            }
            DrawPrimitive::Text { y, size, .. } => (y - size * 0.8, y + size * 0.25),
            DrawPrimitive::NoteStem { y_start, y_end, .. } => {
                (y_start.min(*y_end), y_start.max(*y_end))
            }
            DrawPrimitive::Beam { y1, y2, .. } => (y1.min(*y2), y1.max(*y2)),
            DrawPrimitive::Brace { top, bottom, .. } => (*top, *bottom),
        })
        .fold((0.0, 4.0 * STAFF_LINE_SPACING), |(top, bottom), (a, b)| {
            (f32::min(top, a), f32::max(bottom, b))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BeamMode, ClefType, Duration, DurationBase, NoteEvent};

    const BAR: StaffItem = StaffItem::Barline(BarlineType::Single);

    /// The whole score at the common size.
    fn paginate(score: &Score, title: &str, paper: PaperSize) -> PrintLayout {
        super::paginate(score, title, None, &options(paper, COMMON_STAFF_MM))
    }

    fn options(paper: PaperSize, staff_mm: f32) -> PrintOptions {
        PrintOptions { paper, staff_mm, staves: Vec::new(), bar_number_interval: 0 }
    }

    fn note(base: DurationBase) -> StaffItem {
        StaffItem::Note(NoteEvent {
            pos: 0,
            duration: Duration {
                base,
                ..Default::default()
            },
            ..Default::default()
        })
    }

    #[test]
    fn a_text_at_the_start_of_a_line_is_clear_of_the_notes_and_the_tempo() {
        use crate::texts::StaffText;
        let mut score = Score::new_starter();
        score.staves.truncate(1);
        let mut high = note(DurationBase::Quarter);
        if let StaffItem::Note(note) = &mut high {
            note.pos = 9;
        }
        let words = StaffItem::Text(StaffText::above("a text over all of these notes"));
        score.staves[0].items.extend([words, StaffItem::tempo(90), high.clone(), high]);
        let system = &layout_systems(&score, 700.0, 0)[0];
        let y_of = |found: &dyn Fn(&str, &str) -> bool| {
            let ys = system.primitives.iter().filter_map(|p| match p {
                DrawPrimitive::Text { y, text, font, .. } if found(text, font) => Some(*y),
                _ => None,
            });
            ys.fold(f32::MAX, f32::min)
        };
        let text = y_of(&|_, font| font == "italic");
        assert!(text < y_of(&|text, _| text == "\u{E0A4}") - 6.0);
        assert!(text < y_of(&|text, _| text.contains("90")) - 9.0);
    }

    #[test]
    fn joined_staves_share_a_sign_a_name_and_their_barlines() {
        let mut score = piano(2);
        let first_line = |score: &Score| layout_systems(score, 700.0, 0).remove(0).primitives;
        let gap = |p: &DrawPrimitive| {
            // Vertical lines that begin where the upper staff ends
            matches!(p, DrawPrimitive::Line { x1, x2, y1, .. }
                if x1 == x2 && *x1 > 0.0 && *y1 == 4.0 * STAFF_LINE_SPACING)
        };
        let names = |line: &[DrawPrimitive]| {
            let names = line.iter().filter(|p| matches!(p, DrawPrimitive::Text { font, .. } if font == "serif"));
            names.count()
        };
        score.staves[0].name = "Piano".into();
        score.staves[1].name = "Piano".into();
        let apart = first_line(&score);
        assert_eq!((names(&apart), apart.iter().filter(|p| gap(p)).count()), (2, 0));

        score.staves[1].joined = StaffJoin::Brace;
        let line = first_line(&score);
        let braces = line.iter().filter(|p| matches!(p, DrawPrimitive::Brace { .. })).count();
        assert_eq!((names(&line), braces), (1, 1));
        let shared = line.iter().filter(|p| gap(p)).count();
        assert!(shared >= 2, "{shared}");

        score.staves[1].joined = StaffJoin::Choir;
        let line = first_line(&score);
        assert_eq!((names(&line), line.iter().filter(|p| gap(p)).count()), (1, 0));
        score.staves[1].name = "Organ".into();
        assert_eq!(names(&first_line(&score)), 2);
    }

    /// `bars` bars of quarters over whole notes, in E flat.
    fn piano(bars: usize) -> Score {
        let mut score = Score::new_starter();
        for (staff, base, count) in [(0, DurationBase::Quarter, 4), (1, DurationBase::Whole, 1)] {
            let items = &mut score.staves[staff].items;
            items[1] = StaffItem::KeySignature(-3);
            for _ in 0..bars {
                items.extend(vec![note(base); count]);
                items.push(BAR);
            }
        }
        score
    }

    fn systems(layout: &PrintLayout) -> impl Iterator<Item = &PrintBlock> {
        layout
            .pages
            .iter()
            .flat_map(|p| &p.blocks)
            .filter(|b| b.scale != 1.0)
    }

    fn count_text(block: &PrintBlock, wanted: &str) -> usize {
        let is_wanted = |p: &&DrawPrimitive| matches!(p, DrawPrimitive::Text { text, .. } if text == wanted);
        block.primitives.iter().filter(is_wanted).count()
    }

    fn right_edge(block: &PrintBlock) -> f32 {
        let line_ends = block.primitives.iter().map(|p| match p {
            DrawPrimitive::Line { x2, .. } => *x2,
            _ => 0.0,
        });
        block.x + line_ends.fold(0.0, f32::max) * block.scale
    }

    #[test]
    fn long_scores_fill_lines_and_pages_without_losing_notes() {
        for paper in [PaperSize::Letter, PaperSize::A4] {
            let layout = paginate(&piano(90), "Song", paper);
            assert!(layout.pages.len() > 1);
            let heads: usize = systems(&layout).map(|s| count_text(s, "\u{E0A4}")).sum();
            assert_eq!(heads, 90 * 4);
            let lines: Vec<_> = systems(&layout).collect();
            for line in &lines {
                assert_eq!(count_text(line, "\u{E050}"), 1); // treble clef
                assert_eq!(count_text(line, "\u{E062}"), 1); // bass clef
                assert_eq!(count_text(line, "\u{E260}"), 6); // three flats per staff
            }
            assert_eq!(count_text(lines[0], "\u{E084}"), 4); // 4/4 only at the start
            assert_eq!(count_text(lines[1], "\u{E084}"), 0);
            for line in &lines[..lines.len() - 1] {
                assert!((right_edge(line) - (layout.width - MARGIN)).abs() < 0.5);
            }
            for page in &layout.pages {
                for block in page.blocks.iter().filter(|b| b.scale != 1.0) {
                    let (top, bottom) = ink_extent(&block.primitives);
                    assert!(block.y + top * block.scale >= MARGIN - 0.1);
                    assert!(block.y + bottom * block.scale <= layout.height - MARGIN - FOOTER + 0.1);
                }
            }
        }
    }

    #[test]
    fn lines_only_break_where_every_staff_has_a_barline() {
        let mut score = piano(3);
        assert_eq!(possible_breaks(&score.staves).len(), 4);
        // Without its first barline, the lower staff has nowhere to break there.
        score.staves[1].items.remove(4);
        assert_eq!(possible_breaks(&score.staves).len(), 3);
        // A staff that has ended doesn't stop the others from breaking.
        score.staves[1].items.truncate(3);
        assert_eq!(possible_breaks(&score.staves).len(), 4);
    }

    #[test]
    fn a_line_break_starts_a_new_line() {
        let mut score = piano(3);
        let lines = |score: &Score| systems(&paginate(score, "", PaperSize::Letter)).count();
        let before = lines(&score);
        crate::line_breaks::set(&mut score, &mut Default::default(), &[1, 2].into());
        assert_eq!(lines(&score), before + 2);
    }

    #[test]
    fn a_miscounted_bar_does_not_stop_lines_from_breaking() {
        let mut score = piano(60);
        score.staves[0].items.insert(3, note(DurationBase::Quarter)); // never in step again
        let layout = paginate(&score, "", PaperSize::A4);
        let lines: Vec<_> = systems(&layout).collect();
        assert!(lines.len() > 5);
        assert!(lines.iter().all(|l| (l.scale - scale_for(COMMON_STAFF_MM)).abs() < 0.001));
        let heads: usize = lines.iter().map(|s| count_text(s, "\u{E0A4}")).sum();
        assert_eq!(heads, 60 * 4 + 1);
    }

    #[test]
    fn beams_across_a_barline_are_not_broken() {
        let mut score = piano(0);
        score.staves.truncate(1);
        let mut joined = note(DurationBase::Eighth);
        joined.set_beam_mode(BeamMode::Join);
        score.staves[0].items.extend([
            note(DurationBase::Eighth),
            BAR,
            joined,
            BAR,
            note(DurationBase::Quarter),
        ]);
        assert_eq!(possible_breaks(&score.staves), vec![vec![0], vec![7], vec![8]]);
    }

    #[test]
    fn repeats_and_changes_move_to_the_new_line() {
        let repeat = StaffItem::Barline(BarlineType::RepeatStart);
        let mut score = piano(2);
        let items = &mut score.staves[0].items;
        items.splice(
            8..8,
            [StaffItem::Clef(ClefType::Alto), repeat.clone(), StaffItem::KeySignature(2)],
        );
        score.staves.truncate(1);
        let cuts = possible_breaks(&score.staves);
        assert_eq!(cuts, vec![vec![0], vec![8], vec![16]]);
        let start = opening(&score.staves[0], 8);
        let expected = [StaffItem::Clef(ClefType::Alto), StaffItem::KeySignature(2), repeat];
        assert_eq!(start.items, expected);
        assert_eq!(start.resume, 11);
        assert_eq!(bar_numbers::number_at(&score.staves[0].items, start.resume), 2);
    }

    #[test]
    fn grace_notes_at_the_start_of_a_line_stay_with_the_music() {
        let mut score = piano(2);
        let grace = StaffItem::Note(NoteEvent { grace: true, ..Default::default() });
        score.staves[0].items.insert(8, grace);
        assert_eq!(possible_breaks(&score.staves)[1], vec![8, 5]);
        assert_eq!(opening(&score.staves[0], 8).resume, 8);
    }

    #[test]
    fn unusual_scores_still_fit() {
        // One endless bar, a staff per instrument of an orchestra, and nothing at all.
        let mut endless = piano(0);
        endless.staves[0].items.extend(vec![note(DurationBase::Quarter); 200]);
        let layout = paginate(&endless, "", PaperSize::A4);
        assert!(systems(&layout).all(|s| right_edge(s) <= layout.width - MARGIN + 0.5));

        let mut orchestra = piano(20);
        orchestra.staves = vec![orchestra.staves[0].clone(); 24];
        let layout = paginate(&orchestra, "Symphony", PaperSize::Letter);
        assert!(layout.pages.iter().all(|p| p.blocks.len() > 1));
        for block in systems(&layout) {
            let bottom = block.y + ink_extent(&block.primitives).1 * block.scale;
            assert!(bottom <= layout.height - MARGIN);
        }

        assert_eq!(paginate(&Score::new_starter(), "", PaperSize::A4).pages.len(), 1);
        let mut empty = Score::new_starter();
        empty.staves.clear();
        assert_eq!(paginate(&empty, "", PaperSize::A4).pages.len(), 1);
    }

    #[test]
    fn staff_size_decides_how_much_fits() {
        let score = piano(90);
        let print = |staff_mm| super::paginate(&score, "Song", None, &options(PaperSize::A4, staff_mm));
        let (small, large) = (print(5.0), print(9.0));
        assert!(small.pages.len() < large.pages.len());
        for (layout, mm) in [(&small, 5.0), (&large, 9.0)] {
            assert!((layout.staff_mm - mm).abs() < 0.01);
            let points = 4.0 * STAFF_LINE_SPACING * systems(layout).next().unwrap().scale;
            assert!((points - mm * 72.0 / 25.4).abs() < 0.01);
            let heads: usize = systems(layout).map(|s| count_text(s, "\u{E0A4}")).sum();
            assert_eq!(heads, 90 * 4);
            assert!(systems(layout).all(|s| right_edge(s) <= layout.width - MARGIN + 0.5));
        }

        let mut orchestra = piano(4);
        orchestra.staves = vec![orchestra.staves[0].clone(); 24];
        let layout = super::paginate(&orchestra, "", None, &options(PaperSize::A4, 9.0));
        assert!(layout.staff_mm < 9.0); // says that it had to be smaller
    }

    #[test]
    fn a_part_prints_alone_under_its_name() {
        let score = piano(300);
        let mut options = PrintOptions { staves: vec![1], ..options(PaperSize::A4, 7.0) };
        let (layout, part) = print_pages(&score, "Song", &options).unwrap();
        assert_eq!(part.as_deref(), Some("Bass"));
        assert_eq!(count_text(&layout.pages[0].blocks[0], "Bass"), 1);
        assert!(layout.pages.len() > 1);
        assert_eq!(count_text(&layout.pages[1].blocks[0], "Bass \u{2013} 2"), 1);
        for line in systems(&layout) {
            assert_eq!(count_text(line, "\u{E050}") + count_text(line, "Bass"), 0);
            assert_eq!(count_text(line, "\u{E062}"), 1);
        }
        assert_eq!(systems(&layout).next().unwrap().x, MARGIN); // no room left for names

        options.staves = vec![2];
        assert!(print_pages(&score, "Song", &options).is_err());
        options.staves.clear();
        assert_eq!(print_pages(&score, "Song", &options).unwrap().1, None);
        options.staff_mm = 0.0;
        assert!(print_pages(&score, "Song", &options).is_err());
    }

    #[test]
    fn bar_numbers_clear_a_continued_ending() {
        let mut score = piano(40);
        let end = score.staves[0].items.len() - 1;
        score.staves[0].items[end] = StaffItem::Barline(BarlineType::RepeatEnd);
        let ending = StaffItem::Ending(crate::endings::EndingPasses::from_numbers([1]));
        score.staves[0].items.insert(8, ending);
        let layout = paginate(&score, "", PaperSize::A4);
        let second = systems(&layout).nth(1).unwrap();
        let bracket = second.primitives.iter().find_map(|p| match p {
            DrawPrimitive::Line { x1, y1, y2, .. } if *x1 == 0.0 && y1 == y2 && *y1 < 0.0 => Some(*y1),
            _ => None,
        });
        let number = second.primitives.iter().find_map(|p| match p {
            DrawPrimitive::Text { y, font, .. } if font == "italic" => Some(*y),
            _ => None,
        });
        assert!(number.unwrap() < bracket.unwrap());
    }

    #[test]
    fn untitled_scores_print_their_file_name() {
        let mut score = Score::new_starter();
        assert_eq!(printed_title(&score, Some("/music/Waltz.musicxml")), "Waltz");
        assert_eq!(printed_title(&score, None), "Untitled Score");
        score.metadata.title = "Minuet".to_string();
        assert_eq!(printed_title(&score, Some("/music/Waltz.musicxml")), "Minuet");
    }

    /// Writes what the frontend gets for a score, to look at pages without the desktop app:
    /// `KC_SCORE=song.musicxml KC_OUT=/tmp/job.json cargo test write_print_job -- --ignored`
    /// `KC_OPTIONS` takes other options than the ones below, also as JSON.
    #[test]
    #[ignore = "needs a score file"]
    fn write_print_job() {
        let path = std::env::var("KC_SCORE").unwrap();
        let options = std::env::var("KC_OPTIONS")
            .unwrap_or_else(|_| r#"{"paper":"A4","staff_mm":7,"staves":[]}"#.to_string());
        let score = crate::document::load_document(&path).unwrap().score;
        let title = printed_title(&score, Some(&path));
        let mut options: PrintOptions = serde_json::from_str(&options).unwrap();
        options.bar_number_interval = std::env::var("KC_BAR_NUMBERS").map_or(0, |n| n.parse().unwrap());
        let (layout, part) = print_pages(&score, &title, &options).unwrap();
        let job = serde_json::json!({ "title": title, "part": part, "layout": layout });
        let json = serde_json::json!({ "job": job, "parts": list_parts(&score) });
        std::fs::write(std::env::var("KC_OUT").unwrap(), json.to_string()).unwrap();
    }
}
