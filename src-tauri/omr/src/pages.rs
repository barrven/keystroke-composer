//! Draws the pages of a PDF file.

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

use crate::image::Image;
use crate::Error;

/// The width that the models were trained with, in pixels.
pub const PAGE_WIDTH: usize = 1920;
/// Pages are drawn larger and then shrunk, which keeps thin staff lines even.
const OVERSAMPLING: f32 = 2.0;
/// Pages longer than this many times their width are cut off. Keeps memory in bounds.
const LONGEST_PAGE: f32 = 4.0;

pub struct Document {
    pdf: Pdf,
}

impl Document {
    pub fn open(bytes: Vec<u8>) -> Result<Self, Error> {
        match Pdf::new(bytes) {
            Ok(pdf) => Ok(Document { pdf }),
            Err(hayro::hayro_syntax::LoadPdfError::Decryption(_)) => Err(Error::Protected),
            Err(_) => Err(Error::NotAPdf),
        }
    }

    pub fn page_count(&self) -> usize {
        self.pdf.pages().len()
    }

    pub fn draw(&self, index: usize) -> Option<Image> {
        let page = self.pdf.pages().get(index)?;
        let (width, height) = page.render_dimensions();
        if !(width > 0.0 && height > 0.0) {
            return None;
        }
        let height = height.min(width * LONGEST_PAGE);
        let scale = PAGE_WIDTH as f32 * OVERSAMPLING / width;
        let settings = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE };
        let drawn = hayro::render(
            page,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &settings,
        );
        let drawn_width = drawn.width() as usize;
        let mut large = Image::new(drawn_width, drawn.height() as usize, 0);
        for (gray, color) in large.pixels.iter_mut().zip(drawn.data()) {
            let (r, g, b) = (color.r as u32, color.g as u32, color.b as u32);
            *gray = ((299 * r + 587 * g + 114 * b + 500) / 1000) as u8;
        }
        let page_height = (height / width * PAGE_WIDTH as f32).round() as usize;
        Some(large.shrink(PAGE_WIDTH, page_height.max(1)))
    }
}
