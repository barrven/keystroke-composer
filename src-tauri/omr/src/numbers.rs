//! Reads the numbers of time signatures and of rests for several measures. The decoder only tells
//! the beat type of a time signature, and can't count the measures of a rest.
//! Ported from homr's `number_recognition.py`.

use crate::image::Image;
use crate::models::{best_of, softmax, Network};
use crate::symbol::{Length, Symbol};
use crate::Error;

/// The picture around a number, in pixels, with this many for the distance between two lines.
const UNIT: f32 = 8.0;
const WIDTH: usize = 48;
const HEIGHT: usize = 80;
const UNITS_ABOVE: f32 = 5.0;

/// Digits come right aligned in slots, where 0 is an empty one.
const DIGIT_CLASSES: usize = 11;
const DENOMINATORS: [u32; 7] = [0, 1, 2, 4, 8, 16, 32];
/// Readings that are less likely are not used.
const LEAST_PROBABILITY: f32 = 0.6;

struct Reading {
    beats: Option<u32>,
    beat_type: u32,
    time_probability: f32,
    count: Option<u32>,
    count_probability: f32,
}

/// The lines of the staff in the picture.
#[derive(Clone, Copy)]
pub struct Lines {
    pub top: f32,
    pub unit: f32,
}

fn read(image: &Image, lines: Lines, xs: &[f32], network: &Network) -> Result<Vec<Reading>, Error> {
    if xs.is_empty() {
        return Ok(Vec::new());
    }
    let scale = lines.unit / UNIT;
    let mut input = Vec::with_capacity(xs.len() * WIDTH * HEIGHT);
    for x in xs {
        for row in 0..HEIGHT {
            for column in 0..WIDTH {
                let page_x = x + (column as f32 - WIDTH as f32 / 2.0) * scale;
                let page_y = lines.top + (row as f32 - UNITS_ABOVE * UNIT) * scale;
                input.push(image.sample(page_x, page_y, 255.0) / 255.0);
            }
        }
    }
    let results = network.run([xs.len(), 1, HEIGHT, WIDTH], &input, None)?;
    let [beats, beat_types, counts] = &results[..] else {
        return Err(Error::Model("unexpected results from the number model".into()));
    };
    let of = |results: &[f32], i: usize| -> Vec<f32> {
        let size = results.len() / xs.len();
        results[i * size..][..size].to_vec()
    };
    let readings = (0..xs.len()).map(|i| {
        let (beats, beats_probability) = digits(&of(beats, i));
        let beat_types = softmax(&of(beat_types, i));
        let best = best_of(&beat_types);
        let (count, count_probability) = digits(&of(counts, i));
        Reading {
            beats,
            beat_type: DENOMINATORS.get(best).copied().unwrap_or(0),
            time_probability: beats_probability * beat_types[best],
            count,
            count_probability,
        }
    });
    Ok(readings.collect())
}

/// The number in the slots, `None` if there is none, and how likely it is.
fn digits(scores: &[f32]) -> (Option<u32>, f32) {
    let mut number = None;
    let mut is_valid = true;
    let mut probability = 1.0;
    for slot in scores.chunks_exact(DIGIT_CLASSES) {
        let chances = softmax(slot);
        let best = best_of(&chances);
        probability *= chances[best];
        match (number, best as u32) {
            (None, 0) => {}
            // The first digit can't be 0, and digits follow each other without a gap.
            (None, 1) | (Some(_), 0) => is_valid = false,
            (before, digit) => number = Some(before.unwrap_or(0) * 10 + digit - 1),
        }
    }
    (number.filter(|_| is_valid), probability)
}

