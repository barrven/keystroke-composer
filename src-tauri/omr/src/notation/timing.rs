//! The symbols of a part as groups that start together, each with its start in the measure.
//! Ported from homr's `music_xml/tokens.py`.

use std::collections::HashMap;

use super::median;
use crate::symbol::{group_into_chords, sort_chord, Length, Symbol, TremoloSide};

#[derive(Clone, Debug)]
pub struct Group {
    pub symbols: Vec<Symbol>,
    /// From the start of the measure.
    pub start: Length,
}

fn zero() -> Length {
    Length::from(0)
}

impl Group {
    fn new(symbols: Vec<Symbol>) -> Self {
        Group { symbols, start: zero() }
    }

    pub fn rhythm(&self) -> &str {
        &self.symbols[0].rhythm
    }

    pub fn is_barline(&self) -> bool {
        self.symbols[0].is_barline()
    }

    pub fn is_multirest(&self) -> bool {
        self.symbols.len() == 1 && self.symbols[0].is_multirest()
    }

    pub fn is_notes(&self) -> bool {
        self.symbols[0].is_timed() && !self.is_multirest()
    }

    /// Notes and rests that take time, which grace notes don't.
    fn timed(&self) -> impl Iterator<Item = (&Symbol, Length)> {
        let is_notes = self.is_notes();
        let timed = self.symbols.iter().filter(move |s| is_notes && s.is_timed());
        timed.map(|s| (s, s.length())).filter(|(_, length)| *length > zero())
    }

    /// The symbols of each position (voice). Those with nothing but rests go first.
    pub fn by_position(&self) -> Vec<Vec<Symbol>> {
        let mut result: Vec<Vec<Symbol>> = Vec::new();
        for symbol in &self.symbols {
            match result.iter_mut().find(|p| p[0].position == symbol.position) {
                Some(position) => position.push(symbol.clone()),
                None => result.push(vec![symbol.clone()]),
            }
        }
        result.sort_by_key(|symbols| symbols.iter().any(Symbol::is_note));
        result
    }
}

pub fn groups_of(voice: &[Symbol]) -> Vec<Group> {
    let mut chords = group_into_chords(voice);
    chords.iter_mut().for_each(|chord| sort_chord(chord));
    let mut groups = split_mixed_groups(chords);
    set_start_times(&mut groups, &[]);
    shorten_measures(&mut groups);
    groups
}

fn end_of(groups: &[Group]) -> Length {
    let ends = groups.iter().flat_map(|g| g.timed().map(|(_, length)| g.start + length));
    ends.max().unwrap_or_default()
}

/// What the symbols don't tell shows in measures which are longer than expected.
fn shorten_measures(groups: &mut [Group]) {
    let measures = || groups.split_inclusive(Group::is_barline).map(end_of);
    let Some(mut expected) = median(measures().filter(|end| *end > zero()).collect()) else {
        return;
    };
    for measure in groups.split_inclusive_mut(Group::is_barline) {
        for group in measure.iter() {
            if let Some(time) = group.rhythm().strip_prefix("timeSignature") {
                if let Some((Ok(beats), Ok(beat_type))) =
                    time.split_once('/').map(|(a, b)| (a.parse::<i64>(), b.parse::<i64>()))
                {
                    expected = Length::new(beats, beat_type);
                }
            }
        }
        if end_of(measure) > expected {
            find_tremolo_pairs(measure, expected);
        }
        if end_of(measure) > expected {
            find_overlaps(measure, expected);
        }
    }
}

/// The symbols don't tell a tremolo between two notes from two single ones. Both notes are
/// written with the length of the pair, so a measure with such pairs is too long.
fn find_tremolo_pairs(measure: &mut [Group], expected: Length) {
    let has_tremolo = |s: &Symbol| s.articulation.contains("tremolo");
    if !measure.iter().flat_map(|g| &g.symbols).any(has_tremolo) {
        return;
    }
    let end = end_of(measure);
    let written = measure.to_vec();
    for is_lower in [false, true] {
        let mut first: Option<(usize, String)> = None;
        for i in 0..measure.len() {
            let mut notes = measure[i].timed().map(|(s, _)| s).filter(|s| s.is_lower() == is_lower);
            let Some(some_note) = notes.next() else {
                continue;
            };
            let tremolo = std::iter::once(some_note).chain(notes).find(|s| has_tremolo(s));
            first = match (tremolo.map(|s| s.rhythm.clone()), first) {
                (None, _) => None,
                (Some(rhythm), Some((start, other))) if rhythm == other => {
                    for (index, side) in [(start, TremoloSide::Start), (i, TremoloSide::Stop)] {
                        for symbol in &mut measure[index].symbols {
                            if symbol.rhythm == rhythm && symbol.is_lower() == is_lower {
                                symbol.tremolo = Some(side);
                            }
                        }
                    }
                    None
                }
                (Some(rhythm), _) => Some((i, rhythm)),
            };
        }
    }
    set_start_times(measure, &[]);
    let error = end_of(measure) - expected;
    if error.max(-error) >= end - expected {
        measure.clone_from_slice(&written);
    }
}

