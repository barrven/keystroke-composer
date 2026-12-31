//! Finds rehearsal letters and numbers above the systems of a page, with or without a frame.

use rten::RunOptions;

use crate::image::{connected, Image};
use crate::models::TextReader;
use crate::staves::Staff;
use crate::text::{read_line, TextLine};
use crate::wedges::ink_of;
use crate::Error;

/// Lengths are in distances between staff lines.
const SMALLEST_FRAME: f32 = 1.8;
const LARGEST_FRAME: f32 = 7.0;
/// How far above its system a mark can be.
const FARTHEST: f32 = 9.0;
const FARTHEST_BARE: f32 = 5.0;
/// Capital letters without a frame are at least this high, others name chords or fingers.
const LEAST_BARE: f32 = 1.5;
/// How many times lines get a pixel thicker on each side.
const THICKENED: usize = 3;
const LEAST_CERTAINTY: f32 = 0.9;
const LEAST_CERTAINTY_BARE: f32 = 0.97;

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub text: String,
    pub left: f32,
    pub right: f32,
    pub middle: f32,
    /// The system that it is above.
    pub system: usize,
}

struct Box {
    left: usize,
    right: usize,
    top: usize,
    bottom: usize,
}

impl Box {
    fn around(area: &[usize], width: usize) -> Box {
        let x = || area.iter().map(|i| i % width);
        let y = || area.iter().map(|i| i / width);
        Box {
            left: x().min().unwrap_or(0),
            right: x().max().unwrap_or(0) + 1,
            top: y().min().unwrap_or(0),
            bottom: y().max().unwrap_or(0) + 1,
        }
    }

    fn width(&self) -> usize {
        self.right - self.left
    }

    fn height(&self) -> usize {
        self.bottom - self.top
    }
}

/// `firsts` are the top staves of the systems, and `texts` what was read on the page.
pub fn find_marks(
    page: &Image,
    staves: &[Staff],
    firsts: &[usize],
    texts: &[TextLine],
    reader: &TextReader,
) -> Result<Vec<Mark>, Error> {
    if staves.is_empty() {
        return Ok(Vec::new());
    }
    let unit = staves.iter().map(|staff| staff.unit).sum::<f32>() / staves.len() as f32;
    let ink = ink_of(page, (3.0 * unit) as usize);
    let mut marks: Vec<Mark> = Vec::new();
    // Thickened lines bridge the gaps that worn prints have, but can also run into their surroundings.
    let mut thick = ink.clone();
    let mut areas = connected(ink.clone(), page.width);
    for _ in 0..THICKENED {
        thick = thicker(&thick, page.width);
        areas.extend(connected(thick.clone(), page.width));
    }
    for area in areas {
        let frame = Box::around(&area, page.width);
        let sizes = SMALLEST_FRAME * unit..LARGEST_FRAME * unit;
        if !sizes.contains(&(frame.width() as f32)) || !sizes.contains(&(frame.height() as f32)) {
            continue;
        }
        let (x, y) = ((frame.left + frame.right) as f32 / 2.0, (frame.top + frame.bottom) as f32 / 2.0);
        if marks.iter().any(|m| (m.left..m.right).contains(&x) && (m.middle - y).abs() < unit) {
            continue;
        }
        let Some(system) = system_below(x, y, staves, firsts, FARTHEST) else {
            continue;
        };
        let Some(inside) = inside_of(&area, &frame, &ink, page, unit) else {
            continue;
        };
        let line = TextLine {
            letters: Vec::new(),
            left: 0.0,
            right: inside.width as f32,
            middle: inside.height as f32 / 2.0,
            slope: 0.0,
            height: inside.height as f32,
            certainty: 0.0,
        };
        let read = read_line(&inside, &line, reader, &RunOptions::default())?;
        if let Some(text) = name_of(&read.text()).filter(|_| read.certainty >= LEAST_CERTAINTY) {
            marks.push(Mark { text, left: frame.left as f32, right: frame.right as f32, middle: y, system });
        }
    }
    // Numbers at the start of every system count the bars.
    let is_number = |m: &Mark| m.text.starts_with(|c: char| c.is_ascii_digit());
    let is_at_start = |m: &Mark| m.left < staves[firsts[m.system]].left + 3.0 * unit;
    let counting = marks.iter().filter(|m| is_number(m) && is_at_start(m)).count();
    if counting >= 3 && counting + 1 >= firsts.len() {
        marks.retain(|m| !(is_number(m) && is_at_start(m)));
    }
    if marks.is_empty() {
        marks = bare_marks(&ink, page.width, staves, firsts, texts, unit);
    }
    marks.sort_by(|a, b| (a.system, a.left).partial_cmp(&(b.system, b.left)).unwrap_or(std::cmp::Ordering::Equal));
    Ok(marks)
}

