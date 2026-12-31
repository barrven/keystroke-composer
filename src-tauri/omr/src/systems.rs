//! Which staves are played together: systems, and in them grand staves joined by a brace.
//! The network and how to show it a pair of staves come from homr's `staff_relations.py`.

use crate::image::Image;
use crate::models::{softmax, Network};
use crate::segments::{CLEF_OR_KEY, OTHER_SYMBOL, STAFF_LINE, STEM_OR_REST};
use crate::staves::{Staff, LINES};
use crate::Error;

/// The staves of a system from top to bottom, by index: one, or the two of a grand staff.
pub type System = Vec<Vec<usize>>;

const UNIT: f32 = 4.0;
/// Rows of the picture: above the upper staff, the staff, the gap, the lower staff, and below it.
const ROWS: [usize; 5] = [12, 16, 40, 16, 12];
const HEIGHT: usize = 96;
/// The picture shows the margin before the staves and their start.
const MARGIN: f32 = 10.0;
const WIDTH: usize = 96;
const CHANNELS: usize = 5;

/// How two neighboring staves belong together, as probabilities.
#[derive(Clone, Copy, Debug)]
struct Relation {
    upper: usize,
    lower: usize,
    separate: f32,
    grand_staff: f32,
    same_system: f32,
}

pub fn find_systems(
    page: &Image,
    classes: &Image,
    staves: &[Staff],
    network: &Network,
) -> Result<Vec<System>, Error> {
    let relations = relations(page, classes, staves, network)?;
    Ok(repair(group(staves, &relations)))
}

/// Each staff with the next one below it.
fn pairs(staves: &[Staff]) -> Vec<(usize, usize)> {
    let below = |upper: usize| {
        (upper + 1..staves.len()).find(|&lower| staves[upper].overlaps(&staves[lower]))
    };
    (0..staves.len()).filter_map(|upper| Some((upper, below(upper)?))).collect()
}

fn relations(
    page: &Image,
    classes: &Image,
    staves: &[Staff],
    network: &Network,
) -> Result<Vec<Relation>, Error> {
    let pairs = pairs(staves);
    if pairs.is_empty() {
        return Ok(Vec::new());
    }
    let mut units: Vec<f32> = staves.iter().map(|staff| staff.unit).collect();
    units.sort_by(f32::total_cmp);
    let scale = (UNIT / units[units.len() / 2]).min(1.0);
    let size = |length: usize| ((length as f32 * scale).round() as usize).max(1);
    let shrink = |of: &Image, value: &dyn Fn(u8) -> u8| {
        let pixels = of.pixels.iter().map(|&p| value(p)).collect();
        Image { pixels, ..*of }.shrink(size(of.width), size(of.height))
    };
    let only = |class: u8| shrink(classes, &move |p| if p == class { 255 } else { 0 });
    let channels: [Image; CHANNELS] = [
        shrink(page, &|p| 255 - p),
        only(STAFF_LINE),
        only(OTHER_SYMBOL),
        only(STEM_OR_REST),
        only(CLEF_OR_KEY),
    ];

    let mut input = Vec::with_capacity(pairs.len() * CHANNELS * HEIGHT * WIDTH);
    for &(upper, lower) in &pairs {
        let (upper, lower) = (&staves[upper], &staves[lower]);
        let unit = (upper.unit + lower.unit) / 2.0;
        let left = upper.left.min(lower.left);
        let xs: Vec<f32> =
            (0..WIDTH).map(|i| left + (i as f32 / UNIT - MARGIN) * unit).collect();
        // The rows follow the staff lines, so that a bent page looks almost straight.
        let heights: Vec<[f32; 6]> = (xs.iter())
            .map(|&x| {
                let (a, b) = (upper.lines_at(x), lower.lines_at(x));
                let (top, bottom) = (a[0], b[LINES - 1]);
                [top - 3.0 * unit, top, a[LINES - 1], b[0], bottom, bottom + 3.0 * unit]
            })
            .collect();
        for channel in &channels {
            for (section, rows) in ROWS.into_iter().enumerate() {
                for row in 0..rows {
                    let share = row as f32 / rows as f32;
                    for (x, heights) in xs.iter().zip(&heights) {
                        let (from, to) = (heights[section], heights[section + 1]);
                        let y = from + share * (to - from);
                        input.push(channel.sample(x * scale, y * scale, 0.0) / 255.0);
                    }
                }
            }
        }
    }
    let scores = network.run([pairs.len(), CHANNELS, HEIGHT, WIDTH], &input, None)?.swap_remove(0);
    let relations = pairs.into_iter().zip(scores.chunks_exact(3)).map(|((upper, lower), scores)| {
        let p = softmax(scores);
        Relation { upper, lower, separate: p[0], same_system: p[1], grand_staff: p[2] }
    });
    Ok(relations.collect())
}

