//! Restores triplets which are printed without their "3". Ported from homr's
//! `triplet_restoration.py`.
//!
//! Many editions print the 3 only on the first triplets of a passage, or not at all. The
//! transformer reads such a triplet as three plain notes, which take too long. In music a voice
//! goes on where its previous note ended, so in every measure where that is not so, three notes in
//! a row with the same plain value become a triplet if that leaves fewer such places.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use crate::symbol::{sort_chord, Length, Symbol};

/// A note or rest: its voice, its length and its index in the list of symbols.
type Note = (String, Length, usize);
type Measure = Vec<Vec<Note>>;
type Indices = BTreeSet<usize>;
/// Three chords in a row, by their places in the measure and their note value, with the indices of
/// their notes and whether they start off the beat.
type Threes = BTreeMap<(Vec<usize>, i64), (Indices, bool)>;

/// Six eighths against a half note only meet it if both threes are triplets, so threes which follow
/// each other directly are also tried together, up to this many.
const MOST_THREES_IN_A_ROW: usize = 4;
/// One or two measures which make more sense with a triplet are usually misread in some other way.
const LEAST_TRIPLETS_ON_A_PAGE: usize = 3;
/// A longer "measure", in whole notes, is music without barlines, or with some that were missed.
const LONGEST_MEASURE: i64 = 2;

/// The value of notes and rests without dots or tuplets.
fn plain_value(symbol: &Symbol) -> Option<i64> {
    let kern = symbol.rhythm.strip_prefix("note_").or(symbol.rhythm.strip_prefix("rest_"))?;
    kern.parse().ok().filter(|k| [4, 8, 16, 32, 64].contains(k))
}

pub fn restore_unmarked_triplets(symbols: &mut [Symbol]) {
    let measures = split_into_measures(symbols);
    let chosen: Vec<Indices> = measures.iter().flat_map(|m| choose_triplets(m, symbols)).collect();
    let value = |indices: &Indices| indices.first().and_then(|&i| plain_value(&symbols[i]));
    let mut shown: HashMap<Option<i64>, usize> = HashMap::new();
    for indices in &chosen {
        *shown.entry(value(indices)).or_default() += 1;
    }
    let triplets: Indices = (chosen.iter())
        .filter(|indices| shown[&value(indices)] >= LEAST_TRIPLETS_ON_A_PAGE)
        .flatten()
        .copied()
        .collect();
    for i in triplets {
        if let Some(value) = plain_value(&symbols[i]) {
            let kind = &symbols[i].rhythm[..4];
            symbols[i].rhythm = format!("{kind}_{}", value * 3 / 2);
        }
    }
}

fn split_into_measures(symbols: &[Symbol]) -> Vec<Measure> {
    let mut chords: Vec<Vec<(usize, Symbol)>> = Vec::new();
    let mut joins = false;
    for (i, symbol) in symbols.iter().enumerate() {
        if symbol.rhythm == "chord" {
            joins = true;
            continue;
        }
        match chords.last_mut() {
            Some(chord) if joins => chord.push((i, symbol.clone())),
            _ => chords.push(vec![(i, symbol.clone())]),
        }
        joins = false;
    }
    let mut measures: Vec<Measure> = vec![Vec::new()];
    for chord in chords {
        let mut sorted: Vec<Symbol> = chord.iter().map(|(_, s)| s.clone()).collect();
        sort_chord(&mut sorted);
        let first = &sorted[0];
        if first.is_barline() {
            measures.push(Vec::new());
        } else if first.is_timed() && !first.is_multirest() {
            let notes = chord.iter().filter(|(_, s)| s.is_timed());
            let notes = notes.map(|(i, s)| (s.position.clone(), s.length(), *i)).collect();
            measures.last_mut().expect("starts with one").push(notes);
        }
    }
    measures
}