/// The texts without the letters that were read in the marks.
pub fn without_marks(texts: Vec<TextLine>, marks: &[Mark], unit: f32) -> Vec<TextLine> {
    let is_in_mark = |x: f32, y: f32| {
        marks.iter().any(|m| (m.left..m.right).contains(&x) && (m.middle - y).abs() < 1.5 * unit)
    };
    texts
        .into_iter()
        .filter_map(|text| {
            let mut kept = text.clone();
            kept.letters.retain(|&(_, x)| !is_in_mark(x, text.y_at(x)));
            if kept.letters.len() < text.letters.len() {
                kept.left = kept.letters.iter().find(|(c, _)| *c != ' ')?.1;
            }
            Some(kept)
        })
        .collect()
}

fn thicker(ink: &[bool], width: usize) -> Vec<bool> {
    let near = |i: usize| ink.get(i).is_some_and(|ink| *ink);
    let thicker = |i: usize| ink[i] || near(i + 1) || near(i.wrapping_sub(1)) || near(i + width) || near(i.wrapping_sub(width));
    (0..ink.len()).map(thicker).collect()
}

fn system_below(x: f32, y: f32, staves: &[Staff], firsts: &[usize], farthest: f32) -> Option<usize> {
    let above = |staff: &Staff| (staff.lines_at(x)[0] - y) / staff.unit;
    let system = (0..firsts.len())
        .filter(|&s| (0.5..farthest).contains(&above(&staves[firsts[s]])))
        .min_by(|&a, &b| above(&staves[firsts[a]]).total_cmp(&above(&staves[firsts[b]])))?;
    let staff = &staves[firsts[system]];
    // It must not be closer to a staff above.
    let is_below = |other: &Staff| {
        let distance = (y - other.lines_at(x)[4]) / other.unit;
        distance > -4.0 && distance < 0.5
    };
    let is_beside = x < staff.left - 4.0 * staff.unit || x > staff.right() + staff.unit;
    (!is_beside && !staves.iter().any(is_below)).then_some(system)
}

/// What a closed frame has in it, on white, or `None` if the ink isn't a frame.
fn inside_of(area: &[usize], frame: &Box, ink: &[bool], page: &Image, unit: f32) -> Option<Image> {
    // With a margin, so that the outside is all around.
    let (width, height) = (frame.width() + 2, frame.height() + 2);
    let mut is_line = vec![false; width * height];
    for i in area {
        let (x, y) = (i % page.width - frame.left + 1, i / page.width - frame.top + 1);
        is_line[y * width + x] = true;
    }
    let mut is_outside = vec![false; width * height];
    let mut next = vec![0];
    is_outside[0] = true;
    while let Some(i) = next.pop() {
        let (x, y) = (i % width, i / width);
        let neighbors = [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)];
        for (x, y) in neighbors {
            if x < width && y < height && !is_line[y * width + x] && !is_outside[y * width + x] {
                is_outside[y * width + x] = true;
                next.push(y * width + x);
            }
        }
    }
    let area = is_outside.iter().filter(|outside| !**outside).count();
    // A circle fills 79% of its box.
    if (area as f32) < 0.7 * (frame.width() * frame.height()) as f32 {
        return None;
    }
    let thickness = thickness_of(&is_line, &is_outside, width)?;
    if thickness as f32 > 0.4 * unit + 2.0 * THICKENED as f32 {
        return None;
    }
    // Letters are the ink further inside than the line, which they often touch.
    let from_outside = distances(&is_outside, width);
    let mut letters = vec![false; width * height];
    let mut count = 0;
    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let i = y * width + x;
            let on_page = (frame.top + y - 1) * page.width + frame.left + x - 1;
            letters[i] = from_outside[i] > thickness as f32 + 1.5 && ink[on_page];
            count += letters[i] as usize;
        }
    }
    if (count as f32) < 0.15 * unit * unit || count as f32 > 0.6 * area as f32 {
        return None;
    }
    let marked: Vec<usize> = (0..letters.len()).filter(|&i| letters[i]).collect();
    let bounds = Box::around(&marked, width);
    if (bounds.height() as f32) < 0.3 * frame.height() as f32 || (bounds.height() as f32) < 0.8 * unit {
        return None;
    }
    let margin = (0.35 * bounds.height() as f32) as usize;
    let mut result = Image::new(bounds.width() + 2 * margin, bounds.height() + 2 * margin, 255);
    for y in 0..bounds.height() {
        for x in 0..bounds.width() {
            let i = (bounds.top + y) * width + bounds.left + x;
            // Also the lighter edges of the letters
            let near = |i: usize| letters.get(i).is_some_and(|l| *l);
            if near(i) || near(i + 1) || near(i.wrapping_sub(1)) || near(i + width) || near(i.wrapping_sub(width)) {
                let on_page = (frame.top + bounds.top + y - 1) * page.width + frame.left + bounds.left + x - 1;
                result.pixels[(y + margin) * result.width + x + margin] = page.pixels[on_page];
            }
        }
    }
    Some(result)
}

