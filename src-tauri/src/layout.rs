use std::collections::HashMap;
use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::arrange::{Movable, Part, Tag, Tags};
use crate::bar_numbers::draw_bar_numbers;
use crate::beaming::{layout_beams, note_scale, BeamedStem, BEAM_THICKNESS, GRACE_SCALE};
use crate::editor::EditorState;
use crate::endings::{ending_spans, EndingSpan};
use crate::dynamics::draw_dynamics;
use crate::fermatas::{arc_extent, draw_fermatas, ink_top, marks_end};
use crate::caret;
use crate::hairpins;
use crate::jumps::draw_marks;
use crate::lyric_entry::shown_text;
use crate::lyrics::{draw_lyrics, extra_room_on_top, StaffRows, VERSE_GAP};
use crate::model::{
    Accidental, Articulations, BarlineType, ClefType, Duration, DurationBase, NoteEvent, Score,
    StaffItem, StaffJoin, TempoMark,
};
use crate::page_view::{self, PageMap};
use crate::pagination::SMALL_TEXT_SCALE;
use crate::playback::{Timeline, TrackStep};
use crate::spacing::{grace_head_offset, miscounted_bars};
use crate::signatures::key_signature_marks;
use crate::multi_rests;
use crate::slurs::{draw_slurs, NoteInk};
use crate::staff_groups;
use crate::rehearsal::{self, DrawnMark};
use crate::texts::{self, draw_texts, ink_bottom, DrawnText, StaffText};
use crate::tuplets;
use crate::voices::{group, groups, placements, shares_staff, Placement};

pub const STAFF_LINE_SPACING: f32 = 12.0; // Distance between adjacent staff lines (1 staff space)
pub const STEP_Y: f32 = STAFF_LINE_SPACING / 2.0; // One diatonic step (line or space)
pub const STAFF_GAP: f32 = 112.0; // Least vertical distance between staff top lines
pub(crate) const NOTEHEAD_HALF_WIDTH: f32 = 7.5;
pub const SMUF_EM: f32 = STAFF_LINE_SPACING * 4.0; // SMuFL standard: 1em = 4 staff spaces (48px)

/// Rough width of a character in a tempo mark.
const TEMPO_CHAR_WIDTH: f32 = 7.0;
const TEMPO_SIZE: f32 = 12.0;
/// Clear space between a tempo mark and what is under it.
pub(crate) const TEMPO_GAP: f32 = 7.0;
/// What each line of tempo marks takes.
pub(crate) const TEMPO_ROW: f32 = TEMPO_SIZE * SMALL_TEXT_SCALE + TEMPO_GAP;

// Canonical SMuFL codepoints (Bravura / Leland / Petaluma compatible)
const G_CLEF: &str = "\u{E050}";
const C_CLEF: &str = "\u{E05C}";
const F_CLEF: &str = "\u{E062}";
const PERC_CLEF: &str = "\u{E069}";

const NOTEHEAD_WHOLE: &str = "\u{E0A2}";
const NOTEHEAD_HALF: &str = "\u{E0A3}";
const NOTEHEAD_BLACK: &str = "\u{E0A4}";
const BRACKET_TOP: &str = "\u{E003}";
const BRACKET_BOTTOM: &str = "\u{E004}";

const ACC_FLAT: &str = "\u{E260}";
const ACC_NATURAL: &str = "\u{E261}";
const ACC_SHARP: &str = "\u{E262}";
const ACC_DOUBLE_SHARP: &str = "\u{E263}";
const ACC_DOUBLE_FLAT: &str = "\u{E264}";

const AUG_DOT: &str = "\u{E1E7}";

const REST_WHOLE: &str = "\u{E4E3}";
const REST_HALF: &str = "\u{E4E4}";
const REST_QUARTER: &str = "\u{E4E5}";
const REST_8TH: &str = "\u{E4E6}";
const REST_16TH: &str = "\u{E4E7}";
const REST_32ND: &str = "\u{E4E8}";
const REST_64TH: &str = "\u{E4E9}";

const ART_ACCENT_ABOVE: &str = "\u{E4A0}";
const ART_ACCENT_BELOW: &str = "\u{E4A1}";
const ART_STACCATO_ABOVE: &str = "\u{E4A2}";
const ART_STACCATO_BELOW: &str = "\u{E4A3}";
const ART_TENUTO_ABOVE: &str = "\u{E4A4}";
const ART_TENUTO_BELOW: &str = "\u{E4A5}";


/// Compact draw scene sent from Rust to the HTML5 Canvas renderer.
/// Uses semantic color roles so themes & palettes swap instantaneously on the frontend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutScene {
    pub width: f32,
    pub height: f32,
    /// How large the scene is shown when it isn't zoomed.
    pub scale: f32,
    /// The sheets of paper in page view. Without any, the scene is one sheet.
    pub pages: Vec<PageBox>,
    pub staff_space: f32,
    pub primitives: Vec<DrawPrimitive>,
    /// Marks at the start of bars with the wrong number of beats. Kept apart so the user can
    /// hide them.
    pub bar_warnings: Vec<DrawPrimitive>,
    /// Where words are being typed, if they are.
    pub lyric_field: Option<LyricField>,
    /// The part of the page to keep in view.
    pub cursor: CursorBox,
    /// The blinking line between two notes, when notes can be entered there.
    pub caret: Option<Caret>,
    /// The texts that can be changed where they are, by double-clicking them.
    pub names: Vec<NameLabel>,
    /// The text above and the one below the staff at the cursor. Empty where there is none yet.
    pub text_at_cursor: Vec<NameLabel>,
    /// The rehearsal mark of the cursor's bar, empty where there is none yet.
    pub rehearsal_at_cursor: Option<NameLabel>,
    /// What can be moved, while the page is arranged by hand.
    pub movables: Vec<Movable>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PageBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Caret {
    pub x: f32,
    pub y: f32,
    pub height: f32,
}

/// What a `NameLabel` names.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Labeled {
    Title,
    /// Number of the staff as in `SetupChange::RenameStaff`.
    Staff { staff: usize },
    /// The one name for all staves of a group, in page view. Has the number of the first of them.
    Group { staff: usize },
    /// A text on the staff, as in `EditorCommand::SetText`, with its baseline on either side.
    Text { staff: usize, index: usize, below: bool, above_y: f32, below_y: f32 },
    /// The rehearsal mark of a bar, counted from 0.
    Rehearsal { bar: usize },
}

/// The score's title, the name of a staff or a text on it, also when it is empty and nothing is
/// drawn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NameLabel {
    pub what: Labeled,
    pub text: String,
    /// The text as it looks on the page.
    pub drawn: String,
    pub x: f32,
    /// Baseline of the text.
    pub y: f32,
    pub size: f32,
    pub font: String,
    /// Which end of the text is at `x`: `"left"`, `"center"` or `"right"`.
    pub align: String,
}

impl NameLabel {
    pub(crate) fn draw(&self, color: &str) -> DrawPrimitive {
        DrawPrimitive::Text {
            x: self.x,
            y: self.y,
            text: self.drawn.clone(),
            size: self.size,
            color: color.to_string(),
            font: self.font.clone(),
            align: self.align.clone(),
        }
    }
}

/// The staff at the cursor, with some room around it.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct CursorBox {
    /// Center of the cursor.
    pub x: f32,
    pub y: f32,
    pub height: f32,
}

/// The syllable being edited, for a text field on top of the drawing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LyricField {
    pub verse: u8,
    pub text: String,
    /// Center of the text.
    pub x: f32,
    /// Baseline of the text.
    pub y: f32,
}

/// Low-level, renderer-agnostic drawing primitives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum DrawPrimitive {
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        color: String,
        width: f32,
    },
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        fill: Option<String>,
        stroke: Option<String>,
    },
    Ellipse {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        rotation: f32,
        fill: Option<String>,
        stroke: Option<String>,
        stroke_width: f32,
    },
    ArcCurve {
        x1: f32,
        y1: f32,
        cx: f32,
        cy: f32,
        x2: f32,
        y2: f32,
        color: String,
        width: f32,
    },
    Text {
        x: f32,
        y: f32,
        text: String,
        size: f32,
        color: String,
        /// Semantic font role: `"smufl"`, `"title"`, `"ui"`, `"italic"`.
        font: String,
        align: String,
    },
    /// Notehead + stem anchor helper so stems & flags snap to the active SMuFL font's metrics.
    NoteStem {
        notehead_x: f32,
        y_start: f32,
        y_end: f32,
        up: bool,
        flag_count: u8,
        color: String,
        /// Size of the note relative to a normal one, which moves the stem anchor with it.
        scale: f32,
    },
    /// Curly brace that opens to the right, where its ends are at `x`.
    Brace {
        x: f32,
        top: f32,
        bottom: f32,
        width: f32,
        color: String,
    },
    /// Beam between two stems. `x1`/`x2` are notehead origins and `y1`/`y2` the edge farthest
    /// from the noteheads; the renderer adds the active SMuFL font's stem anchor.
    Beam {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        up: bool,
        thickness: f32,
        color: String,
        /// As for `NoteStem`.
        scale: f32,
    },
}

/// Where and when to draw the playhead on one staff.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayheadTrack {
    pub height: f32,
    /// Notes, chords, and rests in the order they are performed.
    pub steps: Vec<PlayheadStep>,
    pub end_seconds: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PlayheadStep {
    pub seconds: f64,
    /// Center of the notehead or rest.
    pub x: f32,
    /// Top of the playhead.
    pub y: f32,
}

/// Left edge of the first item on every staff.
pub(crate) fn first_item_x(score: &Score) -> f32 {
    score.metadata.margin_left + 16.0
}

/// Room for the composer below the title, and as much again for the lyricist.
const COMPOSER_HEIGHT: f32 = 22.0;

fn credits_height(score: &Score) -> f32 {
    let credits = [&score.metadata.composer, &score.metadata.lyricist];
    credits.iter().filter(|c| !c.trim().is_empty()).count() as f32 * COMPOSER_HEIGHT
}

pub(crate) fn first_staff_top(score: &Score) -> f32 {
    score.metadata.margin_top + 56.0 + credits_height(score) + extra_room_on_top(&score.staves)
}

/// Pairs a compiled timeline with positions on the page. Staves can be at different places in a
/// repeat, so each has its own playhead, which its voices share. `place` has the item of `score`
/// for one in the timeline, and how far from its center the playhead is.
pub(crate) fn build_playhead(
    score: &Score,
    map: &PageMap,
    timeline: &Timeline,
    place: impl Fn(usize, usize) -> (usize, f32),
) -> Vec<PlayheadTrack> {
    let step = |staff: usize, top: f32, s: &TrackStep| {
        let (item, dx) = place(staff, s.item_index);
        let line = &map.lines[map.line_of(staff, item)];
        let x = head_center(score.staves[staff].items.get(item), line.xs[staff][item]) + dx;
        let (x, y) = line.on_page(x, line.top_y + top - 12.0);
        PlayheadStep { seconds: s.seconds, x, y }
    };
    let voices = groups(&score.staves).into_iter();
    voices
        .map(|voices| {
            // One playhead goes along with whichever voice moves on.
            let tracks = || voices.clone().filter_map(|i| Some((i, timeline.tracks.get(i)?)));
            let top = map.rows.tops[voices.start];
            let mut steps: Vec<PlayheadStep> =
                tracks().flat_map(|(i, track)| track.steps.iter().map(move |s| (i, s))).map(|(i, s)| step(i, top, s)).collect();
            steps.sort_by(|a, b| a.seconds.total_cmp(&b.seconds));
            steps.dedup_by(|b, a| (b.seconds - a.seconds).abs() < 1e-6);
            PlayheadTrack {
                height: 4.0 * STAFF_LINE_SPACING + 24.0,
                steps,
                end_seconds: tracks().map(|(_, t)| t.end_seconds).fold(0.0, f64::max),
            }
        })
        .collect()
}

