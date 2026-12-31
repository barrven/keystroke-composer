//! Reads the words on a page: lyrics, titles, tempo marks and playing instructions.
//!
//! One network finds the lines of text and another reads each of them. Both are PP-OCR models by
//! PaddleOCR, see `LICENSE-MODELS.md`.

use rten::RunOptions;

use crate::image::{connected, Image};
use crate::models::{Network, TextReader};
use crate::workers::in_parallel;
use crate::Error;

/// The network that finds text only takes pictures with sizes that are multiples of this.
const STEP: usize = 32;
/// The page is made this wide for finding text. Letters of lyrics are then about 15 pixels high.
const SEARCH_WIDTH: usize = 1280;
/// How sure the first network must be that a pixel, and a line as a whole, is text.
const TEXT_PIXEL: f32 = 0.3;
const TEXT_LINE: f32 = 0.5;
/// The marked areas are thinner than the text itself by this share of area to circumference.
const GROWTH: f32 = 1.6;
/// The height of the pictures that the second network reads.
const LINE_HEIGHT: usize = 48;
const SHORTEST: usize = 160;
const LONGEST: usize = 3200;
/// Darker than this is ink.
pub const INK: f32 = 140.0;
/// How much of a line's height the letters take, and how wide a space is at least.
const LETTERS: f32 = 0.6;
const SPACE: f32 = 0.16;
/// The same for text with so few letters that their usual distance isn't known.
const SPACE_IN_SHORT: f32 = 0.27;

/// A line of text on a page. Positions are in pixels of the page.
#[derive(Clone, Debug, PartialEq)]
pub struct TextLine {
    /// The characters and spaces, each with the x of its middle.
    pub letters: Vec<(char, f32)>,
    /// The middle of the line at its left end, and how far it falls per pixel to the right.
    pub left: f32,
    pub right: f32,
    pub middle: f32,
    pub slope: f32,
    pub height: f32,
    /// How sure the network is about its letters, up to 1.
    pub certainty: f32,
}

impl TextLine {
    pub fn text(&self) -> String {
        self.letters.iter().map(|&(letter, _)| letter).collect()
    }

    /// The middle of the line at `x`.
    pub fn y_at(&self, x: f32) -> f32 {
        self.middle + (x - self.left) * self.slope
    }
}

/// Finds and reads all text on a page. `progress` gets the share that is done.
pub fn read_text(
    page: &Image,
    places: &Network,
    reader: &TextReader,
    mut progress: impl FnMut(f32) -> Result<(), Error>,
) -> Result<Vec<TextLine>, Error> {
    let found = find_lines(page, places)?;
    progress(0.4)?;
    let read = in_parallel(
        found.len(),
        |line, options| read_line(page, &found[line], reader, options),
        |done| progress(0.4 + 0.6 * done as f32 / found.len() as f32),
    )?;
    Ok(read.into_iter().filter(|line| !line.letters.is_empty()).collect())
}

/// Finds the lines of text, still without letters.
fn find_lines(page: &Image, places: &Network) -> Result<Vec<TextLine>, Error> {
    let scale = SEARCH_WIDTH as f32 / page.width as f32;
    let steps = (page.height as f32 * scale / STEP as f32).round().max(1.0);
    let (width, height) = (SEARCH_WIDTH, steps as usize * STEP);
    let small = page.shrink(width, height);
    let plane: Vec<f32> = small.pixels.iter().map(|&p| p as f32 / 127.5 - 1.0).collect();
    let marked = places.run([1, 3, height, width], &plane.repeat(3), None)?.swap_remove(0);
    let to_page = (page.width as f32 / width as f32, page.height as f32 / height as f32);
    let areas = connected(marked.iter().map(|&p| p > TEXT_PIXEL).collect(), width);
    Ok(areas.iter().filter_map(|area| line_around(area, &marked, width, to_page)).collect())
}