/// How thick the line around the outside is, or `None` if more than half of it isn't a thin line.
fn thickness_of(is_line: &[bool], is_outside: &[bool], width: usize) -> Option<usize> {
    let height = is_line.len() / width;
    let run = |line: &mut dyn Iterator<Item = usize>| {
        line.skip_while(|&i| is_outside[i]).take_while(|&i| is_line[i]).count()
    };
    let mut runs = Vec::new();
    for y in 1..height - 1 {
        runs.push(run(&mut (0..width).map(|x| y * width + x)));
        runs.push(run(&mut (0..width).rev().map(|x| y * width + x)));
    }
    for x in 1..width - 1 {
        runs.push(run(&mut (0..height).map(|y| y * width + x)));
        runs.push(run(&mut (0..height).rev().map(|y| y * width + x)));
    }
    runs.sort_unstable();
    let median = runs[runs.len() / 2].max(1);
    let thin = runs.iter().filter(|run| **run <= 2 * median + 1).count();
    (thin as f32 >= 0.5 * runs.len() as f32).then_some(median)
}

/// How far each pixel is from the closest one outside.
fn distances(is_outside: &[bool], width: usize) -> Vec<f32> {
    let height = is_outside.len() / width;
    let mut result: Vec<f32> = is_outside.iter().map(|o| if *o { 0.0 } else { f32::MAX }).collect();
    // All of the edge is outside.
    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let i = y * width + x;
            let near = (result[i - 1] + 1.0).min(result[i - width] + 1.0);
            let near = near.min(result[i - width - 1] + 1.4).min(result[i - width + 1] + 1.4);
            result[i] = result[i].min(near);
        }
    }
    for y in (1..height - 1).rev() {
        for x in (1..width - 1).rev() {
            let i = y * width + x;
            let near = (result[i + 1] + 1.0).min(result[i + width] + 1.0);
            let near = near.min(result[i + width + 1] + 1.4).min(result[i + width - 1] + 1.4);
            result[i] = result[i].min(near);
        }
    }
    result
}

/// The text of a mark: one or two letters or a number, possibly together, such as "B2".
fn name_of(text: &str) -> Option<String> {
    let text = text.trim().trim_matches(|c: char| "[](){}|.".contains(c)).trim();
    let letters = text.chars().take_while(char::is_ascii_uppercase).count();
    let digits = text[letters..].chars().take_while(char::is_ascii_digit).count();
    let is_mark = letters + digits == text.len() && letters + digits > 0 && letters <= 2 && digits <= 3;
    // Two different letters are an abbreviation.
    let is_word = letters == 2 && text.as_bytes()[0] != text.as_bytes()[1];
    (is_mark && !is_word && !text.starts_with('0')).then(|| text.to_string())
}

