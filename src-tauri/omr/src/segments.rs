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

/// A notehead, or several of a chord that touch.
#[derive(Clone, Copy, Debug)]
pub struct Head {
    /// Its middle.
    pub x: f32,
    pub y: f32,
    /// In pixels.
    pub area: f32,
    pub width: f32,
    pub height: f32,
}

/// A connected area, with its left, right, top and bottom edge.
struct Piece {
    head: Head,
    edges: [f32; 4],
}

impl Piece {
    fn new(area: &[usize], width: usize) -> Piece {
        let count = area.len() as f32;
        let (mut x, mut y) = (0.0, 0.0);
        let mut edges = [f32::MAX, f32::MIN, f32::MAX, f32::MIN];
        for i in area {
            let at = ((i % width) as f32, (i / width) as f32);
            (x, y) = (x + at.0, y + at.1);
            edges = [edges[0].min(at.0), edges[1].max(at.0), edges[2].min(at.1), edges[3].max(at.1)];
        }
        Piece::with_edges(x / count, y / count, count, edges)
    }

    fn with_edges(x: f32, y: f32, area: f32, edges: [f32; 4]) -> Piece {
        let [left, right, top, bottom] = edges;
        let head = Head { x, y, area, width: right - left + 1.0, height: bottom - top + 1.0 };
        Piece { head, edges }
    }

    /// Both as one, if they are close and together not larger than a single head.
    fn joined(&self, other: &Piece, unit: f32) -> Option<Piece> {
        let ([a, b, c, d], [e, f, g, h]) = (self.edges, other.edges);
        let gap = (e.max(a) - b.min(f)).max(g.max(c) - d.min(h));
        let edges = [a.min(e), b.max(f), c.min(g), d.max(h)];
        let fits = edges[1] - edges[0] < 1.8 * unit && edges[3] - edges[2] < 1.2 * unit;
        let area = self.head.area + other.head.area;
        let mean = |a: f32, b: f32| (a * self.head.area + b * other.head.area) / area;
        let (x, y) = (mean(self.head.x, other.head.x), mean(self.head.y, other.head.y));
        (fits && gap < 0.5 * unit).then(|| Piece::with_edges(x, y, area, edges))
    }
}

/// All noteheads. Staff lines can cut hollow ones into pieces, which are put together.
pub fn find_heads(classes: &Image, unit: f32) -> Vec<Head> {
    let is_head: Vec<bool> = classes.pixels.iter().map(|&class| class == NOTEHEAD).collect();
    let areas = connected(is_head, classes.width).into_iter();
    let mut whole: Vec<Piece> = Vec::new();
    for area in areas.filter(|area| area.len() as f32 > 0.03 * unit * unit) {
        let mut piece = Piece::new(&area, classes.width);
        while let Some((i, joined)) =
            whole.iter().enumerate().find_map(|(i, other)| Some((i, piece.joined(other, unit)?)))
        {
            whole.swap_remove(i);
            piece = joined;
        }
        whole.push(piece);
    }
    let sizes = 0.15 * unit * unit..12.0 * unit * unit;
    whole.into_iter().map(|piece| piece.head).filter(|head| sizes.contains(&head.area)).collect()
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
