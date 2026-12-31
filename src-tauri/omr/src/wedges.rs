//! Finds crescendo and diminuendo wedges: two thin, straight lines that meet at one end. No model
//! reads them.

use crate::image::{connected, Image};
use crate::staves::Staff;

/// How much darker than its surroundings ink is, and how far those go, in distances between lines.
const CONTRAST: f32 = 24.0;
const SURROUNDINGS: f32 = 1.5;
/// Lengths, also in distances between lines.
/// Shorter ones are accents.
const SHORTEST: f32 = 3.5;
const LEAST_OPENING: f32 = 0.4;
const LARGEST_OPENING: f32 = 3.0;
const THICKEST_LINE: f32 = 0.35;
/// How far a line may be from straight.
const BEND: f32 = 0.17;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wedge {
    pub left: f32,
    pub right: f32,
    pub middle: f32,
    pub is_crescendo: bool,
}

/// One of the lines, from left to right.
#[derive(Clone, Copy, Debug)]
struct Arm {
    left: f32,
    right: f32,
    /// Its height at both ends.
    from: f32,
    to: f32,
}

impl Arm {
    fn at(&self, x: f32) -> f32 {
        self.from + (self.to - self.from) * (x - self.left) / (self.right - self.left)
    }
}

/// All wedges on a page, outside of the staves.
pub fn find_wedges(page: &Image, staves: &[Staff]) -> Vec<Wedge> {
    if staves.is_empty() {
        return Vec::new();
    }
    let unit = staves.iter().map(|staff| staff.unit).sum::<f32>() / staves.len() as f32;
    let mut ink = ink_of(page, (SURROUNDINGS * unit) as usize);
    for staff in staves {
        for x in 0..page.width {
            let lines = staff.lines_at(x as f32);
            if (x as f32) < staff.left - unit || x as f32 > staff.right() + unit {
                continue;
            }
            let from = (lines[0] - 0.4 * unit).max(0.0) as usize;
            let to = ((lines[4] + 0.4 * unit).max(0.0) as usize).min(page.height);
            (from..to).for_each(|y| ink[y * page.width + x] = false);
        }
    }
    erase_upright(&mut ink, page.width, 2.0 * THICKEST_LINE * unit);
    let mut arms: Vec<Arm> = Vec::new();
    for area in connected(ink, page.width) {
        arms.extend(arms_of(&area, page.width, unit));
    }
    let arms = joined(arms, unit);
    let mut result: Vec<Wedge> = Vec::new();
    for (i, a) in arms.iter().enumerate() {
        for b in &arms[i + 1..] {
            result.extend(wedge_of(a, b, unit));
        }
    }
    // A line can only be in one wedge: the longest.
    result.sort_by(|a, b| (b.right - b.left).total_cmp(&(a.right - a.left)));
    let mut kept: Vec<Wedge> = Vec::new();
    for wedge in result {
        let overlaps = |other: &Wedge| {
            (other.middle - wedge.middle).abs() < 2.0 * unit && other.left < wedge.right && wedge.left < other.right
        };
        if !kept.iter().any(overlaps) {
            kept.push(wedge);
        }
    }
    kept
}

/// Pixels that are darker than the mean around them.
pub fn ink_of(page: &Image, around: usize) -> Vec<bool> {
    let (width, height) = (page.width, page.height);
    let mut sums = vec![0u32; (width + 1) * (height + 1)];
    for y in 0..height {
        let mut row = 0;
        for x in 0..width {
            row += page.pixels[y * width + x] as u32;
            sums[(y + 1) * (width + 1) + x + 1] = sums[y * (width + 1) + x + 1] + row;
        }
    }
    let mut result = vec![false; width * height];
    for y in 0..height {
        let (top, bottom) = (y.saturating_sub(around), (y + around + 1).min(height));
        for x in 0..width {
            let (left, right) = (x.saturating_sub(around), (x + around + 1).min(width));
            let at = |x: usize, y: usize| sums[y * (width + 1) + x];
            let sum = (at(right, bottom) + at(left, top)) - at(left, bottom) - at(right, top);
            let mean = sum as f32 / ((right - left) * (bottom - top)) as f32;
            result[y * width + x] = (page.pixels[y * width + x] as f32) < mean - CONTRAST;
        }
    }
    result
}