/// Symbols say which notes start together, not when. A group starts when the earliest note that
/// still sounds ends, but not before the earlier notes of its own positions have ended. The groups
/// in `overlapping` don't wait for their positions.
fn set_start_times(groups: &mut [Group], overlapping: &[usize]) {
    let mut time = zero();
    let mut sounding: Vec<Length> = Vec::new();
    let mut free: HashMap<String, Length> = HashMap::new();
    for (index, group) in groups.iter_mut().enumerate() {
        if group.is_barline() {
            group.start = time;
            time = zero();
            sounding.clear();
            free.clear();
            continue;
        }
        let mut timed: Vec<(String, Length)> =
            group.timed().map(|(s, length)| (s.position.clone(), length)).collect();
        if !overlapping.contains(&index) {
            let ends = timed.iter().filter_map(|(position, _)| free.get(position));
            time = ends.copied().fold(time, Length::max);
        }
        group.start = time;
        if timed.is_empty() {
            sounding.retain(|end| *end > time);
            continue;
        }
        // A position can hold notes of different lengths, the shortest one frees it.
        timed.sort_by_key(|(_, length)| std::cmp::Reverse(*length));
        for (position, length) in timed {
            sounding.push(time + length);
            free.insert(position, time + length);
        }
        sounding.retain(|end| *end > time);
        time = sounding.iter().copied().min().unwrap_or(time);
        sounding.retain(|end| *end > time);
    }
}

const MOST_OVERLAPS: usize = 3;
const MOST_COMBINATIONS: usize = 500;

/// A position can hold two voices, for example if a staff has three. If a measure is too long,
/// looks for the groups which started while an earlier note of their position still sounded, so
/// that the measure gets its expected length.
fn find_overlaps(measure: &mut [Group], expected: Length) {
    let candidates: Vec<usize> =
        (0..measure.len()).filter(|&i| measure[i].timed().next().is_some()).collect();
    for count in 1..=MOST_OVERLAPS.min(candidates.len()) {
        let combinations = (0..count).fold(1, |n, i| n * (candidates.len() - i) / (i + 1));
        if combinations > MOST_COMBINATIONS {
            break;
        }
        let mut chosen: Vec<usize> = (0..count).collect();
        loop {
            let overlapping: Vec<usize> = chosen.iter().map(|&i| candidates[i]).collect();
            set_start_times(measure, &overlapping);
            if end_of(measure) == expected {
                return;
            }
            // The next combination in lexical order.
            let room = |i: usize| candidates.len() - count + i;
            let Some(last) = (0..count).rev().find(|&i| chosen[i] < room(i)) else {
                break;
            };
            chosen[last] += 1;
            for i in last + 1..count {
                chosen[i] = chosen[i - 1] + 1;
            }
        }
    }
    set_start_times(measure, &[]);
}

/// The transformer sometimes joins a clef, key, time signature or barline to a chord of notes, for
/// example a clef change in one staff on the beat where the other staff plays. Clefs, keys and time
/// signatures go before the notes, in the order they have at the start of a line, barlines after.
fn split_mixed_group(symbols: Vec<Symbol>) -> Vec<Vec<Symbol>> {
    let timed = symbols.iter().filter(|s| s.is_timed()).count();
    if timed == 0 || timed == symbols.len() {
        return vec![symbols];
    }
    let (notes, others): (Vec<_>, Vec<_>) = symbols.into_iter().partition(Symbol::is_timed);
    let (after, others): (Vec<_>, Vec<_>) = others.into_iter().partition(Symbol::is_barline);
    let mut before: Vec<(String, Vec<Symbol>)> = Vec::new();
    for symbol in others {
        let kind = symbol.rhythm.split(['_', '/']).next().unwrap_or_default().to_string();
        match before.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, group)) => group.push(symbol),
            None => before.push((kind, vec![symbol])),
        }
    }
    const ORDER: [&str; 3] = ["clef", "keySignature", "timeSignature"];
    before.sort_by_key(|(kind, _)| ORDER.iter().position(|k| k == kind).unwrap_or(ORDER.len()));
    let mut result: Vec<Vec<Symbol>> = before.into_iter().map(|(_, group)| group).collect();
    result.push(notes);
    result.extend(after.into_iter().map(|s| vec![s]));
    result
}

