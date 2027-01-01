//! Reads the symbols in the picture of a staff.

use rten::RunOptions;

use crate::image::Image;
use crate::models::Models;
use crate::second_look::Guide;
use crate::symbol::{vocabulary, Symbol};
use crate::Error;

/// The encoder's description of a picture: this many places with this many numbers each.
const PLACES: usize = 1280;
const NUMBERS: usize = 512;
/// The brightness of the pictures that the encoder was trained with.
const MEAN: f32 = 0.7931;
const DEVIATION: f32 = 0.1738;

/// The symbols with where they are in the picture.
pub fn read_symbols(
    strip: &Image,
    mut guide: Guide,
    models: &Models,
    options: &RunOptions,
) -> Result<Vec<Symbol>, Error> {
    let input: Vec<f32> =
        strip.pixels.iter().map(|&p| (p as f32 / 255.0 - MEAN) / DEVIATION).collect();
    let seen = models.encoder.run([1, 1, strip.height, strip.width], &input, Some(options))?.swap_remove(0);
    let words = vocabulary();
    let decoded = models.decoder.read(&seen, [1, PLACES, NUMBERS], options, |best, place| {
        guide.correct(best, place)
    })?;
    let symbols = decoded.into_iter().map(|symbol| {
        let [rhythm, pitch, lift, position, articulation, slur] = symbol.branches;
        let word = |words: &'static [String], i: usize| words.get(i).map_or(".", String::as_str);
        let mut result = Symbol::from_parts([
            word(&words.rhythm, rhythm),
            word(&words.pitch, pitch),
            word(&words.lift, lift),
            word(&words.articulation, articulation),
            word(&words.slur, slur),
            word(&words.position, position),
        ]);
        result.lift_certainty = symbol.lift_certainty;
        let (x, y) = symbol.place;
        result.place = Some(symbol.place).filter(|_| x.is_finite() && y.is_finite());
        result
    });
    Ok(symbols.collect())
}