/// Takes away stems, barlines and most of the letters, which can cross a wedge.
fn erase_upright(ink: &mut [bool], width: usize, tallest: f32) {
    for x in 0..width {
        let mut start = None;
        for y in 0..=ink.len() / width {
            match (start, ink.get(y * width + x).is_some_and(|i| *i)) {
                (None, true) => start = Some(y),
                (Some(from), false) => {
                    if (y - from) as f32 > tallest {
                        (from..y).for_each(|y| ink[y * width + x] = false);
                    }
                    start = None;
                }
                _ => {}
            }
        }
    }
}

/// The straight thin lines in an area of ink: none, one, or the two of a whole wedge.
fn arms_of(area: &[usize], width: usize, unit: f32) -> Vec<Arm> {
    let columns = |i: &usize| i % width;
    let (Some(left), Some(right)) = (area.iter().map(columns).min(), area.iter().map(columns).max()) else {
        return Vec::new();
    };
    let long = right - left + 1;
    if (long as f32) < unit || area.len() as f32 > 2.0 * THICKEST_LINE * unit * long as f32 {
        return Vec::new();
    }
    let mut rows: Vec<Vec<usize>> = vec![Vec::new(); long];
    for i in area {
        rows[i % width - left].push(i / width);
    }
    // The runs of ink in every column, as their middles.
    let mut runs: Vec<Vec<f32>> = Vec::new();
    let mut odd = 0;
    for column in &mut rows {
        column.sort_unstable();
        let runs_here = column.chunk_by(|a, b| b - a <= 1);
        let mut middles: Vec<f32> =
            runs_here.map(|run| (run[0] + run[run.len() - 1]) as f32 / 2.0).collect();
        if middles.len() > 2 {
            odd += 1;
            middles.clear();
        }
        runs.push(middles);
    }
    if odd * 10 > long {
        return Vec::new();
    }
    let doubles = runs.iter().filter(|r| r.len() == 2).count();
    let points = |pick: &dyn Fn(&Vec<f32>) -> Option<f32>| -> Vec<(f32, f32)> {
        runs.iter().enumerate().filter_map(|(i, r)| pick(r).map(|y| ((left + i) as f32, y))).collect()
    };
    let lines = if doubles * 5 < long {
        vec![points(&|r| r.first().copied())]
    } else {
        vec![points(&|r| r.first().copied()), points(&|r| r.last().copied())]
    };
    let arms: Vec<Option<Arm>> = lines.iter().map(|line| straight(line, unit)).collect();
    if arms.iter().any(Option::is_none) {
        return Vec::new();
    }
    arms.into_iter().flatten().collect()
}

/// The line through the points, if all of them are close to it.
fn straight(points: &[(f32, f32)], unit: f32) -> Option<Arm> {
    let count = points.len() as f32;
    let (x, y) = (points.iter().map(|p| p.0).sum::<f32>() / count, points.iter().map(|p| p.1).sum::<f32>() / count);
    let spread: f32 = points.iter().map(|p| (p.0 - x).powi(2)).sum();
    let slope = points.iter().map(|p| (p.0 - x) * (p.1 - y)).sum::<f32>() / spread.max(1.0);
    let is_near = points.iter().filter(|p| (p.1 - y - (p.0 - x) * slope).abs() < BEND * unit).count();
    let (left, right) = (points.first()?.0, points.last()?.0);
    let at = |to: f32| y + (to - x) * slope;
    (is_near as f32 > 0.92 * count).then(|| Arm { left, right, from: at(left), to: at(right) })
}

