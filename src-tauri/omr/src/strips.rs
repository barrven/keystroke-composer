//! Cuts out one staff, or the two of a grand staff, as the straight picture that the encoder reads.

use rten::RunOptions;

use crate::image::Image;
use crate::models::Network;
use crate::signs::{find_signs, Sign};
use crate::staves::{Staff, LINES};
use crate::Error;

/// The size of the picture that the encoder reads.
pub const WIDTH: usize = 1280;
pub const HEIGHT: usize = 256;
/// What is shown around the staff, in distances between lines.
const MARGIN_ABOVE_AND_BELOW: f32 = 4.0;
const MARGIN_AT_ENDS: f32 = 2.0;

pub struct Strip {
    pub image: Image,
    /// The top and bottom line of each staff in the picture.
    pub staves: Vec<(f32, f32)>,
    /// Pixels of the picture for each one of the page.
    scale: f32,
    left: f32,
    top: f32,
    offset: f32,
    /// Heights in a straightened page, with the page's own heights for some places across it.
    straight: Vec<f32>,
    bent: Vec<Vec<f32>>,
}

/// The heights are taken this far apart, in pixels.
const STEP: f32 = 10.0;

impl Strip {
    /// `all` are the staves of the page, whose neighbors limit what is shown.
    pub fn cut(page: &Image, staves: &[&Staff], all: &[Staff]) -> Strip {
        let first = staves[0];
        let last = staves[staves.len() - 1];
        let unit = staves.iter().map(|staff| staff.unit).sum::<f32>() / staves.len() as f32;
        let left = staves.iter().map(|s| s.left).fold(f32::MAX, f32::min) - MARGIN_AT_ENDS * unit;
        let right = staves.iter().map(|s| s.right()).fold(f32::MIN, f32::max) + MARGIN_AT_ENDS * unit;

        let count = ((right - left) / STEP).ceil() as usize + 1;
        let anchors = |x: f32| -> Vec<f32> {
            staves.iter().flat_map(|staff| { let l = staff.lines_at(x); [l[0], l[LINES - 1]] }).collect()
        };
        let bent: Vec<Vec<f32>> = (0..count).map(|i| anchors(left + i as f32 * STEP)).collect();
        let straight: Vec<f32> = (0..2 * staves.len())
            .map(|anchor| bent.iter().map(|b| b[anchor]).sum::<f32>() / count as f32)
            .collect();

        // The space up to the neighbors.
        let mut above = MARGIN_ABOVE_AND_BELOW * unit;
        let mut below = above;
        for other in all.iter().filter(|o| staves.iter().all(|s| !std::ptr::eq(*s, *o))) {
            let (from, to) = (left.max(other.left), right.min(other.right()));
            let mut x = from;
            while x <= to {
                let lines = other.lines_at(x);
                let (upper, lower) = (first.lines_at(x)[0], last.lines_at(x)[LINES - 1]);
                if lines[0] < upper {
                    above = above.min((upper - lines[LINES - 1]).max(0.0));
                } else if lines[LINES - 1] > lower {
                    below = below.min((lines[0] - lower).max(0.0));
                }
                x += 5.0 * STEP;
            }
        }
        let top = straight[0] - above;
        let bottom = straight[straight.len() - 1] + below;

        let scale = (WIDTH as f32 / (right - left)).min(HEIGHT as f32 / (bottom - top));
        let width = (((right - left) * scale) as usize).clamp(1, WIDTH);
        let height = (((bottom - top) * scale) as usize).clamp(1, HEIGHT);
        let offset = (HEIGHT - height) / 2;
        let mut strip = Strip {
            image: Image::new(WIDTH, HEIGHT, 255),
            staves: Vec::new(),
            scale,
            left,
            top,
            offset: offset as f32,
            straight,
            bent,
        };
        strip.staves = (strip.straight.chunks_exact(2))
            .map(|lines| (strip.height_of(lines[0]), strip.height_of(lines[1])))
            .collect();
        for y in offset..offset + height {
            for x in 0..width {
                let (page_x, page_y) = strip.to_page(x as f32, y as f32);
                strip.image.pixels[y * WIDTH + x] = page.sample(page_x, page_y, 255.0).round() as u8;
            }
        }
        strip
    }

    /// The height in the picture of a height in the straightened page.
    fn height_of(&self, y: f32) -> f32 {
        (y + 0.5 - self.top) * self.scale - 0.5 + self.offset
    }

    /// Where something in the picture is on the page.
    pub fn to_page(&self, x: f32, y: f32) -> (f32, f32) {
        let page_x = (x + 0.5) / self.scale - 0.5 + self.left;
        let straight_y = (y - self.offset + 0.5) / self.scale - 0.5 + self.top;
        let position = ((page_x - self.left) / STEP).clamp(0.0, (self.bent.len() - 1) as f32);
        let before = (position as usize).min(self.bent.len().saturating_sub(2));
        let share = position - before as f32;
        let bent = |anchor: usize| {
            let (a, b) = (self.bent[before][anchor], self.bent[before + 1][anchor]);
            a + (b - a) * share
        };
        let last = self.straight.len() - 1;
        let next = self.straight.partition_point(|s| *s < straight_y);
        let page_y = if next == 0 {
            bent(0) + straight_y - self.straight[0]
        } else if next > last {
            bent(last) + straight_y - self.straight[last]
        } else {
            let (from, to) = (self.straight[next - 1], self.straight[next]);
            let share = (straight_y - from) / (to - from);
            bent(next - 1) + (bent(next) - bent(next - 1)) * share
        };
        (page_x, page_y)
    }

    /// The distance between two staff lines in the picture.
    pub fn unit(&self) -> f32 {
        let (top, bottom) = self.staves[0];
        (bottom - top) / (LINES - 1) as f32
    }

    /// The signs on a staff, with their places in the picture.
    pub fn find_signs(
        &self,
        page: &Image,
        staff: &Staff,
        network: &Network,
        options: &RunOptions,
    ) -> Result<Vec<Sign>, Error> {
        let mut signs = find_signs(page, staff, network, options)?;
        signs.iter_mut().for_each(|sign| sign.x = self.from_page(sign.x));
        Ok(signs)
    }

    /// Where something at `x` on the page is in the picture.
    pub fn from_page(&self, x: f32) -> f32 {
        (x + 0.5 - self.left) * self.scale - 0.5
    }
}
