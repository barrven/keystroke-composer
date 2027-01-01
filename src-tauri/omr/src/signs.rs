//! A second look at clefs and accidentals. The network that reads a staff symbol by symbol writes
//! what usually comes next, and gets rare signs wrong: old forms of the tenor clef, clef changes
//! within a line, double sharps and double flats. The small network here only looks at the picture.
//! It was trained by `tools/train_signs.py` and doesn't come from homr.

use rten::RunOptions;

use crate::image::Image;
use crate::models::{sigmoid, Network};
use crate::staves::{Staff, LINES};
use crate::Error;

/// The distance between two staff lines in the picture that the network gets, in pixels.
const UNIT: f32 = 10.0;
const HEIGHT: usize = 144;
/// The height of the top line in it.
const TOP_LINE: f32 = 52.0;
const MARGIN_AT_ENDS: f32 = 2.0;
/// The network halves the picture this often, so its width has to be a multiple.
const WIDTH_STEP: usize = 16;
/// Pixels of the picture for each place that the network tells about.
const STRIDE: usize = 4;
const KINDS: [Kind; 8] = [
    Kind::GClef,
    Kind::FClef,
    Kind::CClef,
    Kind::Accidental(-1),
    Kind::Accidental(1),
    Kind::Accidental(0),
    Kind::Accidental(2),
    Kind::Accidental(-2),
];
const LEAST_CERTAINTY: f32 = 0.3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    GClef,
    FClef,
    CClef,
    /// By how many semitones it raises a note, 0 for a natural.
    Accidental(i32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sign {
    pub kind: Kind,
    /// Its middle on the page, in pixels.
    pub x: f32,
    /// The line or space it stands for, counted up from 0 for the bottom line.
    pub step: f32,
    pub certainty: f32,
}

/// The staff with straight lines, always at the same heights and equally large. Returns the place
/// of its left edge on the page, too.
pub fn straighten(page: &Image, staff: &Staff) -> (Image, f32) {
    let scale = staff.unit / UNIT;
    let left = staff.left - MARGIN_AT_ENDS * staff.unit;
    let width = (staff.right() + MARGIN_AT_ENDS * staff.unit - left) / scale;
    let width = (width as usize).next_multiple_of(WIDTH_STEP);
    let mut image = Image::new(width, HEIGHT, 255);
    for x in 0..width {
        let lines = [0.25, 0.75].map(|part| {
            let page_x = left + (x as f32 + part) * scale;
            let lines = staff.lines_at(page_x);
            (page_x, lines[0], (lines[LINES - 1] - lines[0]) / (LINES - 1) as f32)
        });
        for y in 0..HEIGHT {
            let mut sum = 0.0;
            for (page_x, top, unit) in lines {
                for part in [-0.25, 0.25] {
                    let from_top = (y as f32 + part - TOP_LINE) / UNIT;
                    sum += page.sample(page_x, top + from_top * unit, 255.0);
                }
            }
            image.pixels[y * width + x] = (sum / 4.0).round() as u8;
        }
    }
    (image, left)
}

/// The clefs and accidentals on a staff, from left to right.
pub fn find_signs(
    page: &Image,
    staff: &Staff,
    network: &Network,
    options: &RunOptions,
) -> Result<Vec<Sign>, Error> {
    let (image, left) = straighten(page, staff);
    let count = image.pixels.len() as f32;
    let mean = image.pixels.iter().map(|&p| p as f32).sum::<f32>() / count;
    let variance = image.pixels.iter().map(|&p| (p as f32 - mean).powi(2)).sum::<f32>() / count;
    let input: Vec<f32> =
        image.pixels.iter().map(|&p| (p as f32 - mean) / (variance.sqrt() + 1.0)).collect();
    let scores = network.run([1, 1, HEIGHT, image.width], &input, Some(options))?.swap_remove(0);

    let (rows, columns) = (HEIGHT / STRIDE, image.width / STRIDE);
    let at = |plane: usize, row: usize, column: usize| scores[(plane * rows + row) * columns + column];
    let mut found: Vec<Sign> = Vec::new();
    for (plane, kind) in KINDS.into_iter().enumerate() {
        for row in 0..rows {
            for column in 0..columns {
                let score = at(plane, row, column);
                let is_peak = || {
                    let rows = row.saturating_sub(1)..=(row + 1).min(rows - 1);
                    let columns = column.saturating_sub(1)..=(column + 1).min(columns - 1);
                    rows.flat_map(|r| columns.clone().map(move |c| (r, c))).all(|(r, c)| {
                        let other = at(plane, r, c);
                        other < score || other == score && (r, c) >= (row, column)
                    })
                };
                let certainty = sigmoid(score);
                if certainty < LEAST_CERTAINTY || !is_peak() {
                    continue;
                }
                let place = |i: usize, offset: f32| (i as f32 + offset + 0.5) * STRIDE as f32;
                let x = place(column, at(KINDS.len(), row, column));
                let y = place(row, at(KINDS.len() + 1, row, column));
                found.push(Sign {
                    kind,
                    x: left + x * staff.unit / UNIT,
                    step: 2.0 * ((LINES - 1) as f32 - (y - TOP_LINE) / UNIT),
                    certainty,
                });
            }
        }
    }
    // One sign can look like two kinds.
    found.sort_by(|a, b| b.certainty.total_cmp(&a.certainty));
    let mut signs: Vec<Sign> = Vec::new();
    for sign in found {
        let is_same = |other: &Sign| {
            let reach = if sign.is_clef() && other.is_clef() { (1.5, 9.0) } else { (0.6, 1.3) };
            (sign.x - other.x).abs() < reach.0 * staff.unit && (sign.step - other.step).abs() < reach.1
        };
        if !signs.iter().any(is_same) {
            signs.push(sign);
        }
    }
    signs.sort_by(|a, b| a.x.total_cmp(&b.x));
    Ok(signs)
}

impl Sign {
    pub fn is_clef(&self) -> bool {
        !matches!(self.kind, Kind::Accidental(_))
    }
}
