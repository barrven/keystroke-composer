//! Finds the staves of a page and follows their lines, which can be tilted or bent in scans.

use crate::image::Image;
use crate::segments::{NOTEHEAD, STAFF_LINE, STEM_OR_REST};

pub const LINES: usize = 5;
/// The lines are followed in columns of this width, in pixels.
pub const COLUMN: usize = 10;
/// Distances between two staff lines that are looked for, in pixels.
const SMALLEST_UNIT: f32 = 5.0;
const LARGEST_UNIT: f32 = 50.0;
/// Shorter staves, in distances between lines, are something else.
const SHORTEST_STAFF: f32 = 12.0;

/// Five lines across the page.
#[derive(Clone, Debug)]
pub struct Staff {
    /// Where the first column is centered.
    pub left: f32,
    /// The height of each line in every column.
    pub columns: Vec<[f32; LINES]>,
    /// The distance between two lines.
    pub unit: f32,
}

impl Staff {
    pub fn right(&self) -> f32 {
        self.left + ((self.columns.len() - 1) * COLUMN) as f32
    }

    /// The height of the lines at `x`. They go on straight beyond the ends of the staff.
    pub fn lines_at(&self, x: f32) -> [f32; LINES] {
        let last = self.columns.len() - 1;
        let position = ((x - self.left) / COLUMN as f32).clamp(0.0, last as f32);
        let before = (position as usize).min(last.saturating_sub(1));
        let share = position - before as f32;
        let (a, b) = (&self.columns[before], &self.columns[(before + 1).min(last)]);
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * share)
    }

    pub fn top(&self) -> f32 {
        self.columns.iter().map(|c| c[0]).fold(f32::MAX, f32::min)
    }

    pub fn bottom(&self) -> f32 {
        self.columns.iter().map(|c| c[LINES - 1]).fold(f32::MIN, f32::max)
    }

    pub fn middle_at(&self, x: f32) -> f32 {
        self.lines_at(x)[LINES / 2]
    }

    /// How much of the shorter one is above or below the other.
    pub fn overlaps(&self, other: &Staff) -> bool {
        let overlap = self.right().min(other.right()) - self.left.max(other.left);
        overlap > 0.3 * (self.right() - self.left).min(other.right() - other.left)
    }
}

/// Finds the staves in the classes of the pixels, from top to bottom.
pub fn find_staves(classes: &Image) -> Vec<Staff> {
    let columns: Vec<Vec<f32>> =
        (0..classes.width / COLUMN).map(|column| lines_in_column(classes, column)).collect();
    let mut tracks: Vec<Track> = Vec::new();
    for (column, lines) in columns.iter().enumerate() {
        for group in groups_of_five(lines) {
            let best = (tracks.iter_mut())
                .filter(|track| track.accepts(column, &group))
                .min_by(|a, b| a.error(column, &group).total_cmp(&b.error(column, &group)));
            match best {
                Some(track) => track.points.push((column, group)),
                None => tracks.push(Track { points: vec![(column, group)] }),
            }
        }
    }
    tracks.retain(|track| track.points.len() >= 3);
    let mut staves: Vec<Track> = Vec::new();
    // Long pieces first, so that they decide where a staff goes.
    tracks.sort_by_key(|track| std::cmp::Reverse(track.points.len()));
    for track in tracks {
        match staves.iter_mut().find(|staff| staff.is_piece_of_same_staff(&track)) {
            Some(staff) => staff.join(track),
            None => staves.push(track),
        }
    }
    let mut staves: Vec<Staff> =
        staves.into_iter().filter_map(|track| track.into_staff(&columns)).collect();
    remove_overlapping(&mut staves);
    staves.sort_by(|a, b| a.top().total_cmp(&b.top()));
    staves
}