fn line_around(area: &[usize], marked: &[f32], width: usize, to_page: (f32, f32)) -> Option<TextLine> {
    let certainty = area.iter().map(|&i| marked[i]).sum::<f32>() / area.len() as f32;
    if certainty < TEXT_LINE {
        return None;
    }
    let count = area.len() as f32;
    let x = |i: &usize| (i % width) as f32;
    let y = |i: &usize| (i / width) as f32;
    let left = area.iter().map(x).fold(f32::MAX, f32::min);
    let right = area.iter().map(x).fold(f32::MIN, f32::max) + 1.0;
    let (center_x, center_y) =
        (area.iter().map(x).sum::<f32>() / count, area.iter().map(y).sum::<f32>() / count);
    let spread: f32 = area.iter().map(|i| (x(i) - center_x).powi(2)).sum();
    let drift: f32 = area.iter().map(|i| (x(i) - center_x) * (y(i) - center_y)).sum();
    let long = right - left;
    let thick = count / long;
    // The direction of short words says nothing.
    let slope = if long > 6.0 * thick { drift / spread } else { 0.0 };
    let from_line = |i: &usize| y(i) - center_y - (x(i) - center_x) * slope;
    let top = area.iter().map(from_line).fold(f32::MAX, f32::min);
    let bottom = area.iter().map(from_line).fold(f32::MIN, f32::max) + 1.0;
    let tall = bottom - top;
    if tall < 3.0 || long < 3.0 || tall > 2.0 * long || slope.abs() > 0.1 {
        return None;
    }
    let growth = GROWTH * long * tall / (2.0 * (long + tall));
    let start = left - growth;
    let middle = center_y + (top + bottom) / 2.0 + (start - center_x) * slope;
    Some(TextLine {
        letters: Vec::new(),
        left: start * to_page.0,
        right: (right + growth) * to_page.0,
        middle: middle * to_page.1,
        slope: slope * to_page.1 / to_page.0,
        height: (tall + 2.0 * growth) * to_page.1,
        certainty: 0.0,
    })
}

pub fn read_line(
    page: &Image,
    line: &TextLine,
    reader: &TextReader,
    options: &RunOptions,
) -> Result<TextLine, Error> {
    let scale = line.height / LINE_HEIGHT as f32;
    let used = ((line.right - line.left) / scale).round().max(1.0) as usize;
    let width = used.clamp(SHORTEST, LONGEST).next_multiple_of(8);
    // Beyond the end of the line the network was trained with gray, which is 0 here.
    let mut plane = vec![0f32; width * LINE_HEIGHT];
    for (row, pixels) in plane.chunks_exact_mut(width).enumerate() {
        let from_middle = (row as f32 + 0.5 - LINE_HEIGHT as f32 / 2.0) * scale;
        for (column, pixel) in pixels.iter_mut().enumerate().take(used) {
            let x = line.left + (column as f32 + 0.5) * scale;
            *pixel = page.sample(x, line.y_at(x) + from_middle, 255.0) / 127.5 - 1.0;
        }
    }
    let read = reader.read([1, 3, LINE_HEIGHT, width], &plane.repeat(3), options)?;
    let certainty = read.iter().map(|l| l.certainty).sum::<f32>() / read.len().max(1) as f32;
    let letters = read.into_iter().map(|l| (l.letter, line.left + l.place * width as f32 * scale));
    let letters = with_spaces(page, line, letters.collect());
    Ok(TextLine { letters, certainty, ..line.clone() })
}

/// The network often leaves out narrow spaces. Adds them where there is no ink for a while.
fn with_spaces(page: &Image, line: &TextLine, letters: Vec<(char, f32)>) -> Vec<(char, f32)> {
    let half = line.height * LETTERS / 2.0;
    let is_empty = |x: f32| {
        let y = line.y_at(x);
        let mut row = y - half;
        while row <= y + half {
            if page.sample(x, row, 255.0) < INK {
                return false;
            }
            row += 1.0;
        }
        true
    };
    // The widest gap between each letter and the next: its width and middle.
    let gaps: Vec<Option<(f32, f32)>> = letters
        .windows(2)
        .map(|pair| {
            let [(a, from), (b, to)] = [pair[0], pair[1]];
            // Capital letters are often set apart.
            if !(a.is_alphabetic() && b.is_alphabetic()) || (a.is_uppercase() && b.is_uppercase()) {
                return None;
            }
            let (mut run, mut widest) = (0.0f32, (0.0, from));
            let mut x = from;
            while x <= to {
                run = if is_empty(x) { run + 1.0 } else { 0.0 };
                if run > widest.0 {
                    widest = (run, x - run / 2.0);
                }
                x += 1.0;
            }
            Some(widest)
        })
        .collect();
    let mut widths: Vec<f32> = gaps.iter().flatten().map(|gap| gap.0).collect();
    widths.sort_by(f32::total_cmp);
    let usual = widths.get(widths.len() / 2).copied().unwrap_or(0.0);
    let least = if widths.len() >= 4 { SPACE } else { SPACE_IN_SHORT } * line.height;
    let mut result: Vec<(char, f32)> = Vec::new();
    for (i, &letter) in letters.iter().enumerate() {
        result.push(letter);
        if let Some(&Some((width, middle))) = gaps.get(i) {
            let changes = letter.0.is_lowercase() && letters[i + 1].0.is_uppercase();
            if (width >= least && width > 2.5 * usual) || (changes && width > 0.0) {
                result.push((' ', middle));
            }
        }
    }
    result
}