/// Times the measure the way the score is laid out later: a chord starts when the earliest note
/// that still sounds ends. Returns the start of every chord with the voice and end of its notes.
fn play<'a>(measure: &'a Measure, triplets: &Indices) -> Vec<(Length, Vec<(&'a str, Length)>)> {
    let mut clock = Length::from(0);
    let mut sounding: Vec<Length> = Vec::new();
    let mut result = Vec::new();
    for chord in measure {
        let notes: Vec<(&str, Length)> = (chord.iter())
            .map(|(voice, length, index)| {
                let is_triplet = triplets.contains(index);
                (voice.as_str(), if is_triplet { length * 2 / 3 } else { *length })
            })
            .filter(|(_, length)| *length > Length::from(0))
            .map(|(voice, length)| (voice, clock + length))
            .collect();
        let start = clock;
        if !notes.is_empty() {
            sounding.extend(notes.iter().map(|(_, end)| *end));
            clock = sounding.iter().copied().filter(|end| *end > clock).min().unwrap_or(clock);
            sounding.retain(|end| *end > clock);
        }
        result.push((start, notes));
    }
    result
}

/// The places where a voice does not go on exactly where its previous note ended, and the voices
/// which end before the measure does, with their total size.
fn count_breaks(measure: &Measure, triplets: &Indices) -> (usize, Length) {
    let mut voice_ends: HashMap<&str, Length> = HashMap::new();
    let mut breaks = 0;
    let mut size = Length::from(0);
    for (start, notes) in play(measure, triplets) {
        let mut ends: HashMap<&str, Length> = HashMap::new();
        for (voice, end) in notes {
            let latest = ends.entry(voice).or_insert(end);
            *latest = end.max(*latest);
        }
        for (voice, end) in ends {
            let previous = voice_ends.insert(voice, end).unwrap_or(start);
            if previous != start {
                breaks += 1;
                size += (start - previous).max(previous - start);
            }
        }
    }
    let last = voice_ends.values().copied().max().unwrap_or_default();
    for end in voice_ends.into_values().filter(|end| *end != last) {
        breaks += 1;
        size += last - end;
    }
    (breaks, size)
}

fn find_single_threes(measure: &Measure, symbols: &[Symbol]) -> Threes {
    let mut found = Threes::new();
    let voices: BTreeSet<&str> = measure.iter().flatten().map(|(voice, ..)| voice.as_str()).collect();
    for voice in voices {
        let chords: Vec<(usize, Vec<usize>)> = (measure.iter().enumerate())
            .map(|(place, chord)| {
                (place, chord.iter().filter(|(v, ..)| v == voice).map(|(.., i)| *i).collect())
            })
            .filter(|(_, notes): &(usize, Vec<usize>)| !notes.is_empty())
            .collect();
        let values: Vec<Option<i64>> = (chords.iter())
            .map(|(_, notes)| {
                let first = plain_value(&symbols[notes[0]]);
                notes.iter().all(|&i| plain_value(&symbols[i]) == first).then_some(first)?
            })
            .collect();
        let mut run_start = 0;
        for (i, value) in values.iter().enumerate() {
            if i > 0 && (value.is_none() || *value != values[i - 1]) {
                run_start = i;
            }
            let Some(value) = value else { continue };
            if i + 3 > values.len() || values[i..i + 3].iter().any(|v| *v != Some(*value)) {
                continue;
            }
            let three = &chords[i..i + 3];
            let notes = || three.iter().flat_map(|(_, notes)| notes.iter().copied());
            if !notes().any(|i| symbols[i].is_note()) {
                continue;
            }
            let places = three.iter().map(|(place, _)| *place).collect();
            let entry = found.entry((places, *value)).or_default();
            entry.0.extend(notes());
            entry.1 |= (i - run_start) % 3 != 0;
        }
    }
    found
}

/// The threes of a measure, and the threes which follow each other directly as one.
fn find_threes(measure: &Measure, symbols: &[Symbol]) -> BTreeMap<Vec<usize>, bool> {
    let single = find_single_threes(measure, symbols);
    let mut threes: BTreeMap<Vec<usize>, bool> = BTreeMap::new();
    let mut in_a_row = single.clone();
    for _ in 0..MOST_THREES_IN_A_ROW {
        for (indices, off_beat) in in_a_row.values() {
            threes.entry(indices.iter().copied().collect()).or_insert(*off_beat);
        }
        in_a_row = add_following_three(&in_a_row, &single, measure, symbols);
    }
    threes
}

fn add_following_three(
    in_a_row: &Threes,
    single: &Threes,
    measure: &Measure,
    symbols: &[Symbol],
) -> Threes {
    let voices_of = |indices: &Indices| -> BTreeSet<&str> {
        indices.iter().map(|&i| symbols[i].position.as_str()).collect()
    };
    let mut longer = Threes::new();
    for ((places, value), (indices, off_beat)) in in_a_row {
        let voices = voices_of(indices);
        let next = (places[places.len() - 1] + 1..measure.len())
            .find(|&place| measure[place].iter().any(|(v, ..)| voices.contains(v.as_str())));
        for ((next_places, next_value), (next_indices, _)) in single {
            if next_value == value
                && Some(next_places[0]) == next
                && indices.is_disjoint(next_indices)
                && voices_of(next_indices) == voices
            {
                let places = places.iter().chain(next_places).copied().collect();
                let indices = indices | next_indices;
                longer.insert((places, *value), (indices, *off_beat));
            }
        }
    }
    longer
}

/// Takes threes as triplets, the most helpful first, as long as each of them helps.
fn choose_triplets(measure: &Measure, symbols: &[Symbol]) -> Vec<Indices> {
    let mut chosen = Vec::new();
    let mut triplets = Indices::new();
    let mut breaks = count_breaks(measure, &triplets);
    let ends = play(measure, &triplets).into_iter().flat_map(|(_, notes)| notes);
    let length = ends.map(|(_, end)| end).max().unwrap_or_default();
    if breaks.0 == 0 || length > Length::from(LONGEST_MEASURE) {
        return chosen;
    }
    let threes = find_threes(measure, symbols);
    loop {
        let best = (threes.iter())
            .filter(|(indices, _)| !indices.iter().any(|i| triplets.contains(i)))
            .map(|(indices, off_beat)| {
                let with: Indices = triplets.iter().chain(indices).copied().collect();
                (count_breaks(measure, &with), *off_beat, indices.clone())
            })
            .min();
        match best {
            Some((better, _, indices)) if better.0 < breaks.0 => {
                breaks = better;
                triplets.extend(&indices);
                chosen.push(indices.into_iter().collect());
            }
            _ => return chosen,
        }
    }
}