/// Center of the notehead or rest drawn for an item at `x`; `None` is the trailing slot.
pub(crate) fn head_center(item: Option<&StaffItem>, x: f32) -> f32 {
    match item {
        Some(item) if item.is_grace() => {
            x + grace_head_offset(item) + NOTEHEAD_HALF_WIDTH * GRACE_SCALE
        }
        Some(item) if item.multi_rest().is_some() => x + multi_rests::LENGTH * 0.5,
        _ => x + 16.0,
    }
}

/// Left and right edge of an item at `x`, for selecting it; `None` is the trailing slot.
pub(crate) fn item_span(item: Option<&StaffItem>, x: f32) -> (f32, f32) {
    let width = match item {
        Some(item) if item.multi_rest().is_some() => multi_rests::LENGTH,
        Some(StaffItem::Barline(_)) => return (x + 4.0, x + 12.0),
        Some(StaffItem::Clef(_)) => 32.0,
        Some(StaffItem::KeySignature(fifths)) => f32::from(fifths.unsigned_abs()) * 11.0,
        Some(StaffItem::TimeSignature { .. }) => 20.0,
        Some(
            StaffItem::Tempo(_)
            | StaffItem::Ending(_)
            | StaffItem::Dynamic(_)
            | StaffItem::Text(_)
            | StaffItem::Fermata
            | StaffItem::LineBreak
            | StaffItem::Rehearsal(_),
        ) => 0.0,
        Some(StaffItem::Flow(_)) => 14.0,
        Some(StaffItem::Note(_) | StaffItem::Chord(_) | StaffItem::Rest(_) | StaffItem::Space(_)) | None => {
            let center = head_center(item, x);
            return (center - 9.0, center + 9.0);
        }
    };
    (x, x + width)
}

fn notehead(base: DurationBase) -> &'static str {
    match base {
        DurationBase::Whole => NOTEHEAD_WHOLE,
        DurationBase::Half => NOTEHEAD_HALF,
        _ => NOTEHEAD_BLACK,
    }
}

/// Left edge of the notehead of an item at `x`.
fn head_left(item: &StaffItem, x: f32) -> f32 {
    let scale = note_scale(item.notes());
    head_center(Some(item), x) - NOTEHEAD_HALF_WIDTH * scale
}

fn time_sig_glyphs(n: u16) -> String {
    n.to_string()
        .chars()
        .filter_map(|c| c.to_digit(10))
        .filter_map(|d| char::from_u32(0xE080 + d))
        .collect()
}

fn accidental_glyph(acc: Accidental) -> &'static str {
    match acc {
        Accidental::DoubleFlat => ACC_DOUBLE_FLAT,
        Accidental::Flat => ACC_FLAT,
        Accidental::Natural => ACC_NATURAL,
        Accidental::Sharp => ACC_SHARP,
        Accidental::DoubleSharp => ACC_DOUBLE_SHARP,
    }
}

pub fn build_layout(editor: &EditorState) -> LayoutScene {
    editor.draw_shown(|editor| {
        editor.draw_page(|editor| match editor.page_view {
            Some(setup) => page_view::draw(editor, setup),
            None => draw_strip(editor),
        })
    })
}

/// The whole score on one line.
fn draw_strip(editor: &EditorState) -> LayoutScene {
    let score = &editor.score;
    let margin_left = score.metadata.margin_left;
    let margin_right = score.metadata.margin_right;
    let top_y = first_staff_top(score);

    let mut primitives = Vec::new();
    // The staves fill the window, also before there is enough music for it.
    let mut max_x = editor.view_width;

    // Score title
    let title = NameLabel {
        what: Labeled::Title,
        text: score.metadata.title.clone(),
        drawn: score.metadata.title.clone(),
        x: margin_left,
        y: score.metadata.margin_top,
        size: 26.0,
        font: "title".to_string(),
        align: "left".to_string(),
    };
    primitives.push(title.draw("ink"));
    let mut names = vec![title];

    let composer = score.metadata.composer.trim();
    if !composer.is_empty() {
        primitives.push(DrawPrimitive::Text {
            x: margin_left,
            y: score.metadata.margin_top + COMPOSER_HEIGHT,
            text: composer.to_string(),
            size: 14.0,
            color: "muted".to_string(),
            font: "serif".to_string(),
            align: "left".to_string(),
        });
    }

    let lyricist = score.metadata.lyricist.trim();
    if !lyricist.is_empty() {
        primitives.push(DrawPrimitive::Text {
            x: margin_left,
            y: score.metadata.margin_top + credits_height(score),
            text: format!("Words: {lyricist}"),
            size: 14.0,
            color: "muted".to_string(),
            font: "serif".to_string(),
            align: "left".to_string(),
        });
    }

    // Compute x positions for the whole system first so total sheet width is known
    let mut map = PageMap::strip(score);
    let staff_xs = map.lines[0].xs.clone();
    for end_x in staff_xs.iter().filter_map(|xs| xs.last()) {
        max_x = max_x.max(end_x + margin_right + 120.0);
    }
    for (staff, xs) in score.staves.iter().zip(&staff_xs) {
        for (i, item) in staff.items.iter().enumerate() {
            if let StaffItem::Text(text) = item {
                let end = texts::left_edge(&staff.items, xs, i) + texts::width(&text.text);
                max_x = max_x.max(end + margin_right);
            }
        }
    }

    let line_end_x = max_x - margin_right;
    map.lines[0].right = line_end_x;
    let (line, rows) = (&map.lines[0], &map.rows);
    let height = (top_y + rows.end + 64.0).max(460.0);

    let music = draw_music(
        score,
        &SystemSlice {
            item_ranges: &line.ranges,
            item_xs: &line.xs,
            top_y,
            rows,
            placements: &placements(&score.staves),
            left: margin_left,
            right: line_end_x,
            fillers_of: Some(editor.cursor.staff_index),
            on_paper: false,
            bar_number_interval: editor.bar_number_interval,
        },
    );
    let ink: Vec<&[DrawPrimitive]> = music.staves.iter().map(|range| &music.primitives[range.clone()]).collect();
    let mut boxes = Vec::new();
    let mut rehearsals = Vec::new();
    for (index, staff) in score.staves.iter().enumerate() {
        let lane = rehearsal::Lane {
            drawn: ink[index],
            items: &staff.items,
            range: 0..staff.items.len(),
            xs: &line.xs[index],
            edges: (margin_left, line_end_x),
            staff_top: top_y + rows.tops[index],
        };
        rehearsals.extend(lane.draw(&mut boxes, &mut Tags::default()).into_iter().map(|mark| (index, mark)));
    }
    let drawn = DrawnLine { map: &map, number: 0, ink, texts: &music.texts, rehearsals: &rehearsals };
    let overlay = draw_overlay(editor, &drawn);
    primitives.extend(overlay.behind);
    primitives.extend(music.primitives.iter().cloned());
    primitives.extend(boxes);

    for (staff_idx, staff) in score.staves.iter().enumerate() {
        let staff_top = top_y + rows.tops[staff_idx];
        // Staff name label
        if !shares_staff(&score.staves, staff_idx) {
            let below = score.staves.get(group(&score.staves, staff_idx).end).map(|s| s.joined);
            let under_bracket_tip = staff.joined == StaffJoin::Apart
                && matches!(below, Some(StaffJoin::Bracket | StaffJoin::Choir));
            let y = staff_top - if under_bracket_tip { 24.0 } else { 16.0 };
            // Above the clef, and the words over the start of the staff
            let end = margin_left + staff.name.chars().count() as f32 * 8.5;
            let drawn = drawn.ink[staff_idx];
            let clef = drawn.iter().find(|p| matches!(p, DrawPrimitive::Text { font, .. } if font == "smufl"));
            let clef_top = clef.and_then(|clef| ink_top(std::slice::from_ref(clef), margin_left, end));
            let mut y = clef_top.map_or(y, |top| y.min(top - 4.0));
            let marks = rehearsals.iter().filter(|(staff, m)| *staff == staff_idx && m.left() < end);
            let marks = marks.map(|(_, m)| (m.y - rehearsal::BOX_ABOVE - 3.0, m.y + rehearsal::BOX_BELOW + 9.0));
            let words = drawn.iter().filter_map(|p| match p {
                DrawPrimitive::Text { x, y, size, font, .. } if font != "smufl" && *x < end && *y < staff_top => {
                    Some((*y - *size, *y + 12.0))
                }
                // The number of a rest for several bars, which `y` is the middle of
                DrawPrimitive::Text { x, y, text, .. }
                    if *x < end + 14.0 && *y < staff_top && text.starts_with(|c| ('\u{E080}'..='\u{E089}').contains(&c)) =>
                {
                    Some((y - STAFF_LINE_SPACING, y + STAFF_LINE_SPACING + 12.0))
                }
                _ => None,
            });
            let mut words: Vec<(f32, f32)> = words.chain(marks).collect();
            words.sort_by(|a, b| b.0.total_cmp(&a.0));
            for (above, below) in words {
                if (above..below).contains(&y) {
                    y = above;
                }
            }
            let name = NameLabel {
                what: Labeled::Staff { staff: names.len() - 1 }, // the title comes first
                text: staff.name.clone(),
                drawn: staff.name.to_uppercase(),
                x: margin_left,
                y,
                size: 10.5,
                font: "ui".to_string(),
                align: "left".to_string(),
            };
            primitives.push(name.draw("muted"));
            names.push(name);
        }
    }
    primitives.extend(overlay.on_top);

    names.extend(overlay.texts);
    names.extend(overlay.rehearsals);
    LayoutScene {
        width: max_x,
        height,
        scale: 1.0,
        pages: Vec::new(),
        staff_space: STAFF_LINE_SPACING,
        primitives,
        bar_warnings: overlay.bar_warnings,
        lyric_field: overlay.lyric_field,
        cursor: overlay.cursor.unwrap_or_default(),
        caret: overlay.caret,
        names,
        text_at_cursor: overlay.text_at_cursor,
        rehearsal_at_cursor: overlay.rehearsal_at_cursor,
        movables: Vec::new(),
    }
}

/// A line of music that has been drawn.
pub(crate) struct DrawnLine<'a> {
    pub map: &'a PageMap,
    /// Which of its lines this is.
    pub number: usize,
    /// What is drawn of each staff. Voices on one staff share theirs.
    pub ink: Vec<&'a [DrawPrimitive]>,
    pub texts: &'a [DrawnText],
    /// The rehearsal marks with their staves.
    pub rehearsals: &'a [(usize, DrawnMark)],
}

