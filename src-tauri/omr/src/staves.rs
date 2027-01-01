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

    fn length(&self) -> f32 {
        self.right() - self.left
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

    /// Whether both are in the same place.
    fn hits(&self, other: &Staff) -> bool {
        let (left, right) = (self.left.max(other.left), self.right().min(other.right()));
        if left >= right {
            return false;
        }
        let x = (left + right) / 2.0;
        let (a, b) = (self.lines_at(x), other.lines_at(x));
        a[0] < b[LINES - 1] && b[0] < a[LINES - 1]
    }

    /// The same staff, lower by a number of distances between lines.
    fn moved(&self, by: f32) -> Staff {
        let move_group = |group: &[f32; LINES]| group.map(|y| y + by * self.unit);
        Staff { columns: self.columns.iter().map(move_group).collect(), ..self.clone() }
    }

    /// How much of the shorter one is above or below the other.
    pub fn overlaps(&self, other: &Staff) -> bool {
        let overlap = self.right().min(other.right()) - self.left.max(other.left);
        overlap > 0.3 * (self.right() - self.left).min(other.right() - other.left)
    }
}

/// Finds the staves of a page from the classes of its pixels, from top to bottom. One line of a staff
/// can be too faint to be in the classes.
pub fn find_staves(page: &Image, classes: &Image) -> Vec<Staff> {
    let columns: Vec<Vec<f32>> =
        (0..classes.width / COLUMN).map(|column| lines_in_column(classes, column)).collect();
    let mut staves = join_pieces(follow(columns.iter().map(|lines| groups_of_five(lines, None))));
    staves.retain(Track::is_staff);
    let mut incomplete: Vec<(usize, Track)> = Vec::new();
    for missing in 0..LINES {
        let pieces = follow(columns.iter().enumerate().map(|(column, lines)| {
            let mut groups = groups_of_five(lines, Some(missing));
            groups.retain(|group| !staves.iter().any(|staff| staff.covers(column, group)));
            groups
        }));
        let mut rest = Vec::new();
        for mut track in pieces {
            match staves.iter_mut().find(|staff| staff.is_piece_of_same_staff(&track, 0.5)) {
                Some(staff) => {
                    let dark = |track: &Track| usual_darkness(page, &track.clone().into_staff(&columns));
                    if dark(&track) < 0.5 * dark(staff) {
                        continue;
                    }
                    track.points.retain(|(column, group)| staff.lacks(*column, group));
                    staff.join(track);
                }
                None => rest.push(track),
            }
        }
        incomplete.extend(join_pieces(rest).into_iter().filter(Track::is_staff).map(|track| (missing, track)));
    }
    let mut staves: Vec<Staff> =
        staves.into_iter().map(|track| track.into_staff(&columns)).collect();
    staves.sort_by_key(|staff| std::cmp::Reverse(staff.columns.len()));
    remove_overlapping(&mut staves);

    // Of the others, those that are clear in most columns first.
    incomplete.sort_by_key(|(_, track)| std::cmp::Reverse(track.points.len()));
    let mut incomplete: Vec<(usize, Staff)> = (incomplete.into_iter())
        .map(|(missing, track)| (missing, track.into_staff(&columns)))
        .collect();
    let usual = |size: &dyn Fn(&Staff) -> f32| {
        let all = if staves.is_empty() {
            incomplete.iter().map(|(_, staff)| size(staff)).collect()
        } else {
            staves.iter().map(size).collect::<Vec<_>>()
        };
        median(all.into_iter())
    };
    let unit = usual(&|staff| staff.unit);
    let length = usual(&Staff::length);
    let dark = usual(&|staff| usual_darkness(page, staff));
    // Four lines of two staves can look like a large one, and the back of the page can shine through.
    incomplete.retain(|(_, staff)| {
        (0.6..1.5).contains(&(staff.unit / unit))
            && staff.length() > 0.5 * length
            && usual_darkness(page, staff) > 0.5 * dark
    });
    let mut incomplete: Vec<Staff> = (incomplete.into_iter())
        // Where all lines are clear, there is no doubt about the staff.
        .filter(|(_, staff)| !staves.iter().any(|other| staff.hits(other)))
        .filter(|(missing, staff)| has_line(page, classes, staff, *missing))
        .map(|(_, staff)| staff)
        .collect();
    remove_overlapping(&mut incomplete);
    staves.append(&mut incomplete);
    staves.sort_by(|a, b| a.top().total_cmp(&b.top()));
    staves
}