/// The heights of the lines in a column of the page.
fn lines_in_column(classes: &Image, column: usize) -> Vec<f32> {
    let left = column * COLUMN;
    let mut lines = Vec::new();
    // The sum of heights and of pixels in the line that is being followed.
    let (mut moment, mut weight, mut rows) = (0.0, 0.0, 0);
    for y in 0..=classes.height {
        let count = if y < classes.height {
            let pixels = &classes.row(y)[left..left + COLUMN];
            pixels.iter().filter(|p| **p == STAFF_LINE).count()
        } else {
            0
        };
        if count * 10 >= COLUMN * 3 {
            moment += (count * y) as f32;
            weight += count as f32;
            rows += 1;
        } else if rows > 0 {
            if rows < SMALLEST_UNIT as usize * 2 {
                lines.push(moment / weight);
            }
            (moment, weight, rows) = (0.0, 0.0, 0);
        }
    }
    lines
}

type Group = [f32; LINES];

fn unit_of(group: &Group) -> f32 {
    (group[LINES - 1] - group[0]) / (LINES - 1) as f32
}

/// Five lines with even distances, without one more at the same distance.
fn groups_of_five(lines: &[f32]) -> Vec<Group> {
    let nearest = |y: f32| {
        let after = lines.partition_point(|line| *line < y);
        let candidates = lines[after.saturating_sub(1)..(after + 1).min(lines.len())].iter();
        candidates.copied().min_by(|a, b| (a - y).abs().total_cmp(&(b - y).abs()))
    };
    let mut found: Vec<(f32, Group)> = Vec::new();
    for (i, &top) in lines.iter().enumerate() {
        for &bottom in &lines[i + 1..] {
            let unit = (bottom - top) / (LINES - 1) as f32;
            if unit < SMALLEST_UNIT {
                continue;
            }
            if unit > LARGEST_UNIT {
                break;
            }
            let mut group = [top; LINES];
            let mut error = 0f32;
            for (line, y) in group.iter_mut().enumerate() {
                let expected = top + unit * line as f32;
                *y = nearest(expected).unwrap_or(f32::MAX);
                error = error.max((*y - expected).abs() / unit);
            }
            // Lines between them mean that this is two staves, or every other line of one.
            let inside = lines.iter().filter(|y| (top..=bottom).contains(*y)).count();
            if error < 0.25 && inside <= LINES + 1 {
                let beyond = [top - unit, bottom + unit].iter().any(|&y| {
                    nearest(y).is_some_and(|line| (line - y).abs() < 0.2 * unit)
                });
                let penalty = if beyond { 0.2 } else { 0.0 } + 0.2 * (inside - LINES) as f32;
                found.push((error + penalty, group));
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut result: Vec<Group> = Vec::new();
    for (_, group) in found {
        if result.iter().all(|other| other[LINES - 1] < group[0] || group[LINES - 1] < other[0]) {
            result.push(group);
        }
    }
    result
}

/// Groups of lines in different columns that belong to one staff, from left to right.
struct Track {
    points: Vec<(usize, Group)>,
}

impl Track {
    fn first(&self) -> &(usize, Group) {
        &self.points[0]
    }

    fn last(&self) -> &(usize, Group) {
        &self.points[self.points.len() - 1]
    }

    fn unit(&self) -> f32 {
        let mut units: Vec<f32> = self.points.iter().map(|(_, group)| unit_of(group)).collect();
        units.sort_by(f32::total_cmp);
        units[units.len() / 2]
    }

    /// How far a group is from the last one, in distances between lines.
    fn error(&self, column: usize, group: &Group) -> f32 {
        let (last_column, last) = self.last();
        if *last_column >= column {
            return f32::MAX;
        }
        (group[LINES / 2] - last[LINES / 2]).abs() / unit_of(last)
    }

    fn accepts(&self, column: usize, group: &Group) -> bool {
        let gap = column.saturating_sub(self.last().0);
        let ratio = unit_of(group) / unit_of(&self.last().1);
        (1..=10).contains(&gap) && (0.8..1.25).contains(&ratio) && self.error(column, group) < 0.5
    }

    /// The middle line near an end of the track, continued to `column`.
    fn continued_to(&self, column: usize) -> f32 {
        let at_end = column > self.last().0;
        let count = self.points.len().min(40);
        let near = if at_end { &self.points[self.points.len() - count..] } else { &self.points[..count] };
        let n = count as f32;
        let (mut sx, mut sy, mut sxx, mut sxy) = (0.0, 0.0, 0.0, 0.0);
        for (x, group) in near {
            let (x, y) = (*x as f32, group[LINES / 2]);
            sx += x;
            sy += y;
            sxx += x * x;
            sxy += x * y;
        }
        let spread = n * sxx - sx * sx;
        let slope = if spread > 0.0 && count >= 10 { (n * sxy - sx * sy) / spread } else { 0.0 };
        (sy - slope * sx) / n + slope * column as f32
    }

    fn is_piece_of_same_staff(&self, other: &Track) -> bool {
        let unit = self.unit();
        if !(0.8..1.25).contains(&(other.unit() / unit)) {
            return false;
        }
        let (here, there) = if other.first().0 > self.last().0 {
            (self.last().0, other.first().0)
        } else if other.last().0 < self.first().0 {
            (self.first().0, other.last().0)
        } else {
            // Pieces that overlap are the same staff if one fills the gaps of the other.
            let close = other.points.iter().filter(|(column, group)| {
                let after = self.points.partition_point(|(c, _)| c < column);
                let near = [after.saturating_sub(1), after.min(self.points.len() - 1)];
                near.iter().any(|&i| (self.points[i].1[LINES / 2] - group[LINES / 2]).abs() < unit)
            });
            return close.count() * 2 > other.points.len();
        };
        let middle = (here + there) / 2;
        let distance = (self.continued_to(middle) - other.continued_to(middle)).abs();
        // Staves next to each other, as in two columns, are further apart.
        let gap = here.abs_diff(there) as f32 * COLUMN as f32;
        distance < unit && gap < 40.0 * unit
    }

    fn join(&mut self, other: Track) {
        for point in other.points {
            if let Err(i) = self.points.binary_search_by_key(&point.0, |(column, _)| *column) {
                self.points.insert(i, point);
            }
        }
    }

    /// Fills the gaps, removes outliers and follows the lines to their ends.
    fn into_staff(self, columns: &[Vec<f32>]) -> Option<Staff> {
        let unit = self.unit();
        let (start, end) = (self.first().0, self.last().0);
        if ((end - start) * COLUMN) as f32 <= SHORTEST_STAFF * unit
            || self.points.len() * 4 < end - start
        {
            return None;
        }
        let mut lines: Vec<Group> = Vec::with_capacity(end - start + 1);
        for pair in self.points.windows(2) {
            let ((a, from), (b, to)) = (&pair[0], &pair[1]);
            for column in *a..*b {
                let share = (column - a) as f32 / (b - a) as f32;
                lines.push(std::array::from_fn(|i| from[i] + (to[i] - from[i]) * share));
            }
        }
        lines.push(self.last().1);
        let mut lines = smoothed(&lines);

        // At the ends, clefs and barlines hide some of the lines.
        let count_near = |column: usize, group: &Group| {
            let is_near = |y: &&f32| columns[column].iter().any(|line| (line - **y).abs() < 0.25 * unit);
            group.iter().filter(is_near).count()
        };
        let reach = (3.0 * unit) as usize / COLUMN + 1;
        let (mut start, mut end) = (start, end);
        while let Some(step) = (1..=reach)
            .find(|step| end + step < columns.len() && count_near(end + step, &lines[lines.len() - 1]) >= 3)
        {
            let last = lines[lines.len() - 1];
            lines.extend(std::iter::repeat_n(last, step));
            end += step;
        }
        let mut before = Vec::new();
        while let Some(step) =
            (1..=reach).find(|step| start >= *step && count_near(start - step, &lines[0]) >= 3)
        {
            before.extend(std::iter::repeat_n(lines[0], step));
            start -= step;
        }
        before.extend(lines);
        Some(Staff {
            left: (start * COLUMN + COLUMN / 2) as f32,
            columns: before,
            unit,
        })
    }
}

/// The median of nearby columns for every line.
fn smoothed(lines: &[Group]) -> Vec<Group> {
    const REACH: usize = 4;
    (0..lines.len())
        .map(|i| {
            // The same reach on both sides, so that tilted lines keep their height at the ends.
            let reach = REACH.min(i).min(lines.len() - 1 - i);
            let near = &lines[i - reach..=i + reach];
            std::array::from_fn(|line| {
                let mut heights: Vec<f32> = near.iter().map(|group| group[line]).collect();
                heights.sort_by(f32::total_cmp);
                heights[reach]
            })
        })
        .collect()
}

/// Where the barlines of a staff are: lines from its top to its bottom, without a notehead.
pub fn find_barlines(classes: &Image, staff: &Staff) -> Vec<f32> {
    let is = |x: usize, y: usize, class: u8| classes.pixels[y * classes.width + x] == class;
    let mut groups: Vec<(f32, f32)> = Vec::new();
    for x in staff.left as usize + 1..(staff.right() as usize).min(classes.width - 1) {
        let lines = staff.lines_at(x as f32);
        let rows = lines[0].max(0.0) as usize..(lines[LINES - 1] as usize).min(classes.height);
        let height = rows.len();
        let marked = rows.filter(|&y| (x - 1..=x + 1).any(|x| is(x, y, STEM_OR_REST))).count();
        if marked * 10 < height * 8 {
            continue;
        }
        match groups.last_mut() {
            Some((_, end)) if x as f32 - *end < staff.unit => *end = x as f32,
            _ => groups.push((x as f32, x as f32)),
        }
    }
    let has_notehead = |&(start, end): &(f32, f32)| {
        let lines = staff.lines_at(start);
        let rows = (lines[0] - staff.unit).max(0.0) as usize
            ..((lines[LINES - 1] + staff.unit) as usize).min(classes.height);
        let columns = (start - staff.unit).max(0.0) as usize
            ..((end + staff.unit) as usize).min(classes.width);
        let count = rows.flat_map(|y| columns.clone().map(move |x| (x, y)))
            .filter(|&(x, y)| is(x, y, NOTEHEAD)).count();
        count as f32 > 0.2 * staff.unit * staff.unit
    };
    groups.into_iter().filter(|g| !has_notehead(g)).map(|(a, b)| (a + b) / 2.0).collect()
}

/// Keeps the longer one of two staves in the same place.
fn remove_overlapping(staves: &mut Vec<Staff>) {
    staves.sort_by_key(|staff| std::cmp::Reverse(staff.columns.len()));
    let mut kept: Vec<Staff> = Vec::new();
    for staff in staves.drain(..) {
        let hits = |other: &Staff| {
            let (left, right) = (staff.left.max(other.left), staff.right().min(other.right()));
            if left >= right {
                return false;
            }
            let x = (left + right) / 2.0;
            let (a, b) = (staff.lines_at(x), other.lines_at(x));
            a[0] < b[LINES - 1] && b[0] < a[LINES - 1]
        };
        if !kept.iter().any(hits) {
            kept.push(staff);
        }
    }
    *staves = kept;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page with staves that go down by `slope` and miss some columns.
    fn page(tops: &[f32], slope: f32) -> Image {
        let mut image = Image::new(1000, 800, 0);
        for top in tops {
            for x in 100..900 {
                for line in 0..LINES {
                    let y = top + slope * x as f32 + line as f32 * 15.0;
                    if !(300..340).contains(&x) {
                        image.pixels[y as usize * 1000 + x] = STAFF_LINE;
                        image.pixels[(y as usize + 1) * 1000 + x] = STAFF_LINE;
                    }
                }
            }
        }
        image
    }

    #[test]
    fn finds_tilted_staves_with_gaps() {
        let staves = find_staves(&page(&[100.0, 300.0, 420.0], 0.04));
        assert_eq!(staves.len(), 3);
        let first = &staves[0];
        assert!((first.unit - 15.0).abs() < 0.5);
        assert!(first.left < 115.0 && first.right() > 885.0, "{} {}", first.left, first.right());
        assert!((first.lines_at(320.0)[0] - 112.8).abs() < 2.0);
    }

    #[test]
    fn ignores_other_lines() {
        assert!(find_staves(&page(&[], 0.0)).is_empty());
        let mut image = page(&[], 0.0);
        for y in [100, 115, 130] {
            image.pixels[y * 1000 + 100..y * 1000 + 900].fill(STAFF_LINE);
        }
        assert!(find_staves(&image).is_empty());
    }
}