/// Large capital letters without a frame. Numbers without one are fingerings, endings or bars.
fn bare_marks(
    ink: &[bool],
    width: usize,
    staves: &[Staff],
    firsts: &[usize],
    texts: &[TextLine],
    unit: f32,
) -> Vec<Mark> {
    let mut marks: Vec<Mark> = Vec::new();
    for text in texts.iter().filter(|t| t.certainty >= LEAST_CERTAINTY_BARE) {
        let content = text.text();
        let content = content.trim();
        let mut letters = content.chars();
        let (Some('A'..='Z'), None) = (letters.next(), letters.next()) else {
            continue;
        };
        let x = (text.left + text.right) / 2.0;
        let y = text.y_at(x);
        let Some(system) = system_below(x, y, staves, firsts, FARTHEST_BARE) else {
            continue;
        };
        let rows = (y - text.height / 2.0).max(0.0) as usize..((y + text.height / 2.0) as usize).min(ink.len() / width);
        let columns = text.left.max(0.0) as usize..(text.right as usize).min(width);
        let high = rows.filter(|row| columns.clone().any(|x| ink[row * width + x])).count();
        if high as f32 >= LEAST_BARE * unit {
            marks.push(Mark { text: content.to_string(), left: text.left, right: text.right, middle: y, system });
        }
    }
    // They follow the alphabet, unlike the names of chords and what only looks like a letter. One
    // alone can also be an "F" for forte.
    marks.sort_by(|a, b| (a.system, a.left).partial_cmp(&(b.system, b.left)).unwrap_or(std::cmp::Ordering::Equal));
    let follows = marks.windows(2).all(|pair| {
        let step = pair[1].text.as_bytes()[0] as i32 - pair[0].text.as_bytes()[0] as i32;
        // Often without a J
        step == 1 || (step == 2 && pair[0].text == "I")
    });
    if follows && marks.len() > 1 { marks } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNIT: f32 = 10.0;

    fn draw(page: &mut Image, columns: std::ops::Range<usize>, rows: std::ops::Range<usize>) {
        for y in rows {
            page.pixels[y * page.width..][columns.clone()].fill(0);
        }
    }

    fn inside(page: &Image) -> Option<Image> {
        let ink = ink_of(page, 30);
        let area = connected(ink.clone(), page.width).into_iter().max_by_key(Vec::len)?;
        inside_of(&area, &Box::around(&area, page.width), &ink, page, UNIT)
    }

    #[test]
    fn a_frame_has_a_letter_in_it() {
        let mut page = Image::new(200, 200, 255);
        for (columns, rows) in [(50..90, 50..52), (50..90, 88..90), (50..52, 50..90), (88..90, 50..90)] {
            draw(&mut page, columns, rows);
        }
        assert!(inside(&page).is_none(), "an empty box");
        // An I that touches the line
        draw(&mut page, 68..73, 60..90);
        assert!(inside(&page).is_some());
        // A gap in the line
        for y in 60..70 {
            page.pixels[y * 200 + 50..][..2].fill(255);
        }
        assert!(inside(&page).is_none());
    }

    #[test]
    fn notes_are_not_frames() {
        let mut page = Image::new(200, 200, 255);
        draw(&mut page, 50..80, 50..80);
        assert!(inside(&page).is_none());
    }

    #[test]
    fn names_of_marks() {
        for text in ["A", " B ", "[C]", "AA", "12", "104", "B2"] {
            assert!(name_of(text).is_some(), "{text}");
        }
        for text in ["", "mf", "Cl", "DS", "1234", "0", "#", "A tempo"] {
            assert_eq!(name_of(text), None);
        }
    }

    #[test]
    fn marks_belong_to_the_system_below() {
        let staff = |top: f32| {
            let lines = std::array::from_fn(|i| top + UNIT * i as f32);
            Staff { left: 100.0, columns: vec![lines; 1000 / crate::staves::COLUMN + 1], unit: UNIT }
        };
        let staves = [staff(100.0), staff(200.0), staff(400.0)];
        let above = |x, y| system_below(x, y, &staves, &[0, 2], FARTHEST);
        assert_eq!(above(300.0, 70.0), Some(0));
        assert_eq!(above(300.0, 360.0), Some(1));
        assert_eq!(above(300.0, 170.0), None, "inside a system");
        assert_eq!(above(300.0, 260.0), None, "just below a staff");
        assert_eq!(above(20.0, 360.0), None, "beside it");
    }
}
