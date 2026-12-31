//! Turns the symbols that were read into MusicXML.

mod builder;
mod model;
mod passes;
mod timing;
mod voices;
mod writer;

use crate::symbol::{Length, Symbol};
use crate::words::Heading;

/// Writes a score of parts, each with the symbols of all its lines.
pub fn to_musicxml(voices: &[Vec<Symbol>], heading: &Heading) -> String {
    let mut parts: Vec<model::Part> = voices
        .iter()
        .map(|voice| {
            let has_two_staves = voice.iter().any(Symbol::is_lower);
            let mut part = builder::build(voice, has_two_staves);
            passes::convert_beams(&mut part);
            voices::assign_voices(&mut part);
            passes::convert_ties(&mut part);
            voices::fill_gaps(&mut part);
            part
        })
        .collect();
    passes::shorten_rests_in_pickup(&mut parts);
    writer::write(&parts, heading)
}

/// The middle value, or the mean of the two middle ones.
fn median(mut values: Vec<Length>) -> Option<Length> {
    values.sort();
    let middle = values.len() / 2;
    let upper = *values.get(middle)?;
    Some(if values.len() % 2 == 1 { upper } else { (upper + values[middle - 1]) / 2 })
}
