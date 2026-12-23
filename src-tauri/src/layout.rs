use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::beaming::{layout_beams, BeamedStem, BEAM_THICKNESS, GRACE_SCALE};
use crate::editor::EditorState;
use crate::endings::{ending_spans, EndingSpan};
use crate::hairpins::{self, draw_hairpins};
use crate::lyric_entry::shown_text;
use crate::lyrics::{draw_lyrics, StaffRows, VERSE_GAP};
use crate::model::{
    Accidental, BarlineType, ClefType, Duration, DurationBase, DynamicMarking, NoteEvent, Score,
    StaffItem,
};
use crate::playback::Timeline;
use crate::spacing::{grace_head_offset, miscounted_bars, system_item_xs};
use crate::signatures::key_signature_marks;

pub const STAFF_LINE_SPACING: f32 = 12.0; // Distance between adjacent staff lines (1 staff space)
pub const STEP_Y: f32 = STAFF_LINE_SPACING / 2.0; // One diatonic step (line or space)
pub const STAFF_GAP: f32 = 112.0; // Least vertical distance between staff top lines
const NOTEHEAD_HALF_WIDTH: f32 = 7.5;
pub const SMUF_EM: f32 = STAFF_LINE_SPACING * 4.0; // SMuFL standard: 1em = 4 staff spaces (48px)

// Canonical SMuFL codepoints (Bravura / Leland / Petaluma compatible)
const G_CLEF: &str = "\u{E050}";
const C_CLEF: &str = "\u{E05C}";
const F_CLEF: &str = "\u{E062}";
const PERC_CLEF: &str = "\u{E069}";

const NOTEHEAD_WHOLE: &str = "\u{E0A2}";
const NOTEHEAD_HALF: &str = "\u{E0A3}";
const NOTEHEAD_BLACK: &str = "\u{E0A4}";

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

const DYN_PPP: &str = "\u{E52A}";
const DYN_PP: &str = "\u{E52B}";
const DYN_P: &str = "\u{E520}";
const DYN_MP: &str = "\u{E52C}";
const DYN_MF: &str = "\u{E52D}";
const DYN_F: &str = "\u{E522}";
const DYN_FF: &str = "\u{E52F}";
const DYN_FFF: &str = "\u{E530}";

/// Compact draw scene sent from Rust to the HTML5 Canvas renderer.
/// Uses semantic color roles so themes & palettes swap instantaneously on the frontend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutScene {
    pub width: f32,
    pub height: f32,
    pub staff_space: f32,
    pub primitives: Vec<DrawPrimitive>,
    /// Marks at the start of bars with the wrong number of beats. Kept apart so the user can
    /// hide them.
    pub bar_warnings: Vec<DrawPrimitive>,
    /// Where words are being typed, if they are.
    pub lyric_field: Option<LyricField>,
    /// The part of the page to keep in view.
    pub cursor: CursorBox,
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
    pub y: f32,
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
}

/// Left edge of the first item on every staff.
pub(crate) fn first_item_x(score: &Score) -> f32 {
    score.metadata.margin_left + 16.0
}

pub(crate) fn first_staff_top(score: &Score) -> f32 {
    score.metadata.margin_top + 56.0
}