/// What only the editor shows with a line of music, in the coordinates of the line.
#[derive(Default)]
pub(crate) struct Overlay {
    pub behind: Vec<DrawPrimitive>,
    pub on_top: Vec<DrawPrimitive>,
    pub bar_warnings: Vec<DrawPrimitive>,
    pub texts: Vec<NameLabel>,
    pub rehearsals: Vec<NameLabel>,
    /// These are only there if the cursor is on this line.
    pub lyric_field: Option<LyricField>,
    pub cursor: Option<CursorBox>,
    pub caret: Option<Caret>,
    /// Above and below the staff, both or none.
    pub text_at_cursor: Vec<NameLabel>,
    pub rehearsal_at_cursor: Option<NameLabel>,
}

/// Draws the selection, the cursor and the warnings of a line, and finds the texts on it that can
/// be changed where they are.
pub(crate) fn draw_overlay(editor: &EditorState, drawn: &DrawnLine) -> Overlay {
    let score = &editor.score;
    let DrawnLine { map, number, .. } = *drawn;
    let (line, rows) = (&map.lines[number], &map.rows);
    let (top_y, staff_xs) = (line.top_y, &line.xs);
    let is_here = |staff: usize, index: usize| map.line_of(staff, index) == number;
    let mut out = Overlay::default();

    // Behind the music. Voices on one staff share a frame, or their colors would add up.
    for voices in groups(&score.staves) {
        let spans = voices.clone().filter_map(|staff_idx| {
            let selected = editor.selection.as_ref()?.on_staff(staff_idx)?;
            let here = &line.ranges[staff_idx];
            let range = selected.start.max(here.start)..selected.end.min(here.end);
            if range.is_empty() {
                return None;
            }
            let items = &score.staves[staff_idx].items;
            let span = |i: usize| item_span(items.get(i), staff_xs[staff_idx][i]);
            // Wedge marks have no place of their own.
            let last = hairpins::item_before(items, range.end).unwrap_or(range.start).max(range.start);
            Some((span(hairpins::skip_marks(items, range.start)).0 - 5.0, span(last).1 + 5.0))
        });
        let Some((left, right)) = spans.reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))) else {
            continue;
        };
        out.behind.push(DrawPrimitive::Rect {
            x: left,
            y: top_y + rows.tops[voices.start] - 18.0,
            w: right - left,
            h: 4.0 * STAFF_LINE_SPACING + 36.0,
            radius: 4.0,
            fill: Some("selection".to_string()),
            stroke: None,
        });
    }

    // The texts on the staves, and where another one would go
    let label = |staff: usize, index: usize, x: f32, below: bool| {
        let items = &score.staves[staff].items;
        let text = match items.get(index) {
            Some(StaffItem::Text(StaffText { text, .. })) => text.clone(),
            _ => String::new(),
        };
        let staff_top = top_y + rows.tops[staff];
        let ys = (staff_top, staff_top + 4.0 * STAFF_LINE_SPACING);
        let width = texts::width(&text).max(60.0);
        let y = |below| texts::baseline(drawn.ink[staff], x, x + width, ys, below);
        let (above_y, below_y) = (y(false), y(true));
        NameLabel {
            what: Labeled::Text { staff, index, below, above_y, below_y },
            drawn: text.clone(),
            text,
            x,
            y: if below { below_y } else { above_y },
            size: texts::TEXT_SIZE,
            font: "italic".to_string(),
            align: "left".to_string(),
        }
    };
    let text_labels: Vec<NameLabel> = (drawn.texts.iter())
        .map(|drawn| {
            let below = matches!(&score.staves[drawn.staff].items[drawn.index], StaffItem::Text(t) if t.below);
            let mut label = label(drawn.staff, drawn.index, drawn.x, below);
            label.y = drawn.y;
            if let Labeled::Text { above_y, below_y, .. } = &mut label.what {
                *(if below { below_y } else { above_y }) = drawn.y;
            }
            label
        })
        .collect();
    let text_near = |owner: usize, below: bool| {
        let staff = editor.cursor.staff_index;
        let items = &score.staves[staff].items;
        let is_there = |index: usize| {
            let same = |l: &&NameLabel| {
                matches!(l.what, Labeled::Text { staff: s, index: i, .. } if (s, i) == (staff, index))
            };
            text_labels.iter().find(same).cloned()
        };
        let existing = texts::text_of(items, owner, below).and_then(is_there);
        let x = texts::left_edge(items, &staff_xs[staff], owner);
        existing.unwrap_or_else(|| label(staff, owner, x, below))
    };
    let bar = editor.rehearsal_bar();
    let mark_label = |mark: &DrawnMark, text: &str| NameLabel {
        what: Labeled::Rehearsal { bar: mark.bar },
        text: text.to_string(),
        drawn: text.to_string(),
        x: mark.left(),
        y: mark.y,
        size: rehearsal::TEXT_SIZE,
        font: rehearsal::FONT.to_string(),
        align: "left".to_string(),
    };
    out.rehearsals = drawn.rehearsals.iter().map(|(_, mark)| mark_label(mark, &mark.label)).collect();
    let there = out.rehearsals.iter().find(|l| l.what == Labeled::Rehearsal { bar }).cloned();
    // Where one goes that the bar doesn't have yet
    let new_mark = || {
        let (staff, at) = rehearsal::place(&score.staves, bar).filter(|&(staff, at)| is_here(staff, at))?;
        let lane = rehearsal::Lane {
            drawn: drawn.ink[staff],
            items: &score.staves[staff].items,
            range: line.ranges[staff].clone(),
            xs: &staff_xs[staff],
            edges: (line.left, line.right),
            staff_top: top_y + rows.tops[staff],
        };
        let next = rehearsal::suggestion(&rehearsal::of(score), bar);
        Some(mark_label(&lane.locate(at, &next), ""))
    };
    out.rehearsal_at_cursor = there.or_else(new_mark);
    let primitives = &mut out.on_top;

    // The picked note of a chord, drawn over itself in another color
    if let Some((staff, item, head)) = editor.picked_note().filter(|&(staff, item, _)| is_here(staff, item)) {
        let picked = &score.staves[staff].items[item];
        let note = &picked.notes()[head];
        let scale = note_scale(picked.notes());
        let dx = placements(&score.staves)[staff][item].head_dx;
        primitives.push(DrawPrimitive::Text {
            x: head_left(picked, staff_xs[staff][item]) + dx,
            y: top_y + rows.tops[staff] + 2.0 * STAFF_LINE_SPACING - note.pos as f32 * STEP_Y,
            text: notehead(note.duration.base).to_string(),
            size: SMUF_EM * scale,
            color: "accent".to_string(),
            font: "smufl".to_string(),
            align: "left".to_string(),
        });
    }

    for (staff_idx, staff) in score.staves.iter().enumerate() {
        let staff_top = top_y + rows.tops[staff_idx];
        let xs = &staff_xs[staff_idx];
        let here = &line.ranges[staff_idx];
        for opened_by in miscounted_bars(staff) {
            // A barline that ends a line opens the first bar of the next one.
            let first = opened_by.map_or(0, |i| marks_end(&staff.items, i));
            let at_start = first == here.start;
            if !at_start && !opened_by.is_some_and(|i| here.contains(&i) && first < here.end.max(1)) {
                continue;
            }
            let x = match opened_by {
                _ if at_start => line.left + 7.0,
                None => line.left + 7.0,
                // Clear of the repeat dots
                Some(i) if staff.items[i] == StaffItem::Barline(BarlineType::RepeatStart) => {
                    xs[i] + 21.0
                }
                Some(i) => xs[i] + 15.0,
            };
            let mut warning = Vec::new();
            draw_bar_warning(&mut warning, x, staff_top);
            if !out.bar_warnings.contains(&warning[0]) {
                out.bar_warnings.extend(warning); // unless another voice has it already
            }
        }

        for (i, _) in staff.items.iter().enumerate().filter(|(i, item)| here.contains(i) && **item == StaffItem::LineBreak) {
            primitives.push(DrawPrimitive::Text {
                x: xs[i],
                y: staff_top - 8.0,
                text: "\u{21B5}".to_string(),
                size: 14.0,
                color: "muted".to_string(),
                font: "ui".to_string(),
                align: "center".to_string(),
            });
        }
    }

    // Persistent cursor indicator on the active staff
    let staff_idx = editor.cursor.staff_index;
    let staff = &score.staves[staff_idx];
    let xs = &staff_xs[staff_idx];
    let slot = editor.cursor.item_index.min(xs.len() - 1);
    let item = staff.items.get(slot);
    let typing_lyrics = editor.lyric_verse.is_some();
    let on_item = editor.on_sign || typing_lyrics;
    let owner = editor.text_owner();
    if is_here(staff_idx, owner) {
        out.text_at_cursor = [false, true].map(|below| text_near(owner, below)).into();
    }
    out.texts = text_labels;
    if map.line_of_cursor(&staff.items, staff_idx, slot, on_item) != number {
        return out;
    }
    let staff_top = top_y + rows.tops[staff_idx];
    let center_y = staff_top + 2.0 * STAFF_LINE_SPACING; // Line 3 (Pos = 0)
    let staff_bottom = staff_top + 4.0 * STAFF_LINE_SPACING;
    let (cx, half_width) = if editor.on_sign {
        let (left, right) = item_span(item, xs[slot]);
        ((left + right) * 0.5, (right - left) * 0.5 + 4.0)
    } else if typing_lyrics {
        (head_center(item, xs[slot]), 12.0)
    } else {
        (caret::center(&staff.items, xs, slot), 0.0)
    };
    let cy = center_y - (editor.cursor.pos as f32) * STEP_Y;
    out.lyric_field = editor.lyric_verse.map(|verse| LyricField {
        verse,
        text: shown_text(&staff.items, slot, verse),
        x: cx,
        y: top_y + rows.lyrics[staff_idx] + f32::from(verse) * VERSE_GAP,
    });

    out.cursor = Some(CursorBox {
        x: cx,
        y: staff_top.min(cy) - 40.0,
        height: staff_bottom.max(cy) + 40.0 - (staff_top.min(cy) - 40.0),
    });

    // A selection shows by itself where the next command applies.
    if editor.selection.as_ref().is_some_and(|s| !s.is_empty()) {
        if let Some(index) = editor.ghost_in_chord() {
            let chord = &staff.items[index];
            let dx = placements(&score.staves)[staff_idx][index].head_dx;
            let x = head_center(Some(chord), xs[index]) + dx;
            let base = chord.notes()[0].duration.base;
            draw_ghost(&mut out.on_top, x, center_y, editor.cursor.pos, base, chord.is_grace());
        }
        return out;
    }

    // Barlines, clefs and the like are highlighted, and so is the note that gets words.
    if on_item {
        out.on_top.push(DrawPrimitive::Rect {
            x: cx - half_width,
            y: staff_top - 12.0,
            w: 2.0 * half_width,
            h: (staff_bottom - staff_top) + 24.0,
            radius: 6.0,
            fill: Some("accent-soft".to_string()),
            stroke: Some("accent-border".to_string()),
        });
        return out;
    }

    // Long enough to reach the note preview
    let top = (staff_top - 8.0).min(cy - 10.0);
    let bottom = (staff_bottom + 8.0).max(cy + 10.0);
    out.caret = Some(Caret { x: cx, y: top, height: bottom - top });

    let entry = &editor.entry;
    draw_ghost(&mut out.on_top, cx, center_y, editor.cursor.pos, entry.duration.base, entry.grace);
    out
}