/// 0 if there are no values.
fn median(values: impl Iterator<Item = f32>) -> f32 {
    let mut values: Vec<f32> = values.collect();
    values.sort_by(f32::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

/// Joins the groups of each column with those of the columns before it.
fn follow(columns: impl Iterator<Item = Vec<Group>>) -> Vec<Track> {
    let mut tracks: Vec<Track> = Vec::new();
    for (column, groups) in columns.enumerate() {
        for group in groups {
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
    tracks
}

fn join_pieces(mut tracks: Vec<Track>) -> Vec<Track> {
    let mut staves: Vec<Track> = Vec::new();
    // Long pieces first, so that they decide where a staff goes.
    tracks.sort_by_key(|track| std::cmp::Reverse(track.points.len()));
    for track in tracks {
        match staves.iter_mut().find(|staff| staff.is_piece_of_same_staff(&track, 1.0)) {
            Some(staff) => staff.join(track),
            None => staves.push(track),
        }
    }
    staves
}

/// Whether a staff whose other lines are clear also has the line `missing`. Between two others it
/// must be there. But four lines next to each other can lack the top or the bottom one, or be
/// something else, such as tablature.
fn has_line(page: &Image, classes: &Image, staff: &Staff, missing: usize) -> bool {
    // The fifth line can also be on the other side of the four.
    let (beyond, other) = match missing {
        0 => (LINES as f32, staff.moved(1.0)),
        m if m == LINES - 1 => (-1.0, staff.moved(-1.0)),
        _ => return true,
    };
    let (here, there) = (ink_share(page, staff, missing as f32), ink_share(page, staff, beyond));
    // Ledger lines, wedges and words can take up to half of the width.
    if here.max(there) > 0.5 {
        return here > 1.5 * there;
    }
    // Barlines go from the top line to the bottom line.
    let (here, there) = (find_barlines(classes, staff).len(), find_barlines(classes, &other).len());
    here >= 2 && here > 2 * there
}

/// How much darker the page is at the place of `line` than above and below it, in every column of a
/// staff. The line can also be beyond the staff.
fn darkness(page: &Image, staff: &Staff, line: f32) -> Vec<f32> {
    let mean = |x: f32, y: f32| {
        let left = (x as usize).saturating_sub(COLUMN / 2).min(page.width - COLUMN);
        let row = (y.round().max(0.0) as usize).min(page.height - 1);
        page.row(row)[left..left + COLUMN].iter().map(|p| *p as f32).sum::<f32>() / COLUMN as f32
    };
    let reach = (0.2 * staff.unit).ceil() as i32;
    (staff.columns.iter().enumerate())
        .map(|(column, group)| {
            let x = staff.left + (column * COLUMN) as f32;
            let y = group[0] + line * unit_of(group);
            let darkest = (-reach..=reach).map(|d| mean(x, y + d as f32)).fold(f32::MAX, f32::min);
            mean(x, y - 0.4 * staff.unit).min(mean(x, y + 0.4 * staff.unit)) - darkest
        })
        .collect()
}

/// In how much of a staff there is a line, however faint, at the place of `line`.
fn ink_share(page: &Image, staff: &Staff, line: f32) -> f32 {
    let darkness = darkness(page, staff, line);
    darkness.iter().filter(|d| **d > 8.0).count() as f32 / darkness.len() as f32
}

/// How dark the lines of a staff are, apart from a faint one.
fn usual_darkness(page: &Image, staff: &Staff) -> f32 {
    median((0..LINES).map(|line| median(darkness(page, staff, line as f32).into_iter())))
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

/// Five lines with even distances, without one more at the same distance. The line `missing` need not
/// be there, and is then put where it should be.
fn groups_of_five(lines: &[f32], missing: Option<usize>) -> Vec<Group> {
    // The outermost lines that must be there.
    let first = if missing == Some(0) { 1 } else { 0 };
    let last = if missing == Some(LINES - 1) { LINES - 2 } else { LINES - 1 };
    // Four lines must fit better than five to count as a staff.
    let tolerance = if missing.is_some() { 0.15 } else { 0.25 };
    let nearest = |y: f32| {
        let after = lines.partition_point(|line| *line < y);
        let candidates = lines[after.saturating_sub(1)..(after + 1).min(lines.len())].iter();
        candidates.copied().min_by(|a, b| (a - y).abs().total_cmp(&(b - y).abs()))
    };
    let mut found: Vec<(f32, Group)> = Vec::new();
    for (i, &top) in lines.iter().enumerate() {
        for &bottom in &lines[i + 1..] {
            let unit = (bottom - top) / (last - first) as f32;
            if unit < SMALLEST_UNIT {
                continue;
            }
            if unit > LARGEST_UNIT {
                break;
            }
            let mut group = [top; LINES];
            let mut error = 0f32;
            let mut count = last - first + 1;
            for (line, y) in group.iter_mut().enumerate() {
                let expected = top + unit * (line as f32 - first as f32);
                *y = nearest(expected).unwrap_or(f32::MAX);
                let off = (*y - expected).abs() / unit;
                if missing == Some(line) && off >= tolerance {
                    *y = expected;
                    count -= usize::from((first..=last).contains(&line));
                } else {
                    error = error.max(off);
                }
            }
            // Lines between them mean that this is two staves, or every other line of one.
            let inside = lines.iter().filter(|y| (top..=bottom).contains(*y)).count();
            if error < tolerance && inside <= count + 1 {
                let beyond = [group[0] - unit, group[LINES - 1] + unit].iter().any(|&y| {
                    nearest(y).is_some_and(|line| (line - y).abs() < 0.2 * unit)
                });
                let extra = inside.saturating_sub(count);
                let penalty = if beyond { 0.2 } else { 0.0 } + 0.2 * extra as f32;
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
#[derive(Clone)]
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
        median(self.points.iter().map(|(_, group)| unit_of(group)))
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

    /// Whether a group lies over the one that this track has in the same column.
    fn covers(&self, column: usize, group: &Group) -> bool {
        let own = self.points.binary_search_by_key(&column, |(column, _)| *column);
        own.is_ok_and(|i| {
            let own = &self.points[i].1;
            own[0] < group[LINES - 1] && group[0] < own[LINES - 1]
        })
    }

    /// Whether a group is where this track would be, and not one line off, and the track has nothing
    /// in the columns around it.
    fn lacks(&self, column: usize, group: &Group) -> bool {
        let after = self.points.partition_point(|(c, _)| *c < column);
        let near = self.points[after.saturating_sub(1)..(after + 1).min(self.points.len())].iter();
        if near.into_iter().any(|(c, _)| c.abs_diff(column) <= 5) {
            return false;
        }
        let expected = if after == 0 || after == self.points.len() {
            self.continued_to(column)
        } else {
            let ((a, from), (b, to)) = (&self.points[after - 1], &self.points[after]);
            let (from, to) = (from[LINES / 2], to[LINES / 2]);
            from + (to - from) * (column - a) as f32 / (b - a) as f32
        };
        (group[LINES / 2] - expected).abs() < 0.3 * unit_of(group)
    }

    /// `tolerance` is how far apart they can be, in distances between lines.
    fn is_piece_of_same_staff(&self, other: &Track, tolerance: f32) -> bool {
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
                near.iter().any(|&i| (self.points[i].1[LINES / 2] - group[LINES / 2]).abs() < tolerance * unit)
            });
            return close.count() * 2 > other.points.len();
        };
        let middle = (here + there) / 2;
        let distance = (self.continued_to(middle) - other.continued_to(middle)).abs();
        // Staves next to each other, as in two columns, are further apart.
        let gap = here.abs_diff(there) as f32 * COLUMN as f32;
        distance < tolerance * unit && gap < 40.0 * unit
    }

    fn join(&mut self, other: Track) {
        for point in other.points {
            if let Err(i) = self.points.binary_search_by_key(&point.0, |(column, _)| *column) {
                self.points.insert(i, point);
            }
        }
    }

    /// Whether this is long enough, and without too many gaps.
    fn is_staff(&self) -> bool {
        let length = self.last().0 - self.first().0;
        (length * COLUMN) as f32 > SHORTEST_STAFF * self.unit() && self.points.len() * 4 >= length
    }

    /// Fills the gaps, removes outliers and follows the lines to their ends.
    fn into_staff(self, columns: &[Vec<f32>]) -> Staff {
        let unit = self.unit();
        let (start, end) = (self.first().0, self.last().0);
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
        Staff {
            left: (start * COLUMN + COLUMN / 2) as f32,
            columns: before,
            unit,
        }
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

/// Keeps the first one of two staves in the same place.
fn remove_overlapping(staves: &mut Vec<Staff>) {
    let mut kept: Vec<Staff> = Vec::new();
    for staff in staves.drain(..) {
        if !kept.iter().any(|other| staff.hits(other)) {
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

    /// Finds the staves where the page is as dark as `classes` says.
    fn staves_of(classes: &Image) -> Vec<Staff> {
        find_staves(&ink(classes, 0), classes)
    }

    fn ink(classes: &Image, value: u8) -> Image {
        let pixels = classes.pixels.iter().map(|&p| if p == STAFF_LINE { value } else { 255 });
        Image { pixels: pixels.collect(), ..*classes }
    }

    /// Takes a line of the staff at `top`, which is not tilted, out of an image.
    fn erase(image: &mut Image, top: usize, line: usize, value: u8) {
        let y = top + line * 15;
        image.pixels[y * 1000..(y + 2) * 1000].iter_mut().filter(|p| **p != 255).for_each(|p| *p = value);
    }

    #[test]
    fn finds_staves_with_a_faint_line() {
        for line in 0..LINES {
            let mut classes = page(&[100.0, 300.0], 0.0);
            let mut drawn = ink(&classes, 0);
            erase(&mut classes, 300, line, 0);
            erase(&mut drawn, 300, line, 235);
            let staves = find_staves(&drawn, &classes);
            assert_eq!(staves.len(), 2, "line {line}");
            assert!((staves[1].lines_at(500.0)[0] - 300.5).abs() < 1.0, "line {line}");
            assert!(staves[1].left < 115.0 && staves[1].right() > 885.0);
        }
    }

    #[test]
    fn finds_staves_without_an_inner_line() {
        for line in 1..LINES - 1 {
            let mut classes = page(&[100.0], 0.0);
            erase(&mut classes, 100, line, 0);
            let staves = staves_of(&classes);
            assert_eq!(staves.len(), 1, "line {line}");
            assert!((staves[0].lines_at(500.0)[line] - 100.5 - 15.0 * line as f32).abs() < 1.0);
        }
    }

    #[test]
    fn barlines_show_where_an_outer_line_was() {
        for line in [0, LINES - 1] {
            let mut classes = page(&[100.0], 0.0);
            erase(&mut classes, 100, line, 0);
            // Four lines alone could be tablature.
            assert!(staves_of(&classes).is_empty());
            for x in [250, 500, 750] {
                for y in 100..162 {
                    classes.pixels[y * 1000 + x] = STEM_OR_REST;
                }
            }
            let staves = staves_of(&classes);
            assert_eq!(staves.len(), 1, "line {line}");
            assert!((staves[0].lines_at(500.0)[0] - 100.5).abs() < 1.0, "line {line}");
        }
    }

    #[test]
    fn ignores_the_back_of_the_page() {
        let mut classes = page(&[100.0, 300.0], 0.0);
        let mut drawn = ink(&classes, 0);
        erase(&mut classes, 300, 2, 0);
        for line in 0..LINES {
            erase(&mut drawn, 300, line, 235);
        }
        assert_eq!(find_staves(&drawn, &classes).len(), 1);
    }

    #[test]
    fn finds_tilted_staves_with_gaps() {
        let staves = staves_of(&page(&[100.0, 300.0, 420.0], 0.04));
        assert_eq!(staves.len(), 3);
        let first = &staves[0];
        assert!((first.unit - 15.0).abs() < 0.5);
        assert!(first.left < 115.0 && first.right() > 885.0, "{} {}", first.left, first.right());
        assert!((first.lines_at(320.0)[0] - 112.8).abs() < 2.0);
    }

    #[test]
    fn ignores_other_lines() {
        assert!(staves_of(&page(&[], 0.0)).is_empty());
        let mut image = page(&[], 0.0);
        for y in [100, 115, 130] {
            image.pixels[y * 1000 + 100..y * 1000 + 900].fill(STAFF_LINE);
        }
        assert!(staves_of(&image).is_empty());
    }
}