/// Pairs a compiled timeline with positions on the page. Staves can be at different places in a
/// repeat, so each has its own playhead.
pub fn build_playhead(score: &Score, timeline: &Timeline) -> Vec<PlayheadTrack> {
    let rows = StaffRows::new(&score.staves);
    system_item_xs(&score.staves, first_item_x(score))
        .iter()
        .zip(&timeline.tracks)
        .enumerate()
        .map(|(i, (xs, track))| {
            PlayheadTrack {
                y: first_staff_top(score) + rows.tops[i] - 12.0,
                height: 4.0 * STAFF_LINE_SPACING + 24.0,
                steps: track
                    .steps
                    .iter()
                    .map(|s| PlayheadStep {
                        seconds: s.seconds,
                        x: head_center(score.staves[i].items.get(s.item_index), xs[s.item_index]),
                    })
                    .collect(),
                end_seconds: track.end_seconds,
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
        _ => x + 16.0,
    }
}

/// Left and right edge of an item at `x`, for selecting it; `None` is the trailing slot.
pub(crate) fn item_span(item: Option<&StaffItem>, x: f32) -> (f32, f32) {
    let width = match item {
        Some(StaffItem::Barline(_)) => return (x + 4.0, x + 12.0),
        Some(StaffItem::Clef(_)) => 32.0,
        Some(StaffItem::KeySignature(fifths)) => f32::from(fifths.unsigned_abs()) * 11.0,
        Some(StaffItem::TimeSignature { .. } | StaffItem::Dynamic(_)) => 20.0,
        Some(StaffItem::Text(text)) => text.chars().count() as f32 * 6.5,
        Some(StaffItem::Tempo(_) | StaffItem::Ending(_)) => 0.0,
        Some(StaffItem::Note(_) | StaffItem::Chord(_) | StaffItem::Rest(_)) | None => {
            let center = head_center(item, x);
            return (center - 9.0, center + 9.0);
        }
    };
    (x, x + width)
}

/// Left edge of the notehead of an item at `x`.
fn head_left(item: &StaffItem, x: f32) -> f32 {
    let scale = if item.is_grace() { GRACE_SCALE } else { 1.0 };
    head_center(Some(item), x) - NOTEHEAD_HALF_WIDTH * scale
}

fn time_sig_glyphs(n: u8) -> String {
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

fn dynamic_glyph(d: DynamicMarking) -> Option<&'static str> {
    match d {
        DynamicMarking::Ppp => Some(DYN_PPP),
        DynamicMarking::Pp => Some(DYN_PP),
        DynamicMarking::P => Some(DYN_P),
        DynamicMarking::Mp => Some(DYN_MP),
        DynamicMarking::Mf => Some(DYN_MF),
        DynamicMarking::F => Some(DYN_F),
        DynamicMarking::Ff => Some(DYN_FF),
        DynamicMarking::Fff => Some(DYN_FFF),
        _ => None,
    }
}

pub fn build_layout(editor: &EditorState) -> LayoutScene {
    let score = &editor.score;
    let margin_left = score.metadata.margin_left;
    let margin_right = score.metadata.margin_right;
    let top_y = first_staff_top(score);

    let mut primitives = Vec::new();
    let mut bar_warnings = Vec::new();
    let mut lyric_field = None;
    let mut cursor = CursorBox::default();
    let mut max_x: f32 = 960.0;

    // Score title
    primitives.push(DrawPrimitive::Text {
        x: margin_left,
        y: score.metadata.margin_top,
        text: score.metadata.title.clone(),
        size: 26.0,
        color: "ink".to_string(),
        font: "title".to_string(),
        align: "left".to_string(),
    });

    // Compute x positions for the whole system first so total sheet width is known
    let staff_xs = system_item_xs(&score.staves, first_item_x(score));
    for end_x in staff_xs.iter().filter_map(|xs| xs.last()) {
        max_x = max_x.max(end_x + margin_right + 120.0);
    }

    let line_end_x = max_x - margin_right;
    let rows = StaffRows::new(&score.staves);
    let height = (top_y + rows.end + 64.0).max(460.0);

    // Behind the music
    for (staff_idx, xs) in staff_xs.iter().enumerate() {
        let Some(range) = editor.selection.as_ref().and_then(|s| s.on_staff(staff_idx)) else {
            continue;
        };
        let items = &score.staves[staff_idx].items;
        let span = |i: usize| item_span(items.get(i), xs[i]);
        // Wedge marks have no place of their own.
        let last = hairpins::item_before(items, range.end).unwrap_or(range.start);
        let left = span(hairpins::skip_marks(items, range.start)).0 - 5.0;
        primitives.push(DrawPrimitive::Rect {
            x: left,
            y: top_y + rows.tops[staff_idx] - 18.0,
            w: span(last).1 + 5.0 - left,
            h: 4.0 * STAFF_LINE_SPACING + 36.0,
            radius: 4.0,
            fill: Some("selection".to_string()),
            stroke: None,
        });
    }

    let item_ranges: Vec<Range<usize>> = score.staves.iter().map(|s| 0..s.items.len()).collect();
    primitives.extend(draw_system(
        score,
        &SystemSlice {
            item_ranges: &item_ranges,
            item_xs: &staff_xs,
            top_y,
            rows: &rows,
            left: margin_left,
            right: line_end_x,
        },
    ));

    // What only the editor shows: staff names, warnings and the cursor
    for (staff_idx, staff) in score.staves.iter().enumerate() {
        let staff_top = top_y + rows.tops[staff_idx];
        let center_y = staff_top + 2.0 * STAFF_LINE_SPACING; // Line 3 (Pos = 0)
        let staff_bottom = staff_top + 4.0 * STAFF_LINE_SPACING;

        // Staff name label
        primitives.push(DrawPrimitive::Text {
            x: margin_left,
            y: staff_top - 16.0,
            text: staff.name.to_uppercase(),
            size: 10.5,
            color: "muted".to_string(),
            font: "ui".to_string(),
            align: "left".to_string(),
        });

        let xs = &staff_xs[staff_idx];
        for opened_by in miscounted_bars(staff) {
            let x = match opened_by {
                None => margin_left + 7.0,
                // Clear of the repeat dots
                Some(i) if staff.items[i] == StaffItem::Barline(BarlineType::RepeatStart) => {
                    xs[i] + 21.0
                }
                Some(i) => xs[i] + 15.0,
            };
            draw_bar_warning(&mut bar_warnings, x, staff_top);
        }

        // Persistent cursor indicator on active staff
        if staff_idx == editor.cursor.staff_index {
            let slot = editor.cursor.item_index.min(xs.len() - 1);
            let cx = head_center(staff.items.get(slot), xs[slot]);
            let cy = center_y - (editor.cursor.pos as f32) * STEP_Y;
            lyric_field = editor.lyric_verse.map(|verse| LyricField {
                verse,
                text: shown_text(&staff.items, slot, verse),
                x: cx,
                y: top_y + rows.lyrics[staff_idx] + f32::from(verse) * VERSE_GAP,
            });

            cursor = CursorBox {
                x: cx,
                y: staff_top.min(cy) - 40.0,
                height: staff_bottom.max(cy) + 40.0 - (staff_top.min(cy) - 40.0),
            };

            // Soft rounded guide pill behind active slot
            primitives.push(DrawPrimitive::Rect {
                x: cx - 12.0,
                y: staff_top - 12.0,
                w: 24.0,
                h: (staff_bottom - staff_top) + 24.0,
                radius: 6.0,
                fill: Some("accent-soft".to_string()),
                stroke: Some("accent-border".to_string()),
            });

            // Ledger lines when cursor sits outside the 5 staff lines
            draw_ledger_lines(&mut primitives, cx, center_y, editor.cursor.pos, "accent-border", 1.0);

            // Ghost notehead preview using real SMuFL notehead shape
            let scale = if editor.entry.grace { GRACE_SCALE } else { 1.0 };
            primitives.push(DrawPrimitive::Text {
                x: cx - NOTEHEAD_HALF_WIDTH * scale,
                y: cy,
                text: match editor.entry.duration.base {
                    DurationBase::Whole => NOTEHEAD_WHOLE,
                    DurationBase::Half => NOTEHEAD_HALF,
                    _ => NOTEHEAD_BLACK,
                }
                .to_string(),
                size: SMUF_EM * scale,
                color: "accent-ghost".to_string(),
                font: "smufl".to_string(),
                align: "left".to_string(),
            });
        }
    }

    LayoutScene {
        width: max_x,
        height,
        staff_space: STAFF_LINE_SPACING,
        primitives,
        bar_warnings,
        lyric_field,
        cursor,
    }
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
    pub left: f32,
    pub right: f32,
}

/// Draws the staff lines and music of one system, without anything that only the editor shows.
pub(crate) fn draw_system(score: &Score, slice: &SystemSlice) -> Vec<DrawPrimitive> {
    let SystemSlice {
        item_ranges,
        item_xs,
        top_y,
        rows,
        left,
        right,
    } = *slice;
    let mut primitives = Vec::new();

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

    for (staff_idx, staff) in score.staves.iter().enumerate() {
        let drawn = primitives.len();
        let staff_top = top_y + rows.tops[staff_idx];
        let center_y = staff_top + 2.0 * STAFF_LINE_SPACING; // Line 3 (Pos = 0)
        let staff_bottom = staff_top + 4.0 * STAFF_LINE_SPACING;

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

        let xs = &item_xs[staff_idx];
        let notehead_xs: Vec<f32> = staff.items.iter().zip(xs).map(|(item, x)| head_left(item, *x)).collect();
        let range = item_ranges[staff_idx].clone();
        let beams = layout_beams(staff, range.clone(), &notehead_xs, center_y);

        // Draw staff items
        for (item_idx, item) in staff.items.iter().enumerate().take(range.end).skip(range.start) {
            let x = xs[item_idx];
            match item {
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
                        text: time_sig_glyphs(*numerator),
                        size: SMUF_EM,
                        color: "ink".to_string(),
                        font: "smufl".to_string(),
                        align: "center".to_string(),
                    });
                    primitives.push(DrawPrimitive::Text {
                        x: x + 10.0,
                        y: staff_top + 3.0 * STAFF_LINE_SPACING,
                        text: time_sig_glyphs(*denominator),
                        size: SMUF_EM,
                        color: "ink".to_string(),
                        font: "smufl".to_string(),
                        align: "center".to_string(),
                    });
                }
                StaffItem::Barline(kind) => {
                    draw_barline(&mut primitives, x + 8.0, staff_top, staff_bottom, *kind);
                }
                StaffItem::Note(_) | StaffItem::Chord(_) => {
                    let stem = beams.stems.get(&item_idx).copied();
                    draw_note_stack(&mut primitives, head_center(Some(item), x), center_y, item.notes(), stem);
                }
                StaffItem::Rest(dur) => {
                    draw_rest(&mut primitives, x + 16.0, staff_top, center_y, *dur);
                }
                StaffItem::Dynamic(d) => {
                    if let Some(glyph) = dynamic_glyph(*d) {
                        primitives.push(DrawPrimitive::Text {
                            x: x + 10.0,
                            y: staff_bottom + 28.0,
                            text: glyph.to_string(),
                            size: SMUF_EM * 0.9,
                            color: "ink".to_string(),
                            font: "smufl".to_string(),
                            align: "center".to_string(),
                        });
                    }
                }
                StaffItem::Tempo(bpm) => {
                    primitives.push(DrawPrimitive::Text {
                        x,
                        y: staff_top - 26.0,
                        text: format!("♩ = {bpm}"),
                        size: 12.0,
                        color: "ink".to_string(),
                        font: "ui".to_string(),
                        align: "left".to_string(),
                    });
                }
                StaffItem::Ending(_) => {} // drawn as a bracket below
                StaffItem::Text(text) => {
                    primitives.push(DrawPrimitive::Text {
                        x,
                        y: staff_bottom + 26.0,
                        text: text.clone(),
                        size: 12.0,
                        color: "muted".to_string(),
                        font: "italic".to_string(),
                        align: "left".to_string(),
                    });
                }
            }
        }

        draw_lyrics(
            &mut primitives,
            &staff.items,
            range.clone(),
            xs,
            top_y + rows.lyrics[staff_idx],
            right,
        );
        for span in ending_spans(&staff.items) {
            let (start, end) = (span.start.max(range.start), span.end.min(range.end));
            if start < end || (range.contains(&span.start) && range.contains(&span.end)) {
                // From the barline in front, or from the edge when it began on an earlier system
                let x1 = match staff.items[..span.start].last() {
                    _ if span.start < range.start => left,
                    Some(StaffItem::Barline(_)) if span.start > range.start => xs[span.start - 1] + 8.0,
                    _ => xs[span.start],
                };
                let x2 = if span.end < range.end { xs[span.end] + 8.0 } else { xs[range.end].min(right) };
                let highest = staff.items[start..end].iter().flat_map(|i| i.notes()).map(|n| n.pos).max();
                let y = (staff_top - 30.0).min(center_y - highest.unwrap_or(0) as f32 * STEP_Y - 34.0);
                draw_ending(&mut primitives, &span, x1, x2, y, &range);
            }
        }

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
        for label in &beams.triplets {
            // Center over the stems, which sit on opposite sides of the notehead.
            let stem_dx = if label.up { NOTEHEAD_HALF_WIDTH * 2.0 } else { 0.0 };
            let y = label.y + if label.up { -5.0 } else { 13.0 };
            draw_triplet_numeral(&mut primitives, label.x + stem_dx, y);
        }
        draw_hairpins(&mut primitives, drawn, &staff.items, range, xs, staff_bottom);
    }
    primitives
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
    match kind {
        BarlineType::Single => {
            out.push(DrawPrimitive::Line {
                x1: x,
                y1: top,
                x2: x,
                y2: bottom,
                color: "ink".to_string(),
                width: 1.3,
            });
        }
        BarlineType::Double => {
            for dx in [-2.2, 2.2] {
                out.push(DrawPrimitive::Line {
                    x1: x + dx,
                    y1: top,
                    x2: x + dx,
                    y2: bottom,
                    color: "ink".to_string(),
                    width: 1.2,
                });
            }
        }
        BarlineType::Final => {
            out.push(DrawPrimitive::Line {
                x1: x - 3.5,
                y1: top,
                x2: x - 3.5,
                y2: bottom,
                color: "ink".to_string(),
                width: 1.2,
            });
            out.push(DrawPrimitive::Line {
                x1: x + 2.0,
                y1: top,
                x2: x + 2.0,
                y2: bottom,
                color: "ink".to_string(),
                width: 3.6,
            });
        }
        BarlineType::RepeatStart | BarlineType::RepeatEnd => {
            out.push(DrawPrimitive::Line {
                x1: x,
                y1: top,
                x2: x,
                y2: bottom,
                color: "ink".to_string(),
                width: 3.0,
            });
            let dot_x = if matches!(kind, BarlineType::RepeatStart) {
                x + 6.5
            } else {
                x - 6.5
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

fn draw_triplet_numeral(out: &mut Vec<DrawPrimitive>, x: f32, y: f32) {
    out.push(DrawPrimitive::Text {
        x,
        y,
        text: "3".to_string(),
        size: 11.5,
        color: "muted".to_string(),
        font: "italic".to_string(),
        align: "center".to_string(),
    });
}

/// Draws a note or chord. `beamed` replaces its own stem, flag and triplet numeral.
fn draw_note_stack(
    out: &mut Vec<DrawPrimitive>,
    cx: f32,
    center_y: f32,
    notes: &[NoteEvent],
    beamed: Option<BeamedStem>,
) {
    if notes.is_empty() {
        return;
    }
    let dur = notes[0].duration;
    let grace = notes[0].grace;
    let scale = if grace { GRACE_SCALE } else { 1.0 };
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
    let stem_up = beamed.map_or(grace || (min_pos + max_pos) < 0, |stem| stem.up);

    for note in notes {
        let cy = center_y - (note.pos as f32) * STEP_Y;
        draw_ledger_lines(out, cx, center_y, note.pos, "staff", scale);

        // Accidental
        if let Some(acc) = note.accidental {
            out.push(DrawPrimitive::Text {
                x: notehead_x - 14.0 * scale,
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
                x: notehead_x + (19.0 + (d as f32) * 6.5) * scale,
                y: dot_y,
                text: AUG_DOT.to_string(),
                size: em,
                color: "ink".to_string(),
                font: "smufl".to_string(),
                align: "left".to_string(),
            });
        }

        // Tie / slur curve
        if note.tie || note.slur {
            let dir = if stem_up { 1.0 } else { -1.0 };
            out.push(DrawPrimitive::ArcCurve {
                x1: cx + 5.0 * scale,
                y1: cy + dir * 7.0 * scale,
                cx: cx + 21.0 * scale,
                cy: cy + dir * 18.0 * scale,
                x2: cx + 37.0 * scale,
                y2: cy + dir * 7.0 * scale,
                color: if note.tie { "ink" } else { "muted" }.to_string(),
                width: 1.5,
            });
        }

        // Articulations (real SMuFL glyphs)
        let art_dir = if stem_up { 1.0 } else { -1.0 };
        let mut ay = cy + art_dir * 16.0 * scale;
        if note.articulations.staccato {
            out.push(DrawPrimitive::Text {
                x: cx,
                y: ay,
                text: if stem_up {
                    ART_STACCATO_BELOW
                } else {
                    ART_STACCATO_ABOVE
                }
                .to_string(),
                size: em,
                color: "ink".to_string(),
                font: "smufl".to_string(),
                align: "center".to_string(),
            });
            ay += art_dir * 9.0 * scale;
        }
        if note.articulations.tenuto {
            out.push(DrawPrimitive::Text {
                x: cx,
                y: ay,
                text: if stem_up {
                    ART_TENUTO_BELOW
                } else {
                    ART_TENUTO_ABOVE
                }
                .to_string(),
                size: em,
                color: "ink".to_string(),
                font: "smufl".to_string(),
                align: "center".to_string(),
            });
            ay += art_dir * 9.0 * scale;
        }
        if note.articulations.accent {
            out.push(DrawPrimitive::Text {
                x: cx,
                y: ay,
                text: if stem_up {
                    ART_ACCENT_BELOW
                } else {
                    ART_ACCENT_ABOVE
                }
                .to_string(),
                size: em,
                color: "ink".to_string(),
                font: "smufl".to_string(),
                align: "center".to_string(),
            });
        }
    }

    // Stem + SMuFL flags (renderer snaps x to active font's exact stem anchor!)
    if has_stem {
        let top_y = center_y - (max_pos as f32) * STEP_Y;
        let bot_y = center_y - (min_pos as f32) * STEP_Y;
        let stem_len = 3.5 * STAFF_LINE_SPACING * scale; // Standard 3.5 staff spaces
        let (y_start, y_end) = if stem_up {
            (bot_y - 2.0, top_y - stem_len)
        } else {
            (top_y + 2.0, bot_y + stem_len)
        };
        let y_end = beamed.map_or(y_end, |stem| stem.y_end);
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

    // Triplet numeral
    if dur.triplet && beamed.is_none() {
        let label_y = center_y - (max_pos as f32) * STEP_Y - 46.0 * scale;
        draw_triplet_numeral(out, cx, label_y);
    }
}

fn draw_rest(
    out: &mut Vec<DrawPrimitive>,
    cx: f32,
    staff_top: f32,
    center_y: f32,
    dur: Duration,
) {
    // SMuFL baseline rules: whole rest hangs from line 4; half & others sit on line 3.
    let (glyph, gy) = match dur.base {
        DurationBase::Whole => (REST_WHOLE, staff_top + 1.0 * STAFF_LINE_SPACING),
        DurationBase::Half => (REST_HALF, center_y),
        DurationBase::Quarter => (REST_QUARTER, center_y),
        DurationBase::Eighth => (REST_8TH, center_y),
        DurationBase::Sixteenth => (REST_16TH, center_y),
        DurationBase::ThirtySecond => (REST_32ND, center_y),
        DurationBase::SixtyFourth => (REST_64TH, center_y),
    };
    out.push(DrawPrimitive::Text {
        x: cx - 7.0,
        y: gy,
        text: glyph.to_string(),
        size: SMUF_EM,
        color: "ink".to_string(),
        font: "smufl".to_string(),
        align: "left".to_string(),
    });

    for d in 0..dur.dots {
        out.push(DrawPrimitive::Text {
            x: cx + 11.0 + (d as f32) * 6.5,
            y: center_y - STEP_Y,
            text: AUG_DOT.to_string(),
            size: SMUF_EM,
            color: "ink".to_string(),
            font: "smufl".to_string(),
            align: "left".to_string(),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::EditorCommand;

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
        let tracks = build_playhead(&ed.score, &crate::playback::build_timeline(&ed.score));
        let xs: Vec<f32> = tracks[0].steps.iter().map(|s| s.x).collect();
        assert_eq!(xs, heads);
        assert!(xs[1] - xs[0] >= 4.0 * 34.0);
        assert!(tracks[1].y > tracks[0].y);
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
}