/// The note that would be entered at `x`, with its ledger lines outside the staff
fn draw_ghost(out: &mut Vec<DrawPrimitive>, x: f32, center_y: f32, pos: i32, base: DurationBase, grace: bool) {
    draw_ledger_lines(out, x, center_y, pos, "accent-border", 1.0);
    let scale = if grace { GRACE_SCALE } else { 1.0 };
    out.push(DrawPrimitive::Text {
        x: x - NOTEHEAD_HALF_WIDTH * scale,
        y: center_y - pos as f32 * STEP_Y,
        text: notehead(base).to_string(),
        size: SMUF_EM * scale,
        color: "accent-ghost".to_string(),
        font: "smufl".to_string(),
        align: "left".to_string(),
    });
}

/// Part of a score to draw as one system. The editor draws everything as a single system; pages
/// hold several.
pub(crate) struct SystemSlice<'a> {
    /// Items to draw on each staff.
    pub item_ranges: &'a [Range<usize>],
    /// X of every item on each staff plus the trailing slot, also of items outside the range.
    pub item_xs: &'a [Vec<f32>],
    /// Top line of the first staff.
    pub top_y: f32,
    /// From the whole score, not only the part in this slice.
    pub rows: &'a StaffRows,
    /// Of the whole score, too; see `voices::placements`.
    pub placements: &'a [Vec<Placement>],
    pub left: f32,
    pub right: f32,
    /// The entry whose filler rests to show; see `Placement::filler`.
    pub fillers_of: Option<usize>,
    /// Small text is larger on paper.
    pub on_paper: bool,
    /// See `draw_bar_numbers`.
    pub bar_number_interval: u16,
}

pub(crate) struct Music {
    pub primitives: Vec<DrawPrimitive>,
    /// Which of them belong to each entry of the score. Voices on one staff share theirs.
    pub staves: Vec<Range<usize>>,
    pub texts: Vec<DrawnText>,
    pub tags: Vec<Tag>,
}

/// Draws the staff lines and music of one system, without anything that only the editor shows, and
/// without its rehearsal marks, which go above everything else.
pub(crate) fn draw_music(score: &Score, slice: &SystemSlice) -> Music {
    let SystemSlice {
        item_ranges,
        item_xs,
        top_y,
        rows,
        placements,
        left,
        right,
        fillers_of,
        on_paper,
        bar_number_interval,
    } = *slice;
    let mut primitives = Vec::new();
    let mut staves = Vec::new();
    let mut texts = Vec::new();
    let mut tags = Tags::default();

    // Subtle system connector bar joining multiple staves
    if score.staves.len() > 1 {
        let first_top = top_y;
        let last_bottom = top_y + rows.tops[score.staves.len() - 1] + 4.0 * STAFF_LINE_SPACING;
        primitives.push(DrawPrimitive::Line {
            x1: left,
            y1: first_top,
            x2: left,
            y2: last_bottom,
            color: "ink".to_string(),
            width: 1.8,
        });
    }

    draw_group_signs(&mut primitives, score, rows, top_y, left);

    // Where drawing the current staff began, and the barlines of each staff
    let mut drawn = 0;
    let mut bars: Vec<Vec<(f32, BarlineType)>> = Vec::new();
    for (staff_idx, staff) in score.staves.iter().enumerate() {
        let shares_lines = shares_staff(&score.staves, staff_idx);
        tags.staff = staff_idx;
        if !shares_lines {
            drawn = primitives.len();
            bars.push(Vec::new());
        }
        let staff_top = top_y + rows.tops[staff_idx];
        let center_y = staff_top + 2.0 * STAFF_LINE_SPACING; // Line 3 (Pos = 0)
        let staff_bottom = staff_top + 4.0 * STAFF_LINE_SPACING;

        if !shares_lines {
            // 5 crisp staff lines
            for line in 0..5 {
                let ly = staff_top + (line as f32) * STAFF_LINE_SPACING;
                primitives.push(DrawPrimitive::Line {
                    x1: left,
                    y1: ly,
                    x2: right,
                    y2: ly,
                    color: "staff".to_string(),
                    width: 1.0,
                });
            }

            // Opening barline
            primitives.push(DrawPrimitive::Line {
                x1: left,
                y1: staff_top,
                x2: left,
                y2: staff_bottom,
                color: "ink".to_string(),
                width: 1.6,
            });
        }

        let xs = &item_xs[staff_idx];
        let placed = &placements[staff_idx];
        let notehead_xs: Vec<f32> = (staff.items.iter().zip(xs).zip(placed))
            .map(|((item, x), placement)| head_left(item, *x) + placement.head_dx)
            .collect();
        let range = item_ranges[staff_idx].clone();
        let beams = layout_beams(staff, range.clone(), &notehead_xs, placed, center_y);

        // What is drawn of each note, for the slurs to keep clear of
        let mut note_inks: HashMap<usize, NoteInk> = HashMap::new();

        // Draw staff items
        for (item_idx, item) in staff.items.iter().enumerate().take(range.end).skip(range.start) {
            let x = xs[item_idx];
            match item {
                // The first voice shows these for all.
                StaffItem::Clef(_) | StaffItem::KeySignature(_) | StaffItem::TimeSignature { .. }
                    if shares_lines => {}
                StaffItem::Barline(_) if bars.last().is_some_and(|bars| bar_at(bars, x).is_some()) => {}
                StaffItem::Clef(clef) => {
                    // Exact SMuFL baseline alignment:
                    // G clef -> line 2 (staff_top + 3*SP)
                    // F clef -> line 4 (staff_top + 1*SP)
                    // Alto C clef -> line 3 (staff_top + 2*SP)
                    // Tenor C clef -> line 4 (staff_top + 1*SP)
                    let (glyph, gy) = match clef {
                        ClefType::Treble => (G_CLEF, staff_top + 3.0 * STAFF_LINE_SPACING),
                        ClefType::Bass => (F_CLEF, staff_top + 1.0 * STAFF_LINE_SPACING),
                        ClefType::Alto => (C_CLEF, staff_top + 2.0 * STAFF_LINE_SPACING),
                        ClefType::Tenor => (C_CLEF, staff_top + 1.0 * STAFF_LINE_SPACING),
                        ClefType::Percussion => (PERC_CLEF, staff_top + 2.0 * STAFF_LINE_SPACING),
                    };
                    primitives.push(DrawPrimitive::Text {
                        x,
                        y: gy,
                        text: glyph.to_string(),
                        size: SMUF_EM,
                        color: "ink".to_string(),
                        font: "smufl".to_string(),
                        align: "left".to_string(),
                    });
                }
                StaffItem::KeySignature(_) => {
                    let (sign, positions) = key_signature_marks(&staff.items, item_idx);
                    for (i, pos) in positions.iter().enumerate() {
                        primitives.push(DrawPrimitive::Text {
                            x: x + (i as f32) * 11.0,
                            y: center_y - (*pos as f32) * STEP_Y,
                            text: accidental_glyph(sign).to_string(),
                            size: SMUF_EM,
                            color: "ink".to_string(),
                            font: "smufl".to_string(),
                            align: "left".to_string(),
                        });
                    }
                }
                StaffItem::TimeSignature {
                    numerator,
                    denominator,
                } => {
                    // SMuFL time signature digits anchor vertically at their line center
                    primitives.push(DrawPrimitive::Text {
                        x: x + 10.0,
                        y: staff_top + 1.0 * STAFF_LINE_SPACING,
                        text: time_sig_glyphs((*numerator).into()),
                        size: SMUF_EM,
                        color: "ink".to_string(),
                        font: "smufl".to_string(),
                        align: "center".to_string(),
                    });
                    primitives.push(DrawPrimitive::Text {
                        x: x + 10.0,
                        y: staff_top + 3.0 * STAFF_LINE_SPACING,
                        text: time_sig_glyphs((*denominator).into()),
                        size: SMUF_EM,
                        color: "ink".to_string(),
                        font: "smufl".to_string(),
                        align: "center".to_string(),
                    });
                }
                StaffItem::Barline(kind) => {
                    let before = primitives.len();
                    draw_barline(&mut primitives, x + 8.0, staff_top, staff_bottom, *kind);
                    tags.add(Part::Column, item_idx, before..primitives.len());
                    bars.last_mut().expect("a staff begins with its first voice").push((x, *kind));
                }
                StaffItem::Note(_) | StaffItem::Chord(_) => {
                    let stem = beams.stems.get(&item_idx).copied();
                    let center = head_center(Some(item), x);
                    let before = primitives.len();
                    draw_note_stack(&mut primitives, center, center_y, item.notes(), stem, placed[item_idx]);
                    let center = center + placed[item_idx].head_dx;
                    if !item.is_grace() {
                        tags.add(Part::Column, item_idx, before..primitives.len());
                    }
                    note_inks.insert(item_idx, NoteInk::of(&primitives[before..], center));
                }
                // The first voice shows it for all, as in `multi_rests::find`.
                StaffItem::Rest(dur) | StaffItem::Space(dur) if dur.bars > 1 => {
                    if !shares_lines {
                        let barline = (item_idx..range.end).find(|&i| matches!(staff.items[i], StaffItem::Barline(_)));
                        let end = barline.map_or(x + multi_rests::LENGTH, |i| xs[i] - multi_rests::GAP);
                        draw_multi_rest(&mut primitives, (x, end), staff_top, dur.bars);
                    }
                }
                StaffItem::Rest(dur) | StaffItem::Space(dur) => {
                    let Placement { filler, rest_steps, head_dx, .. } = placed[item_idx];
                    if !filler || fillers_of == Some(staff_idx) {
                        let color = if filler { "accent-ghost" } else { "ink" };
                        let before = primitives.len();
                        draw_rest(&mut primitives, x + 16.0 + head_dx, center_y, *dur, rest_steps, color);
                        if !filler {
                            tags.add(Part::Mark, item_idx, before..primitives.len());
                        }
                    }
                }
                StaffItem::Dynamic(_) | StaffItem::Tempo(_) => {} // drawn once the notes are
                StaffItem::Ending(_) => {} // drawn as a bracket below
                StaffItem::LineBreak => {} // only the editor shows it
                // Drawn around everything else
                StaffItem::Fermata | StaffItem::Flow(_) | StaffItem::Text(_) | StaffItem::Rehearsal(_) => {}
            }
        }

        draw_lyrics(
            &mut primitives,
            &staff.items,
            range.clone(),
            xs,
            top_y + rows.lyrics[staff_idx],
            right,
            &mut tags,
        );

        for beam in &beams.segments {
            primitives.push(DrawPrimitive::Beam {
                x1: beam.x1,
                y1: beam.y1,
                x2: beam.x2,
                y2: beam.y2,
                up: beam.up,
                thickness: BEAM_THICKNESS * beam.scale,
                scale: beam.scale,
                color: "ink".to_string(),
            });
        }
        let slurs_from = primitives.len();
        let edges = (left, xs[range.end].min(right));
        draw_slurs(&mut primitives, &staff.items, range.clone(), &note_inks, placed, edges, &mut tags);
        let slurs = slurs_from..primitives.len();
        for label in &beams.tuplets {
            // Center over the stems, which sit on opposite sides of the notehead.
            let x = label.x + if label.up { NOTEHEAD_HALF_WIDTH * 2.0 } else { 0.0 };
            let y = label.y + if label.up { -5.0 } else { 13.0 };
            // Outside a slur that would run through it
            let slurs = primitives[slurs.clone()].iter().filter_map(|slur| match slur {
                DrawPrimitive::ArcCurve { x1, y1, cy, x2, y2, .. } => {
                    arc_extent((*x1, *y1), *cy, (*x2, *y2), x - 6.0, x + 6.0)
                }
                _ => None,
            });
            let y = slurs.fold(y, |y, (top, bottom)| match label.up {
                _ if bottom < y - 13.0 || top > y + 5.0 => y,
                true => top - 5.0,
                false => bottom + 13.0,
            });
            draw_tuplet_number(&mut primitives, label.number, x, y);
        }
        for (number, items) in &beams.brackets {
            // Fillers aren't printed
            let shown = |i: &&usize| !placed[**i].filler;
            let (Some(&first), Some(&last)) = (items.iter().find(shown), items.iter().rfind(shown)) else {
                continue;
            };
            let below = tuplets::bracket_below(&placed[first]);
            let ends = (notehead_xs[first], notehead_xs[last] + NOTEHEAD_HALF_WIDTH * 2.0);
            draw_tuplet_bracket(&mut primitives, drawn, *number, ends, (staff_top, staff_bottom), below);
        }
        // Clear of the notes of every voice, so not before all are drawn
        if !shares_staff(&score.staves, staff_idx + 1) {
            let notes = drawn..primitives.len();
            let tempo_scale = if on_paper { SMALL_TEXT_SCALE } else { 1.0 };
            for voice in group(&score.staves, staff_idx) {
                let items = &score.staves[voice].items;
                let range = &item_ranges[voice];
                tags.staff = voice;
                draw_endings(&mut primitives, notes.clone(), items, range, &item_xs[voice], (left, right), staff_top, &mut tags);
            }
            // Over the top staff, counted along its first voice
            if bars.len() == 1 {
                let (items, range) = (&score.staves[0].items, item_ranges[0].clone());
                draw_bar_numbers(&mut primitives, drawn, items, range, &item_xs[0], staff_top, bar_number_interval, on_paper);
            }
            for voice in group(&score.staves, staff_idx) {
                let range = item_ranges[voice].clone();
                let items = &score.staves[voice].items;
                let xs = &item_xs[voice];
                tags.staff = voice;
                draw_dynamics(&mut primitives, drawn, items, range.clone(), xs, staff_bottom, &mut tags);
                draw_fermatas(&mut primitives, drawn, items, range.clone(), xs, staff_top, &mut tags);
                draw_marks(&mut primitives, drawn, items, range.clone(), xs, staff_top, &mut tags);
                draw_tempos(&mut primitives, drawn, items, range, xs, (left, right), staff_top, tempo_scale, &mut tags);
            }
            let voices = group(&score.staves, staff_idx);
            for voice in voices.clone() {
                let staff = (voice, &score.staves[voice].items[..]);
                let range = item_ranges[voice].clone();
                let staff_ys = (staff_top, staff_bottom);
                let edges = (left, right);
                tags.staff = voice;
                texts.extend(draw_texts(&mut primitives, drawn, staff, range, &item_xs[voice], edges, staff_ys, &mut tags));
            }
            staves.extend(voices.map(|_| drawn..primitives.len()));
        }
    }
    draw_shared_barlines(&mut primitives, score, rows, top_y, &bars);
    Music { primitives, staves, texts, tags: tags.list }
}