fn split_mixed_groups(chords: Vec<Vec<Symbol>>) -> Vec<Group> {
    let mut result: Vec<Group> = Vec::new();
    let mut split_barline = false;
    for chord in chords {
        let parts = split_mixed_group(chord);
        let is_split = parts.len() > 1;
        if split_barline && !is_split && parts[0][0].is_barline() {
            // The barline split off the previous chord and this one are the same. Keep one,
            // preferring a repeat or double barline over a plain one.
            let last = result.last().map(Group::rhythm);
            if parts[0][0].rhythm == "barline" && last != Some("barline") {
                split_barline = false;
                continue;
            }
            result.pop();
        }
        result.extend(parts.into_iter().map(Group::new));
        split_barline = is_split && result.last().is_some_and(Group::is_barline);
    }
    result
}

/// How long the measures are.
pub struct MeasureLengths {
    /// Units per whole note, in which every length is a whole number.
    pub division: i64,
    /// Before the first time signature.
    pub leading: Length,
    /// After each time signature.
    pub after_time: Vec<Length>,
}

/// Estimates the length of the measures between two time signatures from their notes.
pub fn measure_lengths(groups: &[Group]) -> MeasureLengths {
    let lengths = groups.iter().flat_map(|g| g.timed().map(|(_, length)| *length.denom()));
    let division = lengths.fold(4, lcm);
    let mut segments: Vec<Vec<Length>> = vec![Vec::new()];
    let mut leading: Vec<Length> = Vec::new();
    let mut has_time = false;
    let mut end = zero();
    let finish = |segments: &mut Vec<Vec<Length>>, end: &mut Length| {
        let end = std::mem::take(end);
        if end > zero() {
            segments.last_mut().expect("starts with one").push(end);
        }
    };
    for group in groups {
        if group.rhythm().starts_with("timeSignature") {
            finish(&mut segments, &mut end);
            if has_time {
                segments.push(Vec::new());
            } else {
                leading.clone_from(&segments[0]);
            }
            has_time = true;
        } else if group.is_barline() {
            finish(&mut segments, &mut end);
        } else {
            end = group.timed().map(|(_, length)| group.start + length).fold(end, Length::max);
        }
    }
    finish(&mut segments, &mut end);
    let all: Vec<Length> = segments.iter().flatten().copied().collect();
    // A time signature without measures after it, such as a courtesy one at the end of a system,
    // belongs to the measures of the next one.
    let mut following = median(all).unwrap_or(Length::from(1));
    let mut after_time: Vec<Length> = Vec::new();
    for segment in segments.into_iter().rev() {
        following = median(segment).unwrap_or(following);
        after_time.push(following);
    }
    after_time.reverse();
    MeasureLengths {
        division,
        leading: median(leading).unwrap_or(after_time[0]),
        after_time,
    }
}

fn lcm(a: i64, b: i64) -> i64 {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    a / x * b
}

/// Beats and beat type of a time signature such as `timeSignature3/4`. Without the beats, as in
/// `timeSignature/4`, they come from the length of the measures. If that is no whole number of
/// beats, the beat type gets smaller, so that the measures still fit.
pub fn time_signature_of(rhythm: &str, measure: Length) -> (i64, i64) {
    let text = rhythm.trim_start_matches("timeSignature");
    let (beats, beat_type) = text.split_once('/').unwrap_or(("", text));
    let beat_type: i64 = beat_type.parse().unwrap_or(4);
    if let Ok(beats) = beats.parse() {
        return (beats, beat_type);
    }
    for candidate in [beat_type, 2 * beat_type, 4 * beat_type] {
        let beats = measure * candidate;
        if beats.is_integer() && candidate <= 16 {
            return (beats.to_integer().max(1), candidate);
        }
    }
    ((measure * beat_type).round().to_integer().max(1), beat_type)
}