fn group(staves: &[Staff], relations: &[Relation]) -> Vec<System> {
    let mut grand: Vec<(usize, usize)> = Vec::new();
    let mut candidates: Vec<&Relation> = (relations.iter())
        .filter(|r| r.separate < 0.5 && r.grand_staff >= r.same_system.max(r.separate))
        .collect();
    candidates.sort_by(|a, b| b.grand_staff.total_cmp(&a.grand_staff));
    for r in candidates {
        let is_free = |staff| grand.iter().all(|&(a, b)| a != staff && b != staff);
        if is_free(r.upper) && is_free(r.lower) {
            grand.push((r.upper, r.lower));
        }
    }

    let mut system_of: Vec<usize> = (0..staves.len()).collect();
    for r in relations.iter().filter(|r| r.separate < 0.5) {
        let (from, to) = (system_of[r.lower], system_of[r.upper]);
        system_of.iter_mut().filter(|s| **s == from).for_each(|s| *s = to);
    }
    let mut systems: Vec<(usize, System)> = Vec::new();
    for staff in 0..staves.len() {
        if grand.iter().any(|&(_, lower)| lower == staff) {
            continue;
        }
        let mut slot = vec![staff];
        slot.extend(grand.iter().find(|(upper, _)| *upper == staff).map(|(_, lower)| *lower));
        match systems.iter_mut().find(|(number, _)| *number == system_of[staff]) {
            Some((_, system)) => system.push(slot),
            None => systems.push((system_of[staff], vec![slot])),
        }
    }
    systems.into_iter().map(|(_, system)| system).collect()
}

/// How many staves each slot of a system has.
fn layout(system: &System) -> Vec<usize> {
    system.iter().map(Vec::len).collect()
}

/// Groups the staves of odd systems like the other systems of the page, where that is possible
/// without splitting a grand staff.
fn repair(systems: Vec<System>) -> Vec<System> {
    let count = |wanted: &[usize]| systems.iter().filter(|s| layout(s) == wanted).count();
    let Some(usual) = systems.iter().map(layout).max_by_key(|l| (count(l), l.len())) else {
        return systems;
    };
    let usual_count = count(&usual);
    // Two melody lines and one grand staff look alike, so that needs a clear majority.
    let is_clear = usual.len() > 1 || usual_count * 2 > systems.len();
    if usual_count < 2 || usual_count * 2 < systems.len() || !is_clear {
        return systems;
    }
    if usual == [1] {
        // A few pairs among many single staves are mistakes, more can be an accompaniment.
        let is_mistake = (systems.len() - usual_count) * 4 <= usual_count;
        if !is_mistake {
            return systems;
        }
        return systems.into_iter().flatten().flatten().map(|staff| vec![vec![staff]]).collect();
    }
    let mut result: Vec<System> = Vec::new();
    for run in systems.chunk_by(|a, b| (layout(a) == usual) == (layout(b) == usual)) {
        if layout(&run[0]) == usual {
            result.extend_from_slice(run);
        } else {
            result.extend(regroup(run, &usual).unwrap_or_else(|| run.to_vec()));
        }
    }
    result
}

fn regroup(run: &[System], usual: &[usize]) -> Option<Vec<System>> {
    let staves: Vec<usize> = run.iter().flatten().flatten().copied().collect();
    let size: usize = usual.iter().sum();
    if staves.len() % size != 0 {
        return None;
    }
    let mut rest = staves.into_iter();
    let result: Vec<System> = (0..run.iter().flatten().flatten().count() / size)
        .map(|_| usual.iter().map(|&count| rest.by_ref().take(count).collect()).collect())
        .collect();
    let keeps = |slot: &Vec<usize>| slot.len() == 1 || result.iter().flatten().any(|s| s == slot);
    run.iter().flatten().all(keeps).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Systems with staves counted from 0, by the sizes of their slots.
    fn systems(layouts: &[&[usize]]) -> Vec<System> {
        let mut next = 0..;
        let mut slot = |size: &usize| next.by_ref().take(*size).collect();
        layouts.iter().map(|sizes| sizes.iter().map(&mut slot).collect()).collect()
    }

    #[test]
    fn odd_systems_become_like_the_others() {
        let song: &[usize] = &[1, 2];
        let expected = systems(&[song, song, song]);
        assert_eq!(repair(systems(&[song, &[1], &[1, 1], song])), expected);
        assert_eq!(repair(systems(&[song, song, &[1], &[2]])), expected);
        let melody: &[usize] = &[1];
        assert_eq!(repair(systems(&[melody, melody, melody, &[2], melody])), systems(&[melody; 6]));
    }

    #[test]
    fn other_layouts_stay() {
        let song: &[usize] = &[1, 2];
        for layouts in [
            vec![&[2][..], &[2], &[2], song, song, song],
            vec![&[1][..], &[1], song],
            vec![&[1][..], &[1], &[2], &[2]],
        ] {
            assert_eq!(repair(systems(&layouts)), systems(&layouts));
        }
    }
}