/// Room that braces and brackets take to the left of the staff lines.
pub(crate) const GROUP_SIGN_ROOM: f32 = 14.0;

fn draw_group_signs(
    out: &mut Vec<DrawPrimitive>,
    score: &Score,
    rows: &StaffRows,
    top_y: f32,
    left: f32,
) {
    const BRACKET_WIDTH: f32 = 5.0;
    let joins = staff_groups::joins(&score.staves);
    let staves = groups(&score.staves);
    for group in staff_groups::groups(&joins) {
        let top = top_y + rows.tops[staves[group.start].start];
        let bottom = top_y + rows.tops[staves[group.end - 1].start] + 4.0 * STAFF_LINE_SPACING;
        match staff_groups::style(&joins, &group) {
            StaffJoin::Apart => {}
            StaffJoin::Brace => out.push(DrawPrimitive::Brace {
                x: left - 2.5,
                top,
                bottom,
                width: GROUP_SIGN_ROOM - 2.5,
                color: "ink".to_string(),
            }),
            StaffJoin::Bracket | StaffJoin::Choir => {
                let x = left - 6.0 - BRACKET_WIDTH * 0.5;
                out.push(DrawPrimitive::Line {
                    x1: x,
                    y1: top,
                    x2: x,
                    y2: bottom,
                    color: "ink".to_string(),
                    width: BRACKET_WIDTH,
                });
                for (y, tip) in [(top - 2.0, BRACKET_TOP), (bottom + 2.0, BRACKET_BOTTOM)] {
                    out.push(DrawPrimitive::Text {
                        x: x - BRACKET_WIDTH * 0.5,
                        y,
                        text: tip.to_string(),
                        size: SMUF_EM,
                        color: "ink".to_string(),
                        font: "smufl".to_string(),
                        align: "left".to_string(),
                    });
                }
            }
        }
    }
}

fn bar_at(bars: &[(f32, BarlineType)], x: f32) -> Option<BarlineType> {
    bars.iter().find(|(bar, _)| (bar - x).abs() < 0.5).map(|(_, kind)| *kind)
}

/// Barlines between the staves of a group, wherever both have one.
fn draw_shared_barlines(
    out: &mut Vec<DrawPrimitive>,
    score: &Score,
    rows: &StaffRows,
    top_y: f32,
    bars: &[Vec<(f32, BarlineType)>],
) {
    let staves = groups(&score.staves);
    let joins = staff_groups::joins(&score.staves);
    for below in (1..staves.len()).filter(|&i| joins[i].shares_barlines()) {
        let from = top_y + rows.tops[staves[below - 1].start] + 4.0 * STAFF_LINE_SPACING;
        let to = top_y + rows.tops[staves[below].start];
        for &(x, kind) in &bars[below - 1] {
            if bar_at(&bars[below], x) == Some(kind) {
                draw_bar_strokes(out, x + 8.0, from, to, kind);
            }
        }
    }
}

/// Wavy vertical line over the height of a staff, warning about the bar that starts there.
fn draw_bar_warning(out: &mut Vec<DrawPrimitive>, x: f32, top: f32) {
    const WAVES: usize = 8;
    const WAVE_HEIGHT: f32 = 4.0 * STAFF_LINE_SPACING / WAVES as f32;
    for i in 0..WAVES {
        let y = top + i as f32 * WAVE_HEIGHT;
        let bulge = if i % 2 == 0 { 5.0 } else { -5.0 };
        out.push(DrawPrimitive::ArcCurve {
            x1: x,
            y1: y,
            cx: x + bulge,
            cy: y + WAVE_HEIGHT * 0.5,
            x2: x,
            y2: y + WAVE_HEIGHT,
            color: "warning".to_string(),
            width: 1.8,
        });
    }
}

/// Draws the brackets of the endings in `range`, clear of `out[notes]`, which are the notes of all
/// voices on the staff.
#[allow(clippy::too_many_arguments)]
fn draw_endings(
    out: &mut Vec<DrawPrimitive>,
    notes: Range<usize>,
    items: &[StaffItem],
    range: &Range<usize>,
    xs: &[f32],
    (left, right): (f32, f32),
    staff_top: f32,
    tags: &mut Tags,
) {
    /// From the line of a bracket to the notes, with room for its hooks and number.
    const GAP: f32 = 19.0;
    let bar_before = |i: usize| i.checked_sub(1).filter(|i| range.contains(i) && matches!(items[*i], StaffItem::Barline(_)));
    for span in ending_spans(items) {
        let (start, end) = (span.start.max(range.start), span.end.min(range.end));
        if start >= end && !(range.contains(&span.start) && range.contains(&span.end)) {
            continue;
        }
        // From the barline in front, or from the edge when it began on an earlier system
        let x1 = match items[..span.start].last() {
            _ if span.start < range.start => left,
            Some(StaffItem::Barline(_)) if span.start > range.start => xs[span.start - 1] + 8.0,
            Some(StaffItem::Rehearsal(_)) if bar_before(span.start - 1).is_some() => xs[span.start - 2] + 8.0,
            _ => xs[span.start],
        };
        let x2 = if span.end < range.end { xs[span.end] + 8.0 } else { xs[range.end].min(right) };
        let top = ink_top(&out[notes.clone()], x1, x2).unwrap_or(staff_top);
        let from = out.len();
        draw_ending(out, &span, x1, x2, (staff_top - 30.0).min(top - GAP), range);
        tags.add(Part::Mark, span.start, from..out.len());
    }
}

/// Draws the tempo marks in `range` above the staff, clear of `out[drawn..]`, which is what has
/// been drawn of this staff so far.
#[allow(clippy::too_many_arguments)]
fn draw_tempos(
    out: &mut Vec<DrawPrimitive>,
    drawn: usize,
    items: &[StaffItem],
    range: Range<usize>,
    xs: &[f32],
    (left, right): (f32, f32),
    staff_top: f32,
    scale: f32,
    tags: &mut Tags,
) {
    for i in range {
        let StaffItem::Tempo(mark) = &items[i] else { continue };
        let text = tempo_text(mark);
        // Near the end of the line it moves left as far as it needs to fit.
        let width = tempo_width(mark) * scale;
        let x = xs[i].min(right - width).max(left);
        let top = ink_top(&out[drawn..], x, x + width).unwrap_or(staff_top);
        tags.add(Part::Mark, i, out.len()..out.len() + 1);
        out.push(DrawPrimitive::Text {
            x,
            y: (staff_top - 26.0).min(top - TEMPO_GAP),
            text,
            size: TEMPO_SIZE * scale,
            color: "ink".to_string(),
            font: "ui".to_string(),
            align: "left".to_string(),
        });
    }
}

fn tempo_text(TempoMark { bpm, words }: &TempoMark) -> String {
    let space = if words.is_empty() { "" } else { "  " };
    format!("{words}{space}♩ = {bpm}")
}

pub(crate) fn tempo_width(mark: &TempoMark) -> f32 {
    tempo_text(mark).chars().count() as f32 * TEMPO_CHAR_WIDTH
}

