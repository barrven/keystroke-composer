//! Corrects what the decoder says with the clefs and accidentals that [`signs`](crate::signs) found.
//!
//! Clefs and key signatures are corrected while it reads, since everything it writes afterwards
//! follows from them. Accidentals are corrected once the whole line is read.

use std::collections::HashMap;

use crate::signs::{Kind, Sign};
use crate::symbol::{vocabulary, Symbol, EMPTY};
use crate::words::in_order;

/// The signs on one staff, with their places in the picture that the encoder gets.
pub struct Guide {
    staves: Vec<Vec<Clue>>,
    /// The distance between two staff lines in the picture.
    unit: f32,
    /// The number of the last clef on each staff.
    clefs: Vec<Option<usize>>,
    after_chord: bool,
    has_notes: bool,
}

struct Clue {
    sign: Sign,
    is_used: bool,
}

/// How sure a clef has to be to replace another one, and to add one that the decoder left out.
const TO_REPLACE: f32 = 0.5;
const TO_ADD: f32 = 0.75;

impl Guide {
    /// Takes the signs of each staff, the upper one first.
    pub fn new(staves: Vec<Vec<Sign>>, unit: f32) -> Self {
        let clues = |signs: Vec<Sign>| {
            signs.into_iter().map(|sign| Clue { sign, is_used: false }).collect()
        };
        let clefs = vec![None; staves.len()];
        let staves = staves.into_iter().map(clues).collect();
        Guide { staves, unit, clefs, after_chord: false, has_notes: false }
    }

    /// Gets the best number of every branch and where the decoder looked, and may change them.
    pub fn correct(&mut self, best: &mut [usize; 6], (x, _): (f32, f32)) {
        let words = vocabulary();
        let Some(rhythm) = words.rhythm.get(best[0]).filter(|_| x.is_finite()) else {
            return;
        };
        let after_chord = std::mem::replace(&mut self.after_chord, rhythm == "chord");
        let staff = words.position.get(best[3]).is_some_and(|p| p.starts_with("lower")) as usize;
        if rhythm.starts_with("clef") {
            self.correct_clef(best, staff, x);
        } else if rhythm.starts_with("keySignature") {
            if let Some(fifths) = self.key_near(staff, x) {
                best[0] = number_of(&format!("keySignature_{fifths}")).unwrap_or(best[0]);
            }
        } else if rhythm != "chord" && !after_chord {
            // No note can be where the clef is. If it was missed, the decoder often looks there
            // for the note after it.
            let limit = x + 1.0 * self.unit;
            for (staff, clues) in self.staves.iter_mut().enumerate() {
                let missed = clues.iter_mut().find(|c| {
                    !c.is_used && c.sign.x < limit && c.sign.certainty >= TO_ADD && clef_name(&c.sign).is_some()
                });
                if let Some((clue, number)) =
                    missed.and_then(|c| { let n = number_of(&clef_name(&c.sign)?)?; Some((c, n)) })
                {
                    clue.is_used = true;
                    self.clefs[staff] = Some(number);
                    *best = [number, 0, 0, if staff == 0 { 1 } else { 3 }, 0, 0];
                    return;
                }
            }
            self.has_notes |= rhythm.starts_with("note") || rhythm.starts_with("rest");
        }
    }

    fn correct_clef(&mut self, best: &mut [usize; 6], staff: usize, x: f32) {
        let (Some(clues), Some(last)) = (self.staves.get_mut(staff), self.clefs.get_mut(staff)) else {
            return;
        };
        let reaches_to = |clue: &Clue, units: f32| (clue.sign.x - x).abs() < units * self.unit;
        // The places are least exact at the start of a line.
        let reaches: &[f32] = if self.has_notes { &[4.0, 8.0] } else { &[12.0] };
        // Clefs come in order, so the next one that wasn't read yet is meant.
        let next = reaches.iter().find_map(|&units| {
            clues.iter().position(|c| !c.is_used && reaches_to(c, units) && clef_name(&c.sign).is_some())
        });
        if let Some(clue) = next.map(|i| &mut clues[i]) {
            clue.is_used = true;
            let name = clef_name(&clue.sign).unwrap_or_default();
            // The decoder's may also be an octave higher or lower.
            let is_same = vocabulary().rhythm[best[0]].starts_with(&name);
            if clue.sign.certainty >= TO_REPLACE && !is_same {
                best[0] = number_of(&name).unwrap_or(best[0]);
            }
        } else if let Some(last) = last.filter(|_| {
            !clues.iter().any(|c| !c.is_used && c.sign.is_clef() && reaches_to(c, reaches[0]))
        }) {
            // There is none, so it goes on in the same clef.
            best[0] = last;
        }
        *last = Some(best[0]);
    }

