//! Grayscale images and the few operations on them that reading music needs.

/// 0 is black, 255 is white.
#[derive(Clone, Debug)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

impl Image {
    pub fn new(width: usize, height: usize, value: u8) -> Self {
        Image { width, height, pixels: vec![value; width * height] }
    }

    pub fn row(&self, y: usize) -> &[u8] {
        &self.pixels[y * self.width..][..self.width]
    }

    /// The value between the pixel centers, which are at whole numbers. `outside` beyond the edges.
    pub fn sample(&self, x: f32, y: f32, outside: f32) -> f32 {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let at = |x: f32, y: f32| {
            if x < 0.0 || y < 0.0 || x >= self.width as f32 || y >= self.height as f32 {
                outside
            } else {
                self.pixels[y as usize * self.width + x as usize] as f32
            }
        };
        let top = at(x0, y0) * (1.0 - fx) + at(x0 + 1.0, y0) * fx;
        let bottom = at(x0, y0 + 1.0) * (1.0 - fx) + at(x0 + 1.0, y0 + 1.0) * fx;
        top * (1.0 - fy) + bottom * fy
    }

    /// Makes the image smaller: every new pixel is the mean of the area that it covers.
    pub fn shrink(&self, width: usize, height: usize) -> Image {
        let columns = Shares::new(self.width, width);
        let rows = Shares::new(self.height, height);
        let mut result = Image::new(width, height, 0);
        let mut sums = vec![0f32; width];
        for (y, out) in result.pixels.chunks_exact_mut(width).enumerate() {
            sums.fill(0.0);
            for &(source, share) in rows.of(y) {
                let line = self.row(source);
                for (x, sum) in sums.iter_mut().enumerate() {
                    let value: f32 = columns.of(x).iter().map(|&(s, w)| line[s] as f32 * w).sum();
                    *sum += value * share;
                }
            }
            for (pixel, sum) in out.iter_mut().zip(&sums) {
                *pixel = sum.round() as u8;
            }
        }
        result
    }

    /// Evens out the contrast, like OpenCV's `createCLAHE(1.0, (8, 8))`, which the models were
    /// trained with.
    pub fn equalized(&self) -> Image {
        const TILES: usize = 8;
        let tile_width = self.width.div_ceil(TILES);
        let tile_height = self.height.div_ceil(TILES);
        let area = tile_width * tile_height;
        let limit = (area / 256).max(1);
        // Beyond the edges the image is mirrored.
        let mirrored = |i: usize, size: usize| if i < size { i } else { (2 * size).saturating_sub(i + 2) };

        let mut tables = vec![[0u8; 256]; TILES * TILES];
        for (tile, table) in tables.iter_mut().enumerate() {
            let (left, top) = (tile % TILES * tile_width, tile / TILES * tile_height);
            let mut histogram = [0usize; 256];
            for y in top..top + tile_height {
                let line = self.row(mirrored(y, self.height));
                for x in left..left + tile_width {
                    histogram[line[mirrored(x, self.width)] as usize] += 1;
                }
            }
            let clipped: usize = histogram.iter().map(|n| n.saturating_sub(limit)).sum();
            for n in &mut histogram {
                *n = (*n).min(limit) + clipped / 256;
            }
            let rest = clipped % 256;
            if rest > 0 {
                let step = (256 / rest).max(1);
                histogram.iter_mut().step_by(step).take(rest).for_each(|n| *n += 1);
            }
            let mut sum = 0;
            for (value, n) in table.iter_mut().zip(histogram) {
                sum += n;
                *value = (sum as f32 * 255.0 / area as f32).round_ties_even().min(255.0) as u8;
            }
        }

        let mut result = self.clone();
        let neighbors = |i: usize, size: usize| {
            let position = i as f32 / size as f32 - 0.5;
            let first = position.floor();
            let clamp = |t: f32| t.clamp(0.0, (TILES - 1) as f32) as usize;
            (clamp(first), clamp(first + 1.0), position - first)
        };
        for (y, line) in result.pixels.chunks_exact_mut(self.width).enumerate() {
            let (above, below, fy) = neighbors(y, tile_height);
            for (x, pixel) in line.iter_mut().enumerate() {
                let (left, right, fx) = neighbors(x, tile_width);
                let at = |column: usize, row: usize| tables[row * TILES + column][*pixel as usize] as f32;
                let top = at(left, above) * (1.0 - fx) + at(right, above) * fx;
                let bottom = at(left, below) * (1.0 - fx) + at(right, below) * fx;
                *pixel = (top * (1.0 - fy) + bottom * fy).round_ties_even() as u8;
            }
        }
        result
    }
}

/// Groups of neighboring pixels that are marked, as indices.
pub fn connected(mut free: Vec<bool>, width: usize) -> Vec<Vec<usize>> {
    let mut areas = Vec::new();
    for start in 0..free.len() {
        if !std::mem::take(&mut free[start]) {
            continue;
        }
        let mut area = vec![start];
        let mut next = 0;
        while next < area.len() {
            let (x, y) = (area[next] % width, area[next] / width);
            next += 1;
            for ny in y.saturating_sub(1)..=(y + 1).min(free.len() / width - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let neighbor = ny * width + nx;
                    if std::mem::take(&mut free[neighbor]) {
                        area.push(neighbor);
                    }
                }
            }
        }
        areas.push(area);
    }
    areas
}

/// Which old pixels each new one covers, and how much of the new one they make up.
struct Shares {
    shares: Vec<(usize, f32)>,
    starts: Vec<usize>,
}

impl Shares {
    fn new(old: usize, new: usize) -> Self {
        let scale = old as f64 / new as f64;
        let mut shares = Vec::new();
        let mut starts = vec![0];
        for i in 0..new {
            let (start, end) = (i as f64 * scale, (i + 1) as f64 * scale);
            for source in start as usize..(end.ceil() as usize).min(old) {
                let covered = end.min(source as f64 + 1.0) - start.max(source as f64);
                if covered > 1e-6 {
                    shares.push((source, (covered / (end - start)) as f32));
                }
            }
            starts.push(shares.len());
        }
        Shares { shares, starts }
    }

    fn of(&self, i: usize) -> &[(usize, f32)] {
        &self.shares[self.starts[i]..self.starts[i + 1]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinking_takes_the_mean() {
        let image = Image { width: 3, height: 2, pixels: vec![0, 90, 180, 0, 90, 180] };
        assert_eq!(image.shrink(1, 1).pixels, [90]);
        assert_eq!(image.shrink(2, 2).pixels, [30, 150, 30, 150]);
    }

    #[test]
    fn sampling_interpolates() {
        let image = Image { width: 2, height: 1, pixels: vec![0, 100] };
        assert_eq!(image.sample(0.5, 0.0, 255.0), 50.0);
        assert_eq!(image.sample(-3.0, 0.0, 255.0), 255.0);
    }
}