fn draw_ending(
    out: &mut Vec<DrawPrimitive>,
    span: &EndingSpan,
    x1: f32,
    x2: f32,
    y: f32,
    range: &Range<usize>,
) {
    let mut line = |x1: f32, y1: f32, x2: f32, y2: f32| {
        out.push(DrawPrimitive::Line {
            x1,
            y1,
            x2,
            y2,
            color: "ink".to_string(),
            width: 1.2,
        })
    };
    const HOOK: f32 = 16.0;
    let starts_here = span.start >= range.start;
    line(x1, y, x2, y);
    if starts_here {
        line(x1, y, x1, y + HOOK);
    }
    if span.closed && span.end < range.end {
        line(x2, y, x2, y + HOOK);
    }
    if starts_here {
        out.push(DrawPrimitive::Text {
            x: x1 + 6.0,
            y: y + 14.0,
            text: span.passes.label(),
            size: 13.0,
            color: "ink".to_string(),
            font: "title".to_string(),
            align: "left".to_string(),
        });
    }
}

fn draw_barline(out: &mut Vec<DrawPrimitive>, x: f32, top: f32, bottom: f32, kind: BarlineType) {
    draw_bar_strokes(out, x, top, bottom, kind);
    let dot_x = match kind {
        BarlineType::RepeatStart => x + 6.5,
        BarlineType::RepeatEnd => x - 6.5,
        _ => return,
    };
    let mid = (top + bottom) * 0.5;
    for dy in [-6.0, 6.0] {
        out.push(DrawPrimitive::Ellipse {
            cx: dot_x,
            cy: mid + dy,
            rx: 1.9,
            ry: 1.9,
            rotation: 0.0,
            fill: Some("ink".to_string()),
            stroke: None,
            stroke_width: 0.0,
        });
    }
}

/// A barline without repeat dots.
fn draw_bar_strokes(out: &mut Vec<DrawPrimitive>, x: f32, top: f32, bottom: f32, kind: BarlineType) {
    let strokes: &[(f32, f32)] = match kind {
        BarlineType::Single => &[(0.0, 1.3)],
        BarlineType::Double => &[(-2.2, 1.2), (2.2, 1.2)],
        BarlineType::Final => &[(-3.5, 1.2), (2.0, 3.6)],
        BarlineType::RepeatStart | BarlineType::RepeatEnd => &[(0.0, 3.0)],
    };
    for &(dx, width) in strokes {
        out.push(DrawPrimitive::Line {
            x1: x + dx,
            y1: top,
            x2: x + dx,
            y2: bottom,
            color: "ink".to_string(),
            width,
        });
    }
}

fn draw_ledger_lines(
    out: &mut Vec<DrawPrimitive>,
    cx: f32,
    center_y: f32,
    pos: i32,
    color: &str,
    scale: f32,
) {
    let half_w = 11.5 * scale;
    if pos >= 6 {
        let mut p = 6;
        while p <= pos {
            let y = center_y - (p as f32) * STEP_Y;
            out.push(DrawPrimitive::Line {
                x1: cx - half_w,
                y1: y,
                x2: cx + half_w,
                y2: y,
                color: color.to_string(),
                width: 1.15,
            });
            p += 2;
        }
    } else if pos <= -6 {
        let mut p = -6;
        while p >= pos {
            let y = center_y - (p as f32) * STEP_Y;
            out.push(DrawPrimitive::Line {
                x1: cx - half_w,
                y1: y,
                x2: cx + half_w,
                y2: y,
                color: color.to_string(),
                width: 1.15,
            });
            p -= 2;
        }
    }
}

fn draw_tuplet_number(out: &mut Vec<DrawPrimitive>, number: u8, x: f32, y: f32) {
    out.push(DrawPrimitive::Text {
        x,
        y,
        text: number.to_string(),
        size: 11.5,
        color: "muted".to_string(),
        font: "italic".to_string(),
        align: "center".to_string(),
    });
}

/// Draws a tuplet's number with a bracket over or under its notes, clear of `out[drawn..]`. A note
/// on its own just gets the number.
fn draw_tuplet_bracket(
    out: &mut Vec<DrawPrimitive>,
    drawn: usize,
    number: u8,
    (x1, x2): (f32, f32),
    (staff_top, staff_bottom): (f32, f32),
    below: bool,
) {
    /// From the line to the notes, with room for the hooks.
    const GAP: f32 = 11.0;
    const HOOK: f32 = 6.0;
    const HALF_NUMBER: f32 = 8.0;
    let y = if below {
        let lowest = out[drawn..].iter().filter_map(|p| ink_bottom(p, x1, x2)).fold(staff_bottom, f32::max);
        lowest + GAP
    } else {
        ink_top(&out[drawn..], x1, x2).unwrap_or(staff_top).min(staff_top) - GAP
    };
    let middle = (x1 + x2) * 0.5;
    draw_tuplet_number(out, number, middle, y + 4.0);
    if x2 - x1 < 4.0 * HALF_NUMBER {
        return;
    }
    let hook = if below { y - HOOK } else { y + HOOK };
    let lines = [
        (x1, hook, x1, y),
        (x1, y, middle - HALF_NUMBER, y),
        (middle + HALF_NUMBER, y, x2, y),
        (x2, y, x2, hook),
    ];
    out.extend(lines.map(|(x1, y1, x2, y2)| DrawPrimitive::Line {
        x1,
        y1,
        x2,
        y2,
        color: "muted".to_string(),
        width: 1.0,
    }));
}

/// Draws a note or chord. `beamed` replaces its own stem and flag, and
/// `placement` keeps it clear of other voices.
fn draw_note_stack(
    out: &mut Vec<DrawPrimitive>,
    cx: f32,
    center_y: f32,
    notes: &[NoteEvent],
    beamed: Option<BeamedStem>,
    placement: Placement,
) {
    let cx = cx + placement.head_dx;
    if notes.is_empty() {
        return;
    }
    let dur = notes[0].duration;
    let grace = notes[0].grace;
    let scale = note_scale(notes);
    let em = SMUF_EM * scale;
    let notehead_x = cx - NOTEHEAD_HALF_WIDTH * scale;
    let notehead_glyph = match dur.base {
        DurationBase::Whole => NOTEHEAD_WHOLE,
        DurationBase::Half => NOTEHEAD_HALF,
        _ => NOTEHEAD_BLACK,
    };
    let has_stem = !matches!(dur.base, DurationBase::Whole);
    let flag_count = if beamed.is_some() {
        0
    } else {
        dur.base.flag_count()
    };

    let min_pos = notes.iter().map(|n| n.pos).min().unwrap_or(0);
    let max_pos = notes.iter().map(|n| n.pos).max().unwrap_or(0);
    let by_pitch = min_pos + max_pos < 0;
    let stem_up = beamed.map_or(grace || placement.stem_up.unwrap_or(by_pitch), |stem| stem.up);
    let stem_len = 3.5 * STAFF_LINE_SPACING * scale; // Standard 3.5 staff spaces
    let stem_end = beamed.map_or_else(
        || {
            let (pos, length) = if stem_up { (max_pos, -stem_len) } else { (min_pos, stem_len) };
            center_y - pos as f32 * STEP_Y + length
        },
        |stem| stem.y_end,
    );
    // Marks go opposite the stem, but away from the other voices when there are any.
    let marks_below = if placement.shared { !stem_up } else { stem_up };

    for note in notes {
        let cy = center_y - (note.pos as f32) * STEP_Y;
        draw_ledger_lines(out, cx, center_y, note.pos, "staff", scale);

        // Accidental
        if let Some(acc) = note.accidental {
            out.push(DrawPrimitive::Text {
                x: notehead_x - 14.0 * scale + placement.accidental_dx,
                y: cy,
                text: accidental_glyph(acc).to_string(),
                size: em,
                color: "ink".to_string(),
                font: "smufl".to_string(),
                align: "left".to_string(),
            });
        }

        // True SMuFL notehead
        out.push(DrawPrimitive::Text {
            x: notehead_x,
            y: cy,
            text: notehead_glyph.to_string(),
            size: em,
            color: "ink".to_string(),
            font: "smufl".to_string(),
            align: "left".to_string(),
        });

        // Augmentation dots (shifted slightly up into adjacent space when on a line)
        let dot_y = if note.pos.rem_euclid(2) == 0 {
            cy - STEP_Y
        } else {
            cy
        };
        for d in 0..note.duration.dots {
            out.push(DrawPrimitive::Text {
                x: notehead_x + (19.0 + (d as f32) * 6.5) * scale + placement.dots_dx,
                y: dot_y,
                text: AUG_DOT.to_string(),
                size: em,
                color: "ink".to_string(),
                font: "smufl".to_string(),
                align: "left".to_string(),
            });
        }

        // Tie. Slurs go over several notes; see `slurs.rs`.
        if note.tie {
            let dir = if marks_below { 1.0 } else { -1.0 };
            out.push(DrawPrimitive::ArcCurve {
                x1: cx + 5.0 * scale,
                y1: cy + dir * 7.0 * scale,
                cx: cx + 21.0 * scale,
                cy: cy + dir * 18.0 * scale,
                x2: cx + 37.0 * scale,
                y2: cy + dir * 7.0 * scale,
                color: "ink".to_string(),
                width: 1.5,
            });
        }
    }

    // Articulations, once for the whole chord, beyond its outermost note on that side
    let has = |mark: fn(&Articulations) -> bool| notes.iter().any(|n| mark(&n.articulations));
    let (outer_pos, art_dir) = if marks_below { (min_pos, 1.0) } else { (max_pos, -1.0) };
    let mut ay = if placement.shared && has_stem {
        stem_end + art_dir * 9.0 * scale
    } else {
        center_y - outer_pos as f32 * STEP_Y + art_dir * 16.0 * scale
    };
    for (present, below, above) in [
        (has(|a| a.staccato), ART_STACCATO_BELOW, ART_STACCATO_ABOVE),
        (has(|a| a.tenuto), ART_TENUTO_BELOW, ART_TENUTO_ABOVE),
        (has(|a| a.accent), ART_ACCENT_BELOW, ART_ACCENT_ABOVE),
    ] {
        if !present {
            continue;
        }
        out.push(DrawPrimitive::Text {
            x: cx,
            y: ay,
            text: if marks_below { below } else { above }.to_string(),
            size: em,
            color: "ink".to_string(),
            font: "smufl".to_string(),
            align: "center".to_string(),
        });
        ay += art_dir * 9.0 * scale;
    }

    // Stem + SMuFL flags (renderer snaps x to active font's exact stem anchor!)
    if has_stem {
        let top_y = center_y - (max_pos as f32) * STEP_Y;
        let bot_y = center_y - (min_pos as f32) * STEP_Y;
        let y_start = if stem_up { bot_y - 2.0 } else { top_y + 2.0 };
        let y_end = stem_end;
        out.push(DrawPrimitive::NoteStem {
            notehead_x,
            y_start,
            y_end,
            up: stem_up,
            flag_count,
            color: "ink".to_string(),
            scale,
        });
    }
}

/// Draws the thick bar of a rest for several bars, with their number above the staff.
fn draw_multi_rest(out: &mut Vec<DrawPrimitive>, (left, right): (f32, f32), staff_top: f32, bars: u16) {
    const THICKNESS: f32 = STAFF_LINE_SPACING * 0.8;
    const END_WIDTH: f32 = 2.0;
    let middle = staff_top + 2.0 * STAFF_LINE_SPACING;
    let mut line = |x1: f32, y1: f32, x2: f32, y2: f32, width: f32| {
        out.push(DrawPrimitive::Line { x1, y1, x2, y2, color: "ink".to_string(), width });
    };
    line(left, middle, right, middle, THICKNESS);
    for x in [left + END_WIDTH * 0.5, right - END_WIDTH * 0.5] {
        line(x, middle - STAFF_LINE_SPACING, x, middle + STAFF_LINE_SPACING, END_WIDTH);
    }
    out.push(DrawPrimitive::Text {
        x: (left + right) * 0.5,
        y: staff_top - 1.6 * STAFF_LINE_SPACING,
        text: time_sig_glyphs(bars),
        size: SMUF_EM,
        color: "ink".to_string(),
        font: "smufl".to_string(),
        align: "center".to_string(),
    });
}