/// Adds the numbers to the symbols of a staff. `barlines` and the places of the symbols are in the
/// picture. A grand staff has its time signature in both staves, and no rests for several measures.
pub fn add_numbers(
    image: &Image,
    symbols: &mut Vec<Symbol>,
    lines: Lines,
    barlines: &[f32],
    is_grand_staff: bool,
    network: &Network,
) -> Result<(), Error> {
    let times: Vec<(usize, f32)> = (symbols.iter().enumerate())
        .filter(|(_, s)| s.rhythm.starts_with("timeSignature/"))
        .filter_map(|(i, s)| Some((i, s.place?.0)))
        .collect();
    let xs: Vec<f32> = times.iter().map(|(_, x)| *x).collect();
    for ((i, _), reading) in times.into_iter().zip(read(image, lines, &xs, network)?) {
        if let (Some(beats), 2 | 4 | 8 | 16) = (reading.beats, reading.beat_type) {
            if reading.time_probability >= LEAST_PROBABILITY {
                symbols[i].rhythm = format!("timeSignature{beats}/{}", reading.beat_type);
            }
        }
    }
    if !is_grand_staff {
        add_rest_counts(image, symbols, lines, barlines, network)?;
    }
    Ok(())
}

fn takes_time(symbol: &Symbol) -> bool {
    symbol.is_timed() && !symbol.is_grace()
}

/// The indices of the symbols in every measure that has notes or rests.
fn measures(symbols: &[Symbol]) -> Vec<Vec<usize>> {
    let mut result: Vec<Vec<usize>> = vec![Vec::new()];
    for (i, symbol) in symbols.iter().enumerate() {
        let current = result.last_mut().expect("starts with one");
        if !symbol.is_barline() {
            current.push(i);
        } else if current.iter().any(|&i| takes_time(&symbols[i])) {
            result.push(Vec::new());
        }
    }
    result.retain(|measure| measure.iter().any(|&i| takes_time(&symbols[i])));
    result
}

fn add_rest_counts(
    image: &Image,
    symbols: &mut Vec<Symbol>,
    lines: Lines,
    barlines: &[f32],
    network: &Network,
) -> Result<(), Error> {
    let measures = measures(symbols);
    let mut spans = spans_between(barlines, lines, extent(image, lines));
    let first = symbols.iter().find(|s| takes_time(s) || s.is_barline());
    if first.is_some_and(Symbol::is_barline) && !spans.is_empty() {
        // Before it there are only clefs and signatures.
        spans.remove(0);
    }
    let matches = spans.len() == measures.len();
    let mut lengths: Vec<Length> = (measures.iter())
        .map(|m| m.iter().map(|&i| &symbols[i]).filter(|s| takes_time(s)))
        .filter(|timed| timed.clone().count() > 1)
        .map(|timed| timed.map(Symbol::length).sum())
        .collect();
    lengths.sort();
    let typical = lengths.get(lengths.len() / 2).copied();

    // The rests that fill a measure, with the place of their measure.
    let mut rests: Vec<(usize, &[usize], Option<(f32, f32)>)> = Vec::new();
    for (number, measure) in measures.iter().enumerate() {
        let Some(rest) = full_measure_rest(symbols, measure, typical) else {
            continue;
        };
        let span = if matches {
            Some(spans[number])
        } else {
            let x = symbols[rest].place.map(|(x, _)| x);
            x.and_then(|x| spans.iter().copied().find(|(a, b)| (*a..=*b).contains(&x)))
        };
        let span = span.map(|(start, end)| {
            let is_sign = |s: &&Symbol| {
                s.is_clef() || s.rhythm.starts_with("key") || s.rhythm.starts_with("time")
            };
            let signs = measure.iter().map(|&i| &symbols[i]).filter(is_sign);
            let ends = signs.filter_map(|s| s.place).map(|(x, _)| x).filter(|x| *x > start);
            (ends.reduce(f32::max).map_or(start, |x| x + 1.5 * lines.unit), end)
        });
        rests.push((rest, measure, span));
    }
    // If two rests seem to be in the same place, neither is reliable.
    let spans: Vec<_> = rests.iter().map(|(.., span)| *span).collect();
    rests.iter_mut().filter(|(.., span)| !matches && spans.iter().filter(|s| *s == span).count() > 1)
        .for_each(|(.., span)| *span = None);
    let readable = rests.iter().filter_map(|(rest, _, span)| Some((*rest, (*span)?)));
    let (readable, xs): (Vec<usize>, Vec<f32>) =
        readable.map(|(rest, (start, end))| (rest, (start + end) / 2.0)).unzip();
    let counts: Vec<(usize, u32)> = (readable.into_iter())
        .zip(read(image, lines, &xs, network)?)
        .filter(|(_, reading)| reading.count_probability >= LEAST_PROBABILITY)
        .filter_map(|(rest, reading)| Some((rest, reading.count?)))
        .collect();

    let mut dropped = vec![false; symbols.len()];
    let mut changes: Vec<(usize, u32)> = Vec::new();
    for (rest, measure, _) in rests {
        let count = counts.iter().find(|(r, _)| *r == rest).map(|(_, count)| *count);
        let Some(count) = count.or(symbols[rest].is_multirest().then_some(1)) else {
            continue;
        };
        for &i in measure {
            let symbol = &symbols[i];
            dropped[i] |= i != rest && (symbol.rhythm == "chord" || symbol.rhythm.starts_with("rest"));
        }
        changes.push((rest, count));
    }
    for (rest, count) in changes {
        let symbol = &mut symbols[rest];
        *symbol = Symbol {
            place: symbol.place,
            ..if count == 1 {
                Symbol::new("measureRest").at(&symbol.position)
            } else {
                Symbol { rhythm: format!("rest_{count}m"), ..symbol.clone() }
            }
        };
    }
    let mut dropped = dropped.into_iter();
    symbols.retain(|_| !dropped.next().unwrap_or(false));
    Ok(())
}

