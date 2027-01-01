//! Turns the symbols that were read into MusicXML.

mod builder;
mod model;
mod passes;
mod timing;
mod voices;
mod writer;

use crate::instruments;
use crate::parts;
use crate::symbol::{Length, Symbol};
use crate::words::Heading;

/// Writes a score of parts.
pub fn to_musicxml(lines: &[parts::Part], heading: &Heading) -> String {
    let mut parts: Vec<model::Part> = lines
        .iter()
        .map(|line| {
            let voice = &line.symbols;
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
    name_parts(&mut parts, lines);
    writer::write(&parts, heading)
}

/// Gives the parts their names and the sounds of their instruments.
fn name_parts(parts: &mut [model::Part], lines: &[parts::Part]) {
    let labels: Vec<_> = lines.iter().map(|line| line.label.as_ref()).collect();
    // A single staff above a piano is mostly sung.
    let has_piano = parts.iter().any(|part| part.has_two_staves);
    let names = parts.iter().zip(&labels).enumerate().map(|(i, (part, label))| match label {
        Some(label) => label.name.clone(),
        None if part.has_two_staves => "Piano".to_string(),
        None if has_piano => "Voice".to_string(),
        None => format!("Staff {}", i + 1),
    });
    let mut names: Vec<String> = names.collect();
    instruments::tell_apart(&mut names, &labels);
    let openings = parts.iter().map(model::Part::opening);
    let sounds = instruments::sounds_of(&labels.into_iter().zip(openings).collect::<Vec<_>>());
    for ((part, name), sound) in parts.iter_mut().zip(names).zip(sounds) {
        (part.name, part.sound) = (name, sound);
    }
}

/// The middle value, or the mean of the two middle ones.
fn median(mut values: Vec<Length>) -> Option<Length> {
    values.sort();
    let middle = values.len() / 2;
    let upper = *values.get(middle)?;
    Some(if values.len() % 2 == 1 { upper } else { (upper + values[middle - 1]) / 2 })
}