/// Draws a rest, moved up by `steps` lines and spaces to make way for another voice.
fn draw_rest(
    out: &mut Vec<DrawPrimitive>,
    cx: f32,
    center_y: f32,
    dur: Duration,
    steps: i32,
    color: &str,
) {
    // SMuFL baseline rules: whole rest hangs from line 4; half & others sit on line 3. These two
    // must stay on a line of the staff.
    let (glyph, line, highest) = match dur.base {
        DurationBase::Whole => (REST_WHOLE, 2, 4),
        DurationBase::Half => (REST_HALF, 0, 2),
        DurationBase::Quarter => (REST_QUARTER, 0, i32::MAX),
        DurationBase::Eighth => (REST_8TH, 0, i32::MAX),
        DurationBase::Sixteenth => (REST_16TH, 0, i32::MAX),
        DurationBase::ThirtySecond => (REST_32ND, 0, i32::MAX),
        DurationBase::SixtyFourth => (REST_64TH, 0, i32::MAX),
    };
    let gy = center_y - (line + steps).min(highest) as f32 * STEP_Y;
    let shift = gy + line as f32 * STEP_Y - center_y;
    out.push(DrawPrimitive::Text {
        x: cx - 7.0,
        y: gy,
        text: glyph.to_string(),
        size: SMUF_EM,
        color: color.to_string(),
        font: "smufl".to_string(),
        align: "left".to_string(),
    });

    for d in 0..dur.dots {
        out.push(DrawPrimitive::Text {
            x: cx + 11.0 + (d as f32) * 6.5,
            y: center_y + shift - STEP_Y,
            text: AUG_DOT.to_string(),
            size: SMUF_EM,
            color: color.to_string(),
            font: "smufl".to_string(),
            align: "left".to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::EditorCommand;
    use crate::score_setup::SetupChange;

    #[test]
    fn layout_generates_primitives_for_starter_and_notes() {
        let mut ed = EditorState::new();
        let empty_scene = build_layout(&ed);
        assert!(!empty_scene.primitives.is_empty());

        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::MoveUp);
        ed.apply(EditorCommand::MoveUp);
        ed.apply(EditorCommand::InsertNote);
        let filled_scene = build_layout(&ed);
        assert!(filled_scene.primitives.len() > empty_scene.primitives.len());
    }

    #[test]
    fn staves_fill_the_view_and_grow_past_it() {
        let staff_end = |scene: &LayoutScene| {
            (scene.primitives.iter())
                .filter_map(|p| match p {
                    DrawPrimitive::Line { x2, color, .. } if color == "staff" => Some(*x2),
                    _ => None,
                })
                .fold(0.0, f32::max)
        };
        let mut ed = EditorState::new();
        ed.apply(EditorCommand::InsertNote);
        let margin = ed.score.metadata.margin_right;
        let note_x = build_layout(&ed).cursor.x;
        for width in [800.0, 1900.0] {
            ed.view_width = width;
            let scene = build_layout(&ed);
            assert_eq!(scene.width, width);
            assert_eq!(staff_end(&scene), width - margin);
            assert_eq!(scene.cursor.x, note_x, "notes keep their spacing");
        }

        ed.apply(EditorCommand::NewScore);
        assert_eq!(build_layout(&ed).width, 1900.0, "also in the next score");

        for _ in 0..100 {
            ed.apply(EditorCommand::InsertNote);
        }
        let scene = build_layout(&ed);
        assert!(scene.width > 1900.0);
        assert_eq!(staff_end(&scene), scene.width - margin);
    }

    #[test]
    fn playhead_lands_on_the_drawn_noteheads() {
        let mut ed = EditorState::new();
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::InsertBarline);
        ed.apply(EditorCommand::InsertNote);
        // Four sixteenths on the other staff push the second note, on beat 2, to the right.
        let sixteenth = Duration {
            base: DurationBase::Sixteenth,
            ..Default::default()
        };
        ed.score.staves[1]
            .items
            .extend(vec![StaffItem::Rest(sixteenth); 4]);
        let heads: Vec<f32> = build_layout(&ed)
            .primitives
            .iter()
            .filter_map(|p| match p {
                DrawPrimitive::Text { x, text, color, .. }
                    if text == NOTEHEAD_BLACK && color == "ink" =>
                {
                    Some(*x + 7.5)
                }
                _ => None,
            })
            .collect();
        let tracks = ed.playhead();
        let xs: Vec<f32> = tracks[0].steps.iter().map(|s| s.x).collect();
        assert_eq!(xs, heads);
        assert!(xs[1] - xs[0] >= 4.0 * 34.0);
        assert!(tracks[1].steps[0].y > tracks[0].steps[0].y);
    }

    #[test]
    fn beamed_notes_draw_a_beam_instead_of_flags() {
        let mut ed = EditorState::new();
        ed.apply(EditorCommand::SetDurationBase {
            base: DurationBase::Eighth,
        });
        let count = |ed: &EditorState| {
            let scene = build_layout(ed);
            let beams = scene
                .primitives
                .iter()
                .filter(|p| matches!(p, DrawPrimitive::Beam { .. }))
                .count();
            let flags = scene
                .primitives
                .iter()
                .filter(|p| matches!(p, DrawPrimitive::NoteStem { flag_count: 1.., .. }))
                .count();
            (beams, flags)
        };
        ed.apply(EditorCommand::InsertNote);
        assert_eq!(count(&ed), (0, 1));
        ed.apply(EditorCommand::InsertNote);
        assert_eq!(count(&ed), (1, 0));
    }

    #[test]
    fn miscounted_bars_get_a_warning_at_their_start() {
        let mut ed = EditorState::new();
        ed.apply(EditorCommand::InsertNote);
        assert!(build_layout(&ed).bar_warnings.is_empty()); // still being entered
        ed.apply(EditorCommand::InsertBarline);
        let warnings = build_layout(&ed).bar_warnings;
        assert!(!warnings.is_empty());
        let margin = ed.score.metadata.margin_left;
        assert!(warnings.iter().all(|p| matches!(
            p,
            DrawPrimitive::ArcCurve { x1, .. } if *x1 > margin && *x1 < margin + 16.0
        )));
    }

    #[test]
    fn names_are_numbered_like_the_staves_they_rename() {
        let mut ed = EditorState::new();
        // A second voice on the top staff has no name of its own.
        ed.apply(EditorCommand::InsertNote);
        ed.apply(EditorCommand::SelectVoice { voice: crate::model::Voice::Bottom });
        let last = build_layout(&ed).names.len() - 2;
        for (staff, name) in [(0, "Violin"), (last, "")] {
            let change = SetupChange::RenameStaff { staff, name: name.into() };
            ed.apply(EditorCommand::EditSetup { change });
        }
        ed.apply(EditorCommand::EditSetup { change: SetupChange::Title("Waltz".into()) });

        let names = build_layout(&ed).names;
        let staves: Vec<_> = names.iter().map(|n| n.what).collect();
        assert_eq!(staves, [Labeled::Title, Labeled::Staff { staff: 0 }, Labeled::Staff { staff: 1 }]);
        let texts: Vec<_> = names.iter().map(|n| n.text.as_str()).collect();
        assert_eq!(texts, ["Waltz", "Violin", ""]);
        assert_eq!(names[1].drawn, "VIOLIN");
        assert!(names[0].y < names[1].y && names[1].y < names[2].y);
    }

    #[test]
    fn a_selection_hides_the_cursor() {
        use crate::selection::Extent;
        let mut ed = EditorState::new();
        (0..3).for_each(|_| ed.apply(EditorCommand::InsertNote));
        let marks = |ed: &EditorState| {
            let scene = build_layout(ed);
            let is_ghost = |p: &&DrawPrimitive| matches!(p, DrawPrimitive::Text { color, .. } if color == "accent-ghost");
            (scene.primitives.iter().filter(is_ghost).count(), scene.caret.is_some())
        };
        assert_eq!(marks(&ed), (1, true));
        ed.apply(EditorCommand::Extend { to: Extent::Left });
        assert_eq!(marks(&ed), (0, false));
        // Shrunk back to nothing, the cursor is all there is to see.
        ed.apply(EditorCommand::Extend { to: Extent::Right });
        assert_eq!(marks(&ed), (1, true));
    }

    #[test]
    fn the_caret_is_between_the_notes_with_the_ghost_note() {
        let mut ed = EditorState::new();
        for cmd in [
            EditorCommand::InsertNote,
            EditorCommand::InsertRest,
            EditorCommand::InsertNote,
            EditorCommand::InsertBarline,
            EditorCommand::InsertNote,
        ] {
            ed.apply(cmd);
        }
        let xs = crate::selection::item_xs(&ed.score);
        let ghost = |ed: &EditorState| {
            let scene = build_layout(ed);
            let x = scene.primitives.iter().find_map(|p| match p {
                DrawPrimitive::Text { color, x, .. } if color == "accent-ghost" => Some(x + NOTEHEAD_HALF_WIDTH),
                _ => None,
            });
            assert_eq!(x, scene.caret.map(|c| c.x));
            x
        };
        let mut last = 0.0;
        for i in 3..8 {
            (ed.cursor.item_index, ed.on_sign) = (i, false);
            let x = ghost(&ed).expect("a caret");
            let items = &ed.score.staves[0].items;
            assert!(last < x && x < item_span(items.get(i), xs[0][i]).0, "before item {i}");
            last = item_span(items.get(i), xs[0][i]).1;
        }
        for i in [0, 1, 2, 6] {
            (ed.cursor.item_index, ed.on_sign) = (i, true);
            assert_eq!(ghost(&ed), None);
        }
    }

    /// Draws a black note or chord and returns the glyph and height of its articulations.
    fn marks_of(notes: &[(i32, Articulations)], placement: Placement) -> Vec<(String, f32)> {
        let note = |&(pos, articulations): &(i32, Articulations)| NoteEvent {
            pos,
            articulations,
            ..NoteEvent::default()
        };
        let notes: Vec<NoteEvent> = notes.iter().map(note).collect();
        let mut out = Vec::new();
        draw_note_stack(&mut out, 100.0, 0.0, &notes, None, placement);
        let mark = |p: DrawPrimitive| match p {
            DrawPrimitive::Text { text, y, .. } if ("\u{E4A0}"..="\u{E4A5}").contains(&text.as_str()) => {
                Some((text, y))
            }
            _ => None,
        };
        out.into_iter().filter_map(mark).collect()
    }

    #[test]
    fn a_chord_has_each_articulation_once_opposite_the_stem() {
        let none = Articulations::default();
        let dot = Articulations { staccato: true, ..none };
        let accent = Articulations { accent: true, ..none };
        let glyphs = |marks: &[(String, f32)]| marks.iter().map(|m| m.0.clone()).collect::<Vec<_>>();
        let free = Placement::default();

        // Stem up: below the lowest note, whichever notes hold the marks
        for notes in [[(-6, dot), (-4, dot), (-2, accent)], [(-2, dot), (-4, accent), (-6, none)]] {
            let marks = marks_of(&notes, free);
            assert_eq!(glyphs(&marks), [ART_STACCATO_BELOW, ART_ACCENT_BELOW]);
            assert!(marks[0].1 > 6.0 * STEP_Y && marks[1].1 > marks[0].1);
        }
        // Stem down: above the highest note
        let marks = marks_of(&[(1, dot), (3, dot), (5, accent)], free);
        assert_eq!(glyphs(&marks), [ART_STACCATO_ABOVE, ART_ACCENT_ABOVE]);
        assert!(marks[0].1 < -5.0 * STEP_Y && marks[1].1 < marks[0].1);

        // A stem turned by hand takes the marks to the other side
        let turned = Placement { stem_up: Some(true), ..free };
        assert_eq!(glyphs(&marks_of(&[(1, dot), (3, dot)], turned)), [ART_STACCATO_BELOW]);

        // Next to another voice the notehead side is taken, so they go beyond the stem
        let shared = Placement { shared: true, ..turned };
        let marks = marks_of(&[(1, dot), (3, dot)], shared);
        assert_eq!(glyphs(&marks), [ART_STACCATO_ABOVE]);
        assert!(marks[0].1 < -3.0 * STEP_Y - 3.5 * STAFF_LINE_SPACING);
    }
}

/// Nothing may be drawn over a text, whatever is around it.
#[cfg(test)]
pub(crate) mod overlaps {
    use super::*;
    use crate::endings::EndingPasses;
    use crate::jumps::FlowMark;
    use crate::model::DynamicMarking;
    use crate::tuplets::Tuplet;

    /// Left, top, right and bottom.
    type Ink = (f32, f32, f32, f32);

    /// Measured apart from what the layout goes by, and a little on the small side.
    fn ink(p: &DrawPrimitive) -> Vec<Ink> {
        match p {
            DrawPrimitive::Line { color, .. } if color == "staff" => vec![],
            DrawPrimitive::Line { x1, y1, x2, y2, .. } => {
                // In pieces, so that a wedge isn't a box
                let at = |t: f32| (x1 + (x2 - x1) * t, y1 + (y2 - y1) * t);
                let piece = |i| {
                    let (a, b) = (at(i as f32 / 8.0), at((i + 1) as f32 / 8.0));
                    (a.0, a.1.min(b.1), b.0, a.1.max(b.1))
                };
                (0..8).map(piece).collect()
            }
            DrawPrimitive::ArcCurve { x1, y1, cy, x2, y2, .. } => {
                let piece = |i| {
                    let (a, b) = (x1 + (x2 - x1) * i as f32 / 64.0, x1 + (x2 - x1) * (i + 1) as f32 / 64.0);
                    let (top, bottom) = arc_extent((*x1, *y1), *cy, (*x2, *y2), a + 0.01, b - 0.01)?;
                    Some((a, top, b, bottom))
                };
                (0..64).filter_map(piece).collect()
            }
            DrawPrimitive::NoteStem { notehead_x, y_start, y_end, up, flag_count, scale, .. } => {
                let x = if *up { notehead_x + 14.0 * scale } else { *notehead_x };
                let mut inks = vec![(x, y_start.min(*y_end), x + 1.0, y_start.max(*y_end))];
                if *flag_count > 0 {
                    let tip = if *up { *y_end } else { y_end - 30.0 * scale };
                    inks.push((x, tip, x + 11.0 * scale, tip + 30.0 * scale));
                }
                inks
            }
            DrawPrimitive::Beam { x1, y1, x2, y2, up, .. } => {
                let dx = if *up { 14.0 } else { 0.0 };
                let at = |i: i32| (x1 + dx + (x2 - x1) * i as f32 / 8.0, y1 + (y2 - y1) * i as f32 / 8.0);
                (0..8).map(|i| (at(i).0, at(i).1.min(at(i + 1).1), at(i + 1).0, at(i).1.max(at(i + 1).1))).collect()
            }
            DrawPrimitive::Text { x, y, text, size, font, align, .. } => {
                let (w, up, down) = match (font.as_str(), text.chars().next()) {
                    ("smufl", Some('\u{E050}'..='\u{E05B}')) => (30.0, 50.0, 30.0),
                    ("smufl", Some('\u{E0A0}'..='\u{E0FF}')) => (size * 0.28, 5.0, 5.0),
                    ("smufl", Some('\u{E260}'..='\u{E26F}')) => (10.0, 14.0, 8.0),
                    ("smufl", Some('\u{E047}' | '\u{E048}')) => (22.0, 26.0, 0.0),
                    ("smufl", Some('\u{E4C0}')) => (26.0, 18.0, 0.0),
                    ("smufl", Some('\u{E520}'..='\u{E54F}')) => (24.0, 12.0, 5.0),
                    ("smufl", _) => (6.0, 3.0, 3.0),
                    ("ui", _) => (text.chars().count() as f32 * size * 0.52, size * 0.72, 0.0),
                    _ => (texts::width(text) * size / texts::TEXT_SIZE * 0.9, size * 0.68, size * 0.2),
                };
                let left = match align.as_str() {
                    "center" => x - w * 0.5,
                    "right" => x - w,
                    _ => *x,
                };
                vec![(left, y - up, left + w, y + down)]
            }
            _ => vec![],
        }
    }

    fn is_text(p: &DrawPrimitive) -> bool {
        matches!(p, DrawPrimitive::Text { font, .. } if font != "smufl")
    }

    fn overlaps(primitives: &[DrawPrimitive], voices: bool) -> Vec<String> {
        let mut out = Vec::new();
        for (i, text) in primitives.iter().enumerate().filter(|(_, p)| is_text(p)) {
            if voices && matches!(text, DrawPrimitive::Text { text, .. } if text == "3" || text == "5") {
                continue; // tuplet numbers don't look at the other voices yet
            }
            let a = ink(text)[0];
            for (j, other) in primitives.iter().enumerate() {
                if i == j || (is_text(other) && j < i) || other == text {
                    continue;
                }
                if ink(other).iter().any(|b| a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3) {
                    out.push(format!("{text:?}\n   {other:?}"));
                }
            }
        }
        out
    }

    /// Always the same numbers for a seed.
    struct Dice(u64);

    impl Dice {
        fn roll(&mut self, sides: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 33) % sides
        }

        fn one_in(&mut self, sides: u64) -> bool {
            self.roll(sides) == 0
        }

        fn words(&mut self) -> String {
            ["dolce", "a tempo", "pizzicato sempre", "rit.", "with a warm tone"][self.roll(5) as usize].into()
        }

        fn staff(&mut self) -> Vec<StaffItem> {
            use DurationBase::*;
            // Some staves keep to the middle and others go far out of it.
            let reach = 3 + self.roll(8) as i32;
            let mut items = Vec::new();
            let mut slurred = false;
            for bar in 0..6 {
                if self.one_in(3) {
                    items.push(StaffItem::Rehearsal(["A", "MM", "124", "Second verse"][self.roll(4) as usize].into()));
                }
                if bar >= 4 {
                    // A rest for several bars on some, with marks over it
                    if bar == 4 && self.one_in(2) {
                        items.push(StaffItem::Tempo(TempoMark { bpm: 96, words: self.words() }));
                    }
                    if bar == 4 && self.one_in(2) {
                        items.push(StaffItem::Text(StaffText { text: self.words(), below: self.one_in(2) }));
                    }
                    items.push(StaffItem::Rest(Duration { base: Whole, ..Default::default() }));
                    items.push(StaffItem::Barline(BarlineType::Single));
                    continue;
                }
                if bar == 2 && self.one_in(2) {
                    items.push(StaffItem::Ending(EndingPasses::from_numbers([1])));
                }
                for beat in 0..4 {
                    if self.one_in(9) {
                        items.push(StaffItem::Text(StaffText { text: self.words(), below: self.one_in(2) }));
                    }
                    if self.one_in(12) {
                        items.push(StaffItem::Tempo(TempoMark { bpm: 96, words: self.words() }));
                    }
                    if self.one_in(8) {
                        items.push(StaffItem::Dynamic(DynamicMarking::Mf));
                    }
                    let five = Tuplet::new(5, 4);
                    let (base, count, tuplet) = [
                        (Quarter, 1, None), (Eighth, 2, None), (Eighth, 3, Some(Tuplet::TRIPLET)),
                        (Sixteenth, 4, None), (Sixteenth, 5, five), (Quarter, 3, Some(Tuplet::TRIPLET)),
                    ][self.roll(6) as usize];
                    for _ in 0..count {
                        slurred = if slurred { !self.one_in(3) } else { self.one_in(6) };
                        let accidental = self.one_in(6).then_some(Accidental::Sharp);
                        items.push(StaffItem::Note(NoteEvent {
                            pos: self.roll(2 * reach as u64 + 1) as i32 - reach,
                            duration: Duration { base, tuplet, ..Default::default() },
                            slur: slurred,
                            accidental,
                            ..Default::default()
                        }));
                    }
                    if self.one_in(12) {
                        items.push(StaffItem::Fermata);
                    }
                    if beat == 3 && self.one_in(6) {
                        items.push(StaffItem::Flow(FlowMark::DaCapo));
                    }
                }
                items.push(StaffItem::Barline(if bar == 2 { BarlineType::RepeatEnd } else { BarlineType::Single }));
            }
            items
        }
    }

    /// Always the same score for a seed. Every third one has two voices on the first staff.
    pub(crate) fn random_score(seed: u64) -> EditorState {
        let mut dice = Dice(seed);
        let mut ed = EditorState::new();
        ed.bar_number_interval = (seed % 2) as u16;
        for staff in &mut ed.score.staves {
            staff.items.extend(dice.staff());
        }
        if seed % 3 == 0 {
            let mut voice = ed.score.staves[0].clone();
            voice.voice = crate::model::Voice::Middle;
            voice.items.truncate(3);
            // Endings and rehearsal marks are the first voice's.
            let shared = |i: &StaffItem| matches!(i, StaffItem::Ending(_) | StaffItem::Rehearsal(_));
            voice.items.extend(dice.staff().into_iter().filter(|i| !shared(i)));
            ed.score.staves.insert(1, voice);
        }
        ed
    }

    #[test]
    fn no_text_runs_into_anything_else() {
        let mut found = Vec::new();
        for seed in 1..=200 {
            let ed = random_score(seed);
            let voices = seed % 3 == 0;
            let screen = build_layout(&ed).primitives;
            found.extend(overlaps(&screen, voices).into_iter().map(|o| format!("{seed}: {o}")));
            let lines = crate::pagination::layout_systems(&ed.score, 900.0, ed.bar_number_interval);
            found.extend(lines.iter().flat_map(|l| overlaps(&l.primitives, voices)).map(|o| format!("{seed}: {o}")));
        }
        assert!(found.is_empty(), "{} overlaps\n{}", found.len(), found[..found.len().min(12)].join("\n"));
    }
}