/// Puts the pieces of broken lines together.
fn joined(mut arms: Vec<Arm>, unit: f32) -> Vec<Arm> {
    arms.sort_by(|a, b| a.left.total_cmp(&b.left));
    let mut result: Vec<Arm> = Vec::new();
    for arm in arms {
        let before = result.iter_mut().find(|before| {
            let gap = arm.left - before.right;
            let long = Arm { right: arm.right, to: arm.to, ..**before };
            (-0.2 * unit..1.5 * unit).contains(&gap)
                && (long.at(before.right) - before.to).abs() < BEND * unit
                && (long.at(arm.left) - arm.from).abs() < BEND * unit
        });
        match before {
            Some(before) => (before.right, before.to) = (arm.right, arm.to),
            None => result.push(arm),
        }
    }
    result
}

fn wedge_of(a: &Arm, b: &Arm, unit: f32) -> Option<Wedge> {
    let (left, right) = (a.left.max(b.left), a.right.min(b.right));
    let (from, to) = (a.left.min(b.left), a.right.max(b.right));
    // Both lines are about as long as the whole.
    if right - left < SHORTEST * unit || right - left < 0.75 * (to - from) {
        return None;
    }
    let (start, end) = (b.at(from) - a.at(from), b.at(to) - a.at(to));
    let (narrow, wide) = if start.abs() < end.abs() { (start, end) } else { (end, start) };
    let is_open = (LEAST_OPENING..LARGEST_OPENING).contains(&(wide.abs() / unit));
    // Lines may cross a little where they meet, or not quite touch.
    let meets = narrow.abs() < 0.35 * wide.abs();
    // Both lean about equally, to different sides.
    let (rise, fall) = (a.to - a.from, b.to - b.from);
    let lean = (rise / (a.right - a.left) + fall / (b.right - b.left)).abs() * (to - from);
    if !is_open || !meets || lean > 0.8 * wide.abs() || to - from < 2.0 * wide.abs() {
        return None;
    }
    let middle = (a.at(from) + a.at(to) + b.at(from) + b.at(to)) / 4.0;
    Some(Wedge { left: from, right: to, middle, is_crescendo: start.abs() < end.abs() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_with(lines: &[[f32; 4]]) -> Image {
        let mut page = Image::new(800, 300, 255);
        for &[left, right, from, to] in lines {
            for x in left as usize..right as usize {
                let y = from + (to - from) * (x as f32 - left) / (right - left);
                for y in y as usize..y as usize + 2 {
                    page.pixels[y * 800 + x] = 0;
                }
            }
        }
        page
    }

    fn staff() -> Staff {
        let lines = std::array::from_fn(|i| 100.0 + 16.0 * i as f32);
        Staff { left: 50.0, columns: vec![lines; 700 / crate::staves::COLUMN + 1], unit: 16.0 }
    }

    #[test]
    fn finds_both_kinds() {
        let mut page = page_with(&[
            [100.0, 250.0, 220.0, 208.0],
            [100.0, 250.0, 221.0, 233.0],
            [400.0, 550.0, 208.0, 220.0],
            [400.0, 550.0, 233.0, 221.0],
        ]);
        // A barline through the second one
        (165..260).for_each(|y| page.pixels[y * 800 + 470] = 0);
        let mut found = find_wedges(&page, &[staff()]);
        found.sort_by(|a, b| a.left.total_cmp(&b.left));
        assert_eq!(found.iter().map(|w| w.is_crescendo).collect::<Vec<_>>(), [true, false]);
        assert!((found[0].left - 100.0).abs() < 3.0 && (found[0].right - 250.0).abs() < 3.0);
        assert!((found[1].middle - 220.5).abs() < 2.0);
    }

    #[test]
    fn other_lines_are_not_wedges() {
        // Parallel lines, a single one, and two that cross
        let parallel = page_with(&[[100.0, 250.0, 210.0, 210.0], [100.0, 250.0, 230.0, 230.0]]);
        let single = page_with(&[[100.0, 250.0, 210.0, 225.0]]);
        let crossing = page_with(&[[100.0, 250.0, 205.0, 235.0], [100.0, 250.0, 235.0, 205.0]]);
        for page in [parallel, single, crossing] {
            assert_eq!(find_wedges(&page, &[staff()]), []);
        }
    }
}
