//! Tells the parts of a page apart: staff lines, stems, noteheads, clefs and other symbols.

use rten::RunOptions;

use crate::image::{connected, Image};
use crate::models::Network;
use crate::workers::in_parallel;
use crate::Error;

const TILE: usize = 320;
const CLASSES: usize = 6;

/// What a pixel of a page shows.
pub const BACKGROUND: u8 = 0;
pub const STEM_OR_REST: u8 = 1;
pub const NOTEHEAD: u8 = 2;
pub const CLEF_OR_KEY: u8 = 3;
pub const STAFF_LINE: u8 = 4;
pub const OTHER_SYMBOL: u8 = 5;

/// The class of every pixel. `progress` gets the share that is done.
pub fn segment(
    page: &Image,
    network: &Network,
    mut progress: impl FnMut(f32) -> Result<(), Error>,
) -> Result<Image, Error> {
    let starts = |size: usize| {
        (0..size).step_by(TILE).map(move |start| start.min(size.saturating_sub(TILE)))
    };
    let tiles: Vec<(usize, usize)> = starts(page.height)
        .flat_map(|top| starts(page.width).map(move |left| (left, top)))
        .filter(|&tile| has_ink(page, tile))
        .collect();
    let read = in_parallel(
        tiles.len(),
        |tile, options| segment_tile(page, tiles[tile], network, options),
        |done| progress(done as f32 / tiles.len() as f32),
    )?;
    let mut result = Image::new(page.width, page.height, BACKGROUND);
    for ((left, top), classes) in tiles.into_iter().zip(read) {
        let width = TILE.min(page.width - left);
        for (y, row) in classes.chunks_exact(TILE).take(page.height - top).enumerate() {
            result.pixels[(top + y) * page.width + left..][..width].copy_from_slice(&row[..width]);
        }
    }
    Ok(result)
}

fn segment_tile(
    page: &Image,
    (left, top): (usize, usize),
    network: &Network,
    options: &RunOptions,
) -> Result<Vec<u8>, Error> {
    let width = TILE.min(page.width - left);
    let mut plane = vec![255f32; TILE * TILE];
    for (y, row) in plane.chunks_exact_mut(TILE).take(page.height - top).enumerate() {
        for (to, from) in row.iter_mut().zip(&page.row(top + y)[left..left + width]) {
            *to = *from as f32;
        }
    }
    // The network wants a color picture.
    let scores = network.run([1, 3, TILE, TILE], &plane.repeat(3), Some(options))?.swap_remove(0);
    let best = |pixel: usize| {
        let score = |class: usize| scores[class * TILE * TILE + pixel];
        (1..CLASSES).fold(0, |a, b| if score(b) > score(a) { b } else { a }) as u8
    };
    Ok((0..TILE * TILE).map(best).collect())
}

/// The middles of all noteheads.
pub fn find_heads(classes: &Image, unit: f32) -> Vec<(f32, f32)> {
    let is_head: Vec<bool> = classes.pixels.iter().map(|&class| class == NOTEHEAD).collect();
    let areas = connected(is_head, classes.width).into_iter();
    let sizes = 0.3 * unit * unit..12.0 * unit * unit;
    let large = areas.filter(|area| sizes.contains(&(area.len() as f32)));
    large
        .map(|area| {
            let count = area.len() as f32;
            let x: f32 = area.iter().map(|i| (i % classes.width) as f32).sum();
            let y: f32 = area.iter().map(|i| (i / classes.width) as f32).sum();
            (x / count, y / count)
        })
        .collect()
}

/// Whether there is something to see in a tile. Margins are empty.
fn has_ink(page: &Image, (left, top): (usize, usize)) -> bool {
    let rows = top..(top + TILE).min(page.height);
    let (mut darkest, mut brightest) = (255, 0);
    for y in rows {
        for &pixel in &page.row(y)[left..(left + TILE).min(page.width)] {
            darkest = darkest.min(pixel);
            brightest = brightest.max(pixel);
        }
    }
    brightest - darkest.min(brightest) > 40
}