    /// The key signature around `x`, if the signs there are one.
    fn key_near(&self, staff: usize, x: f32) -> Option<i32> {
        let signs: Vec<&Sign> = self.staves.get(staff)?.iter().map(|c| &c.sign).collect();
        let distance = |run: &[&Sign]| {
            let (from, to) = (run[0].x, run[run.len() - 1].x);
            (from - x).max(x - to).max(0.0)
        };
        let run = runs_of(&signs, self.unit)
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .filter(|run| distance(run) < 3.0 * self.unit)?;
        let clef = signs.iter().rfind(|s| s.is_clef() && s.x < run[0].x)?;
        let canceled = run.iter().take_while(|s| raised(s) == 0).count();
        let (naturals, signs) = run.split_at(canceled);
        let Some(first) = signs.first() else {
            return Some(0).filter(|_| !naturals.is_empty());
        };
        let count = key_length(signs, &clef_name(clef)?);
        // Right after the key there can be a note with an accidental.
        let is_apart = |next: &&Sign| next.x - signs[count - 1].x > 1.3 * self.unit;
        (count > 0 && signs.get(count).is_none_or(is_apart)).then(|| raised(first) * count as i32)
    }
}

fn raised(sign: &Sign) -> i32 {
    match sign.kind {
        Kind::Accidental(raised) => raised,
        _ => 0,
    }
}