/// The rest which fills a measure that has only rests. The decoder often reads the bar of a rest
/// for several measures as several rests.
fn full_measure_rest(symbols: &[Symbol], measure: &[usize], typical: Option<Length>) -> Option<usize> {
    let timed = || measure.iter().copied().filter(|&i| takes_time(&symbols[i]));
    if timed().any(|i| symbols[i].is_note()) {
        return None;
    }
    if let Some(rest) = timed().find(|&i| symbols[i].is_multirest()) {
        return Some(rest);
    }
    let longest = timed().rev().max_by_key(|&i| symbols[i].length())?;
    // This leaves out a short rest before a repeat sign that splits a measure.
    let length = symbols[longest].length();
    (length >= Length::new(1, 2) || typical.is_some_and(|t| length >= t)).then_some(longest)
}

/// From where to where the picture shows staff lines.
fn extent(image: &Image, lines: Lines) -> (f32, f32) {
    let rows: Vec<&[u8]> = (0..5)
        .map(|i| (lines.top + i as f32 * lines.unit).round() as usize)
        .filter(|&y| y < image.height)
        .map(|y| image.row(y))
        .collect();
    let has_lines = |x: &usize| rows.iter().filter(|row| row[*x] < 170).count() >= 3;
    let first = (0..image.width).find(has_lines).unwrap_or(0);
    let last = (0..image.width).rev().find(has_lines).unwrap_or(image.width - 1);
    (first as f32, last as f32)
}

fn spans_between(barlines: &[f32], lines: Lines, (start, end): (f32, f32)) -> Vec<(f32, f32)> {
    // The first barline can be the one at the start of the system.
    let inside = start + 4.0 * lines.unit..end - 2.0 * lines.unit;
    let mut bounds = vec![start];
    bounds.extend(barlines.iter().filter(|x| inside.contains(x)));
    bounds.push(end);
    bounds.sort_by(f32::total_cmp);
    let spans = bounds.windows(2).map(|pair| (pair[0], pair[1]));
    spans.filter(|(a, b)| b - a > 2.0 * lines.unit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scores(slots: &[usize]) -> Vec<f32> {
        let slot = |best| (0..DIGIT_CLASSES).map(move |i| if i == best { 20.0 } else { 0.0 });
        slots.iter().flat_map(|&best| slot(best)).collect()
    }

    #[test]
    fn digits_are_right_aligned() {
        assert_eq!(digits(&scores(&[0, 4])).0, Some(3));
        assert_eq!(digits(&scores(&[2, 3])).0, Some(12));
        assert_eq!(digits(&scores(&[2, 0])).0, None);
        assert_eq!(digits(&scores(&[0, 1])).0, None);
        assert_eq!(digits(&scores(&[0, 0])).0, None);
    }
}
