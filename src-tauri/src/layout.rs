use serde::{Deserialize, Serialize};

use crate::beaming::{layout_beams, BeamedStem, BEAM_THICKNESS};
use crate::editor::EditorState;
use crate::model::{
    Accidental, BarlineType, ClefType, Duration, DurationBase, DynamicMarking, NoteEvent, Score,
    Staff, StaffItem,
};
use crate::playback::Timeline;

pub const STAFF_LINE_SPACING: f32 = 12.0; // Distance between adjacent staff lines (1 staff space)
pub const STEP_Y: f32 = STAFF_LINE_SPACING / 2.0; // One diatonic step (line or space)
pub const STAFF_GAP: f32 = 112.0; // Vertical distance between staff top lines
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
fn first_item_x(score: &Score) -> f32 {
    score.metadata.margin_left + 16.0
}

fn first_staff_top(score: &Score) -> f32 {
    score.metadata.margin_top + 56.0
}

/// Pairs a compiled timeline with positions on the page. Notes are not aligned by beat within
/// a bar, so each staff has its own playhead.
pub fn build_playhead(score: &Score, timeline: &Timeline) -> Vec<PlayheadTrack> {
    system_item_xs(&score.staves, first_item_x(score))
        .iter()
        .zip(&timeline.tracks)
        .enumerate()
        .map(|(i, (xs, track))| {
            PlayheadTrack {
                y: first_staff_top(score) + (i as f32) * STAFF_GAP - 12.0,
                height: 4.0 * STAFF_LINE_SPACING + 24.0,
                steps: track
                    .steps
                    .iter()
                    .map(|s| PlayheadStep {
                        seconds: s.seconds,
                        x: xs[s.item_index] + 16.0,
                    })
                    .collect(),
                end_seconds: track.end_seconds,
            }
        })
        .collect()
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
    let height = (top_y + (score.staves.len() as f32) * STAFF_GAP + 64.0).max(460.0);

    // Subtle system connector bar joining multiple staves
    if score.staves.len() > 1 {
        let first_top = top_y;
        let last_bottom = top_y + ((score.staves.len() - 1) as f32) * STAFF_GAP + 4.0 * STAFF_LINE_SPACING;
        primitives.push(DrawPrimitive::Line {
            x1: margin_left,
            y1: first_top,
            x2: margin_left,
            y2: last_bottom,
            color: "ink".to_string(),
            width: 1.8,
        });
    }

    for (staff_idx, staff) in score.staves.iter().enumerate() {
        let staff_top = top_y + (staff_idx as f32) * STAFF_GAP;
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

        // 5 crisp staff lines
        for line in 0..5 {
            let ly = staff_top + (line as f32) * STAFF_LINE_SPACING;
            primitives.push(DrawPrimitive::Line {
                x1: margin_left,
                y1: ly,
                x2: line_end_x,
                y2: ly,
                color: "staff".to_string(),
                width: 1.0,
            });
        }

        // Opening barline
        primitives.push(DrawPrimitive::Line {
            x1: margin_left,
            y1: staff_top,
            x2: margin_left,
            y2: staff_bottom,
            color: "ink".to_string(),
            width: 1.6,
        });

        let xs = &staff_xs[staff_idx];
        let notehead_xs: Vec<f32> = xs.iter().map(|x| x + 16.0 - NOTEHEAD_HALF_WIDTH).collect();
        let beams = layout_beams(staff, &notehead_xs, center_y);

        // Draw staff items
        for (item_idx, item) in staff.items.iter().enumerate() {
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
                StaffItem::KeySignature(fifths) => {
                    let count = fifths.unsigned_abs().min(7);
                    let sym = if *fifths > 0 { ACC_SHARP } else { ACC_FLAT };
                    for i in 0..count {
                        let kx = x + (i as f32) * 11.0;
                        let offset_steps: i32 = if *fifths > 0 {
                            [4, 1, 5, 2, -1, 3, 0][i as usize]
                        } else {
                            [0, 3, -1, 2, -2, 1, -3][i as usize]
                        };
                        primitives.push(DrawPrimitive::Text {
                            x: kx,
                            y: center_y - (offset_steps as f32) * STEP_Y,
                            text: sym.to_string(),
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
                    draw_note_stack(&mut primitives, x + 16.0, center_y, item.notes(), stem);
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

        for beam in &beams.segments {
            primitives.push(DrawPrimitive::Beam {
                x1: beam.x1,
                y1: beam.y1,
                x2: beam.x2,
                y2: beam.y2,
                up: beam.up,
                thickness: BEAM_THICKNESS,
                color: "ink".to_string(),
            });
        }
        for label in &beams.triplets {
            // Center over the stems, which sit on opposite sides of the notehead.
            let stem_dx = if label.up { NOTEHEAD_HALF_WIDTH * 2.0 } else { 0.0 };
            let y = label.y + if label.up { -5.0 } else { 13.0 };
            draw_triplet_numeral(&mut primitives, label.x + stem_dx, y);
        }

        // Persistent cursor indicator on active staff
        if staff_idx == editor.cursor.staff_index {
            let cx = xs[editor.cursor.item_index.min(xs.len() - 1)] + 16.0;
            let cy = center_y - (editor.cursor.pos as f32) * STEP_Y;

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
            draw_ledger_lines(&mut primitives, cx, center_y, editor.cursor.pos, "accent-border");

            // Ghost notehead preview using real SMuFL notehead shape
            primitives.push(DrawPrimitive::Text {
                x: cx - 7.5,
                y: cy,
                text: match editor.entry.duration.base {
                    DurationBase::Whole => NOTEHEAD_WHOLE,
                    DurationBase::Half => NOTEHEAD_HALF,
                    _ => NOTEHEAD_BLACK,
                }
                .to_string(),
                size: SMUF_EM,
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
    }
}

/// X position of every item on every staff, plus one trailing insertion slot per staff.
///
/// The Nth bar spans the same width on all staves: it is as wide as its widest staff needs,
/// so the Nth barlines line up vertically. A staff whose Nth bar has no closing barline yet
/// still counts toward that width, keeping its notes from spilling under the next bar.
fn system_item_xs(staves: &[Staff], start_x: f32) -> Vec<Vec<f32>> {
    // Width of each bar's contents, excluding the barline that closes it
    let mut bar_widths: Vec<f32> = Vec::new();
    for staff in staves {
        for (bar, items) in staff.items.split(is_barline).enumerate() {
            let width: f32 = items.iter().map(item_advance).sum();
            if bar == bar_widths.len() {
                bar_widths.push(width);
            } else {
                bar_widths[bar] = bar_widths[bar].max(width);
            }
        }
    }

    staves
        .iter()
        .map(|staff| {
            let mut bar = 0;
            let mut bar_start = start_x;
            let mut x = start_x;
            let mut xs = Vec::with_capacity(staff.items.len() + 1);
            for item in &staff.items {
                if is_barline(item) {
                    x = bar_start + bar_widths[bar];
                }
                xs.push(x);
                x += item_advance(item);
                if is_barline(item) {
                    bar += 1;
                    bar_start = x;
                }
            }
            xs.push(x); // trailing insertion slot
            xs
        })
        .collect()
}

fn is_barline(item: &StaffItem) -> bool {
    matches!(item, StaffItem::Barline(_))
}

fn item_advance(item: &StaffItem) -> f32 {
    match item {
        StaffItem::Clef(_) => 48.0,
        StaffItem::KeySignature(fifths) => {
            if *fifths == 0 {
                0.0
            } else {
                (fifths.unsigned_abs().min(7) as f32) * 11.0 + 12.0
            }
        }
        StaffItem::TimeSignature { .. } => 34.0,
        StaffItem::Barline(_) => 26.0,
        StaffItem::Note(n) => note_spacing(n.duration),
        StaffItem::Chord(notes) => notes
            .first()
            .map(|n| note_spacing(n.duration))
            .unwrap_or(42.0),
        StaffItem::Rest(d) => note_spacing(*d),
        StaffItem::Dynamic(_) => 26.0,
        StaffItem::Tempo(_) => 14.0,
        StaffItem::Text(t) => (t.len() as f32 * 6.5).max(22.0),
    }
}

fn note_spacing(dur: Duration) -> f32 {
    match dur.base {
        DurationBase::Whole => 72.0,
        DurationBase::Half => 56.0,
        DurationBase::Quarter => 44.0,
        DurationBase::Eighth => 38.0,
        DurationBase::Sixteenth => 34.0,
        DurationBase::ThirtySecond => 32.0,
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
) {
    let half_w = 11.5;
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
    let notehead_x = cx - NOTEHEAD_HALF_WIDTH;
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
    let stem_up = beamed.map_or((min_pos + max_pos) < 0, |stem| stem.up);

    for note in notes {
        let cy = center_y - (note.pos as f32) * STEP_Y;
        draw_ledger_lines(out, cx, center_y, note.pos, "staff");

        // Accidental
        if let Some(acc) = note.accidental {
            out.push(DrawPrimitive::Text {
                x: notehead_x - 14.0,
                y: cy,
                text: accidental_glyph(acc).to_string(),
                size: SMUF_EM,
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
            size: SMUF_EM,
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
                x: notehead_x + 19.0 + (d as f32) * 6.5,
                y: dot_y,
                text: AUG_DOT.to_string(),
                size: SMUF_EM,
                color: "ink".to_string(),
                font: "smufl".to_string(),
                align: "left".to_string(),
            });
        }

        // Tie / slur curve
        if note.tie || note.slur {
            let dir = if stem_up { 1.0 } else { -1.0 };
            out.push(DrawPrimitive::ArcCurve {
                x1: cx + 5.0,
                y1: cy + dir * 7.0,
                cx: cx + 21.0,
                cy: cy + dir * 18.0,
                x2: cx + 37.0,
                y2: cy + dir * 7.0,
                color: if note.tie { "ink" } else { "muted" }.to_string(),
                width: 1.5,
            });
        }

        // Articulations (real SMuFL glyphs)
        let art_dir = if stem_up { 1.0 } else { -1.0 };
        let mut ay = cy + art_dir * 16.0;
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
                size: SMUF_EM,
                color: "ink".to_string(),
                font: "smufl".to_string(),
                align: "center".to_string(),
            });
            ay += art_dir * 9.0;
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
                size: SMUF_EM,
                color: "ink".to_string(),
                font: "smufl".to_string(),
                align: "center".to_string(),
            });
            ay += art_dir * 9.0;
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
                size: SMUF_EM,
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
        let stem_len = 3.5 * STAFF_LINE_SPACING; // Standard 3.5 staff spaces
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
        });
    }

    // Triplet numeral
    if dur.triplet && beamed.is_none() {
        let label_y = center_y - (max_pos as f32) * STEP_Y - 46.0;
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
        // A wider first bar on the other staff pushes the second note right.
        ed.score.staves[1]
            .items
            .extend(vec![StaffItem::Rest(Duration::default()); 4]);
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
        assert!(xs[1] - xs[0] > 4.0 * 44.0);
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

    fn staff(bars: &[(usize, DurationBase)], closed: bool) -> Staff {
        let mut staff = crate::model::Score::new_starter().staves.remove(0);
        for (i, (count, base)) in bars.iter().enumerate() {
            let rest = StaffItem::Rest(Duration {
                base: *base,
                ..Default::default()
            });
            staff.items.extend(std::iter::repeat(rest).take(*count));
            if closed || i + 1 < bars.len() {
                staff.items.push(StaffItem::Barline(BarlineType::Single));
            }
        }
        staff
    }

    fn barline_xs(staff: &Staff, xs: &[f32]) -> Vec<f32> {
        staff
            .items
            .iter()
            .zip(xs)
            .filter(|(item, _)| is_barline(item))
            .map(|(_, x)| *x)
            .collect()
    }

    #[test]
    fn barlines_align_across_all_staves() {
        use DurationBase::{Eighth, Quarter, Whole};
        // The widest staff differs from bar to bar, and key signatures differ in width
        let mut staves = vec![
            staff(&[(8, Eighth), (1, Whole), (4, Quarter)], true),
            staff(&[(1, Whole), (4, Quarter), (8, Eighth)], true),
            staff(&[(4, Quarter), (8, Eighth), (1, Whole)], true),
        ];
        staves[1].items[1] = StaffItem::KeySignature(-5);

        let xs = system_item_xs(&staves, 64.0);
        let expected = barline_xs(&staves[0], &xs[0]);
        assert_eq!(expected.len(), 3);
        for (staff, xs) in staves.iter().zip(&xs) {
            assert_eq!(barline_xs(staff, xs), expected);
            assert_eq!(xs.len(), staff.items.len() + 1);
            for (i, item) in staff.items.iter().enumerate() {
                assert!(xs[i] + item_advance(item) <= xs[i + 1]);
            }
        }
    }

    #[test]
    fn staves_with_fewer_or_unclosed_bars_still_align() {
        use DurationBase::{Eighth, Quarter, Whole};
        let staves = vec![
            staff(&[(1, Whole), (4, Quarter), (1, Whole)], true),
            staff(&[(8, Eighth), (8, Eighth)], false), // bar 2 has no barline yet
            staff(&[], true),
        ];

        let xs = system_item_xs(&staves, 64.0);
        let full = barline_xs(&staves[0], &xs[0]);
        assert_eq!(barline_xs(&staves[1], &xs[1]), full[..1]);
        // The unclosed bar 2 stays left of the barline that ends bar 2
        assert!(*xs[1].last().unwrap() <= full[1]);
    }
}