/// Accidentals that are close together.
fn runs_of<'a>(signs: &'a [&'a Sign], unit: f32) -> impl Iterator<Item = &'a [&'a Sign]> {
    let runs = signs.chunk_by(move |a, b| !a.is_clef() && !b.is_clef() && b.x - a.x < 2.2 * unit);
    runs.filter(|run| !run[0].is_clef())
}

fn number_of(rhythm: &str) -> Option<usize> {
    vocabulary().rhythm.iter().position(|r| r == rhythm)
}

/// The name that the decoder has for a clef.
fn clef_name(sign: &Sign) -> Option<String> {
    let line = (sign.step / 2.0).round() as i32 + 1;
    let (letter, lines) = match sign.kind {
        Kind::GClef => ('G', 1..=2),
        Kind::FClef => ('F', 3..=5),
        Kind::CClef => ('C', 1..=5),
        Kind::Accidental(_) => return None,
    };
    lines.contains(&line).then(|| format!("clef_{letter}{line}"))
}

/// The note on the bottom line, counted in steps from C0.
pub fn bottom_line(clef: &str) -> Option<i32> {
    let mut name = clef.strip_prefix("clef_")?.chars();
    let note = match name.next()? {
        'G' => 4 * 7 + 4,
        'F' => 3 * 7 + 3,
        'C' => 4 * 7,
        _ => return None,
    };
    let line = name.next()?.to_digit(10)? as i32;
    Some(note - 2 * (line - 1))
}

/// How many signs from the first one on are a key signature. Its sharps or flats come in a fixed
/// order, which tells them from accidentals and shows if one was missed.
fn key_length(signs: &[&Sign], clef: &str) -> usize {
    let (Some(bottom), Some(first)) = (bottom_line(clef), signs.first()) else {
        return 0;
    };
    let kind = raised(first);
    let order = match kind {
        1 => SHARPS,
        -1 => FLATS,
        _ => return 0,
    };
    let fits = |(sign, note): &(&&Sign, i32)| {
        raised(sign) == kind && (bottom + sign.step.round() as i32).rem_euclid(7) == *note
    };
    signs.iter().zip(order).take_while(fits).count()
}

/// The notes of key signatures in their order, counted in steps from C.
const SHARPS: [i32; 7] = [3, 0, 4, 1, 5, 2, 6];
const FLATS: [i32; 7] = [6, 2, 5, 1, 4, 0, 3];

/// By how much a key signature with this many sharps, or flats below 0, raises a note.
fn raised_by_key(fifths: i32, note: i32) -> i32 {
    let order = if fifths > 0 { SHARPS } else { FLATS };
    let is_in_key = order[..(fifths.unsigned_abs() as usize).min(7)].contains(&note.rem_euclid(7));
    if is_in_key { fifths.signum() } else { 0 }
}

/// How sure the decoder has to be of an accidental that doesn't follow from what was before.
const SURE: f32 = 0.99;
/// The same for an accidental that it reads where none was found.
const SURE_WITHOUT_SIGN: f32 = 0.92;
/// How sure a double sharp or flat has to be, which the decoder hardly knows.
const SURE_DOUBLE: f32 = 0.8;
const LEAST_CERTAINTY: f32 = 0.5;

/// A note that the accidentals of a staff are given to.
struct Note {
    symbol: usize,
    x: f32,
    /// Counted from the bottom line.
    step: i32,
}

/// Corrects how much the notes of a line are raised. `staves` has the signs on each staff, with
/// their places in the picture.
pub fn correct_accidentals(symbols: &mut [Symbol], staves: &[Vec<Sign>], unit: f32) {
    let across = in_order(symbols);
    for (staff, signs) in staves.iter().enumerate() {
        let is_here = |symbol: &Symbol| symbol.is_lower() == (staff == 1);
        let mut notes: Vec<Note> = Vec::new();
        let mut bottom = None;
        for (i, symbol) in symbols.iter().enumerate().filter(|(_, symbol)| is_here(symbol)) {
            if symbol.is_clef() {
                bottom = bottom_line(&symbol.rhythm);
            } else if let (Some(bottom), Some(pitch), Some(x)) = (bottom, steps_of(symbol), across[i]) {
                notes.push(Note { symbol: i, x, step: pitch - bottom });
            }
        }
        let signs = without_keys(signs, unit);
        let printed = give_to_notes(&signs, &notes, symbols, unit);

        // What a note is raised by if nothing is printed at it.
        let mut fifths = 0;
        let mut in_measure: HashMap<i32, i32> = HashMap::new();
        let mut last: HashMap<i32, i32> = HashMap::new();
        let mut before: HashMap<i32, i32> = HashMap::new();
        for i in 0..symbols.len() {
            if let Some(key) = symbols[i].rhythm.strip_prefix("keySignature_") {
                fifths = key.parse().unwrap_or(0);
            } else if symbols[i].is_barline() {
                in_measure.clear();
                before = std::mem::take(&mut last);
            }
            let Some(pitch) = steps_of(&symbols[i]).filter(|_| is_here(&symbols[i])) else {
                continue;
            };
            let in_key = raised_by_key(fifths, pitch);
            let is_held = symbols[i].slur.split('_').any(|s| s == "slurStop");
            let held = before.get(&pitch).filter(|_| is_held);
            let expected = in_measure.get(&pitch).or(held).copied().unwrap_or(in_key);
            let read = raised_by(&symbols[i]);
            let is_sure = symbols[i].lift_certainty >= SURE;
            let sign = printed.get(&i);
            let is_faint = || {
                let note = notes.iter().find(|note| note.symbol == i);
                note.is_some_and(|note| {
                    signs.iter().any(|s| {
                        s.certainty < LEAST_CERTAINTY
                            && (s.step - note.step as f32).abs() < 1.2
                            && (-2.0..4.5).contains(&((note.x - s.x) / unit))
                    })
                })
            };
            let value = match sign {
                Some(sign) => {
                    let is_double = raised(sign).abs() == 2 && sign.certainty > SURE_DOUBLE;
                    // If the decoder is sure of what is expected anyway, the sign is another note's.
                    if is_sure && read == expected && !is_double { read } else { raised(sign) }
                }
                None if is_sure || is_faint() => read,
                None if read != 0 && symbols[i].lift_certainty >= SURE_WITHOUT_SIGN => read,
                None => expected,
            };
            if value != read {
                symbols[i].lift = lift_of(value).to_string();
            }
            if sign.is_some() || value != in_key || in_measure.contains_key(&pitch) {
                in_measure.insert(pitch, value);
            }
            last.insert(pitch, value);
        }
    }
}

/// The accidentals that are not part of a key signature.
fn without_keys(signs: &[Sign], unit: f32) -> Vec<Sign> {
    let all: Vec<&Sign> = signs.iter().collect();
    let mut in_keys: Vec<f32> = Vec::new();
    for run in runs_of(&all, unit) {
        let Some(clef) = signs.iter().rfind(|s| s.is_clef() && s.x < run[0].x) else {
            continue;
        };
        let count = clef_name(clef).map_or(0, |clef| key_length(run, &clef));
        let follows_clef = run[0].x - clef.x < 5.0 * unit
            && !signs.iter().any(|s| s.x > clef.x && s.x < run[0].x);
        if follows_clef || count >= 3 {
            in_keys.extend(run[..count].iter().map(|s| s.x));
        }
    }
    signs.iter().filter(|s| !s.is_clef() && !in_keys.contains(&s.x)).copied().collect()
}

/// Finds the note that each sign belongs to. Returns the signs by the symbol of their note.
fn give_to_notes(signs: &[Sign], notes: &[Note], symbols: &[Symbol], unit: f32) -> HashMap<usize, Sign> {
    let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
    for (n, note) in notes.iter().enumerate() {
        for (s, sign) in signs.iter().enumerate().filter(|(_, s)| s.certainty >= LEAST_CERTAINTY) {
            let across = (note.x - sign.x) / unit;
            let apart = (sign.step - note.step as f32).abs();
            // Heights are less exact far from the staff.
            let outside = (note.step - 9).max(-1 - note.step).max(0) as f32;
            if (-3.0..5.0).contains(&across) && apart < 0.8 + 0.1 * outside {
                let is_read = raised(sign) == raised_by(&symbols[note.symbol]);
                let cost = (across - 1.1).abs() + 2.0 * (apart - 0.3).max(0.0);
                pairs.push((if is_read { cost } else { cost + 1.0 }, n, s));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut result = HashMap::new();
    let mut is_given = vec![false; signs.len()];
    for (_, n, s) in pairs {
        if !is_given[s] && !result.contains_key(&notes[n].symbol) {
            is_given[s] = true;
            result.insert(notes[n].symbol, signs[s]);
        }
    }
    result
}

/// The pitch of a note without its accidental, counted in steps from C0.
fn steps_of(symbol: &Symbol) -> Option<i32> {
    let mut pitch = symbol.pitch.chars();
    let step = "CDEFGAB".find(pitch.next()?)? as i32;
    Some(7 * pitch.as_str().parse::<i32>().ok()? + step).filter(|_| symbol.is_note())
}

/// By how many semitones the decoder says that a note is raised.
pub fn raised_by(symbol: &Symbol) -> i32 {
    match symbol.lift.as_str() {
        "#" => 1,
        "##" => 2,
        "b" => -1,
        "bb" => -2,
        _ => 0,
    }
}

fn lift_of(raised: i32) -> &'static str {
    match raised {
        1 => "#",
        2 => "##",
        -1 => "b",
        -2 => "bb",
        _ => EMPTY,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNIT: f32 = 10.0;

    fn sign(kind: Kind, x: f32, step: i32) -> Sign {
        Sign { kind, x, step: step as f32, certainty: 0.9 }
    }

    /// Lets the decoder say a symbol, and returns what becomes of it.
    fn say(guide: &mut Guide, rhythm: &str, x: f32) -> &'static str {
        let mut best = [number_of(rhythm).unwrap(), 0, 0, 1, 0, 0];
        guide.correct(&mut best, (x, 0.0));
        &vocabulary().rhythm[best[0]]
    }

    fn tenor_clef_with_five_flats() -> Vec<Sign> {
        let flats = [5, 8, 4, 7, 3].into_iter().enumerate();
        let flats = flats.map(|(i, step)| sign(Kind::Accidental(-1), 50.0 + 10.0 * i as f32, step));
        [sign(Kind::CClef, 20.0, 6)].into_iter().chain(flats).collect()
    }

    #[test]
    fn a_wrong_clef_and_key_are_replaced() {
        let mut guide = Guide::new(vec![tenor_clef_with_five_flats()], UNIT);
        assert_eq!(say(&mut guide, "clef_C3", 40.0), "clef_C4");
        assert_eq!(say(&mut guide, "keySignature_-3", 80.0), "keySignature_-5");
    }

    #[test]
    fn a_missed_clef_is_added_before_the_next_note() {
        let signs = vec![sign(Kind::FClef, 20.0, 6), sign(Kind::CClef, 300.0, 6)];
        let mut guide = Guide::new(vec![signs], UNIT);
        assert_eq!(say(&mut guide, "clef_F4", 25.0), "clef_F4");
        assert_eq!(say(&mut guide, "note_4", 200.0), "note_4");
        assert_eq!(say(&mut guide, "barline", 320.0), "clef_C4");
        assert_eq!(say(&mut guide, "barline", 320.0), "barline");
    }

    #[test]
    fn a_clef_that_is_not_there_changes_nothing() {
        let mut guide = Guide::new(vec![vec![sign(Kind::GClef, 20.0, 2)]], UNIT);
        assert_eq!(say(&mut guide, "clef_G2", 25.0), "clef_G2");
        assert_eq!(say(&mut guide, "note_4", 100.0), "note_4");
        assert_eq!(say(&mut guide, "clef_F4", 200.0), "clef_G2");
    }

    /// The accidentals of notes in the treble clef, given as pitch, accidental, certainty and place.
    fn corrected(key: i32, notes: &[(&str, &str, f32, f32)], signs: &[Sign]) -> Vec<String> {
        let mut symbols = vec![Symbol::new("clef_G2").at("upper")];
        symbols.push(Symbol::new(format!("keySignature_{key}")));
        for &(pitch, lift, lift_certainty, x) in notes {
            let rhythm = if pitch == "|" { "barline" } else { "note_4" };
            let note = Symbol::from_parts([rhythm, pitch, lift, EMPTY, EMPTY, "upper"]);
            symbols.push(Symbol { place: Some((x, 0.0)), lift_certainty, ..note });
        }
        correct_accidentals(&mut symbols, &[signs.to_vec()], UNIT);
        symbols.iter().filter(|s| s.is_note()).map(|s| s.lift.clone()).collect()
    }

    #[test]
    fn a_double_sharp_lasts_until_the_barline() {
        let notes = [("F4", "_", 1.0, 112.0), ("F4", "_", 0.7, 200.0), ("|", "", 1.0, 250.0), ("F4", "#", 1.0, 300.0)];
        let signs = [sign(Kind::Accidental(2), 100.0, 1)];
        assert_eq!(corrected(1, &notes, &signs), ["##", "##", "#"]);
    }

    #[test]
    fn an_unsure_note_follows_the_key() {
        let notes = [("B4", "_", 0.7, 100.0), ("E5", "_", 1.0, 200.0)];
        assert_eq!(corrected(-2, &notes, &[]), ["b", "_"]);
    }

    #[test]
    fn a_sign_goes_to_the_note_at_its_height() {
        let notes = [("C5", "_", 0.6, 112.0), ("B4", "_", 0.6, 114.0)];
        let signs = [sign(Kind::Accidental(1), 100.0, 5)];
        assert_eq!(corrected(0, &notes, &signs), ["#", "_"]);
    }
}
