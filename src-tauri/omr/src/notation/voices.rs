//! Which chords make up a voice, and hidden rests where a voice has nothing printed.
//! Ported from homr's `music_xml/voices.py`.

use std::collections::BTreeMap;

use super::model::{Measure, Note, Part};
use crate::symbol::Length;

const VOICES_PER_STAFF: usize = 4;

/// Voice numbers are for the whole part: staff 1 has voices 1 to 4, staff 2 voices 5 to 8.
pub fn voice_number(staff: usize, layer: usize) -> usize {
    (staff - 1) * VOICES_PER_STAFF + layer + 1
}

fn first_voice(staff: usize) -> usize {
    voice_number(staff, 0)
}

/// The first voice of a staff takes the first position of the transformer (`upper`), the second
/// voice the second one (`upper2`). Chords that overlap in a position go to another voice. The
/// chords of a beam stay together, also across staves.
pub fn assign_voices(part: &mut Part) {
    for measure in part.measures.iter_mut().filter(|m| !m.is_filler) {
        let numbers = Assignment::new(measure).assign();
        for (chord, voice) in measure.chords_mut().zip(numbers) {
            chord.iter_mut().for_each(|note| note.voice = voice);
        }
    }
}

type Span = (i64, i64);

/// Chords which have to be in one voice: a single one, or those of a beam.
struct Unit {
    /// Indices of the chords in the measure.
    chords: Vec<usize>,
    spans: Vec<Span>,
    is_cross_staff: bool,
    staff: usize,
    preferred: usize,
}

impl Unit {
    fn new(mut chords: Vec<usize>, all: &[Note]) -> Self {
        chords.sort_by_key(|&c| all[c].start);
        let on = |staff| chords.iter().filter(|&&c| all[c].staff == staff).count();
        let (upper, lower) = (on(1), on(2));
        // On a tie it is the lower staff, so that a passage of such beams keeps one voice.
        let staff = if lower >= upper { 2 } else { 1 };
        let is_second = (chords.iter().map(|&c| &all[c]).find(|n| n.staff == staff))
            .is_some_and(Note::is_second_voice);
        Unit {
            spans: chords.iter().map(|&c| (all[c].start, all[c].end())).collect(),
            is_cross_staff: upper > 0 && lower > 0,
            staff,
            preferred: voice_number(staff, is_second as usize),
            chords,
        }
    }

    fn start(&self) -> i64 {
        self.spans[0].0
    }

    fn end(&self) -> i64 {
        self.spans.iter().map(|s| s.1).max().unwrap_or(0)
    }

    fn fits(&self, others: &[Unit]) -> bool {
        let mut taken = others.iter().flat_map(|u| &u.spans);
        !taken.any(|b| self.spans.iter().any(|a| a.0 < b.1 && b.0 < a.1))
    }
}

struct Assignment {
    end: i64,
    /// The first note of each chord.
    chords: Vec<Note>,
    units: Vec<Unit>,
    voices: BTreeMap<usize, Vec<Unit>>,
}

impl Assignment {
    fn new(measure: &Measure) -> Self {
        let chords: Vec<Note> = measure.chords().map(|chord| chord[0].clone()).collect();
        let mut units: Vec<Unit> = Vec::new();
        let mut beams: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, chord) in chords.iter().enumerate().filter(|(_, chord)| !chord.is_grace) {
            match chord.beam_group {
                Some(group) => beams.entry(group).or_default().push(i),
                None => units.push(Unit::new(vec![i], &chords)),
            }
        }
        units.extend(beams.into_values().map(|beam| Unit::new(beam, &chords)));
        Assignment {
            end: measure.end(),
            units,
            voices: BTreeMap::new(),
            chords,
        }
    }

    fn assign(mut self) -> Vec<usize> {
        let mut units = std::mem::take(&mut self.units);
        units.sort_by_key(|u| (u.is_cross_staff, u.start(), u.end()));
        let mut overlapping = Vec::new();
        for unit in units {
            if !unit.is_cross_staff && unit.fits(self.voice(unit.preferred)) {
                self.voices.entry(unit.preferred).or_default().push(unit);
            } else {
                overlapping.push(unit);
            }
        }
        for unit in overlapping {
            let voice = self.free_voice(&unit);
            self.voices.entry(voice).or_default().push(unit);
        }
        self.join_first_voices();
        self.join_across_staves();
        self.put_complete_voice_first();
        let mut numbers = vec![1; self.chords.len()];
        for (&voice, units) in &self.voices {
            for &chord in units.iter().flat_map(|u| &u.chords) {
                numbers[chord] = voice;
            }
        }
        self.assign_graces(&mut numbers);
        numbers
    }

    fn voice(&self, number: usize) -> &[Unit] {
        self.voices.get(&number).map_or(&[], Vec::as_slice)
    }

    fn free_voice(&self, unit: &Unit) -> usize {
        let first = first_voice(unit.staff);
        let other_staff = (unit.is_cross_staff && !unit.fits(self.voice(first)))
            .then(|| first_voice(3 - unit.staff));
        let mut candidates = (other_staff.into_iter())
            .chain([unit.preferred])
            .chain(first..first + VOICES_PER_STAFF);
        // More voices than there are numbers overlap in the preferred one.
        candidates.find(|&v| unit.fits(self.voice(v))).unwrap_or(unit.preferred)
    }

    /// If the first voices of both staves alternate without a gap, they are one.
    fn join_first_voices(&mut self) {
        let (upper, lower) = (first_voice(1), first_voice(2));
        if self.voice(upper).is_empty() || self.voice(lower).is_empty() {
            return;
        }
        let mut spans = self.spans(upper);
        spans.extend(self.spans(lower));
        if !gaps(spans, self.end).is_empty()
            || !self.voice(upper).iter().all(|unit| unit.fits(self.voice(lower)))
        {
            return;
        }
        // The staff which has another voice can spare it, otherwise most chords decide.
        let weight = |voice| (self.voice(voice + 1).is_empty(), self.spans(voice).len());
        let (target, source) =
            if weight(upper) >= weight(lower) { (upper, lower) } else { (lower, upper) };
        let moved = self.voices.remove(&source).unwrap_or_default();
        self.voices.entry(target).or_default().extend(moved);
    }

    /// A first voice that pauses without a rest while chords on the other staff fill exactly that
    /// time moved to the other staff.
    fn join_across_staves(&mut self) {
        for (staff, other) in [(1, 2), (2, 1)] {
            let voice = first_voice(staff);
            for donor in first_voice(other) + 1..first_voice(other) + VOICES_PER_STAFF {
                let mut units = self.voices.remove(&donor).unwrap_or_default();
                units.sort_by_key(Unit::start);
                let mut runs: Vec<Vec<Unit>> = Vec::new();
                for unit in units {
                    match runs.last_mut() {
                        Some(run) if run.iter().map(Unit::end).max() >= Some(unit.start()) => {
                            run.push(unit)
                        }
                        _ => runs.push(vec![unit]),
                    }
                }
                for run in runs {
                    let target = if self.fills_gap(&run, voice) { voice } else { donor };
                    self.voices.entry(target).or_default().extend(run);
                }
            }
        }
    }

    fn fills_gap(&self, run: &[Unit], voice: usize) -> bool {
        let units = self.voice(voice);
        if units.is_empty() || !run.iter().all(|unit| unit.fits(units)) {
            return false;
        }
        let start = run[0].start();
        let end = run.iter().map(Unit::end).max().unwrap_or(0);
        let spans = self.spans(voice);
        (start == 0 || spans.iter().any(|s| s.1 == start))
            && (end == self.end || spans.iter().any(|s| s.0 == end))
    }

    /// Readers expect that the first voice of a staff has no gaps.
    fn put_complete_voice_first(&mut self) {
        for first in [first_voice(1), first_voice(2)] {
            let second = first + 1;
            if self.voice(second).is_empty() {
                continue;
            }
            let is_complete = |voice| gaps(self.spans(voice), self.end).is_empty();
            if self.voice(first).is_empty() || (!is_complete(first) && is_complete(second)) {
                let a = self.voices.remove(&first).unwrap_or_default();
                let b = self.voices.insert(second, a).unwrap_or_default();
                self.voices.insert(first, b);
            }
        }
    }

    fn spans(&self, voice: usize) -> Vec<Span> {
        self.voice(voice).iter().flat_map(|u| u.spans.iter().copied()).collect()
    }

    /// Grace notes go to the voice of the chord they belong to. The last one of a beam stands next
    /// to this chord, the first ones can be on the other staff.
    fn assign_graces(&self, numbers: &mut [usize]) {
        let mut beams: BTreeMap<usize, usize> = BTreeMap::new();
        for (i, grace) in self.chords.iter().enumerate().rev().filter(|(_, c)| c.is_grace) {
            // The nearest chord, if possible in the same position.
            let nearest = (self.chords.iter().enumerate())
                .filter(|(_, chord)| !chord.is_grace)
                .map(|(j, chord)| {
                    (
                        chord.start != grace.start,
                        chord.position != grace.position,
                        chord.staff != grace.staff,
                        (chord.end() - grace.start).abs(),
                        numbers[j],
                    )
                })
                .min();
            let own = voice_number(grace.staff, grace.is_second_voice() as usize);
            let voice = nearest.map_or(own, |n| n.4);
            numbers[i] = match grace.beam_group {
                Some(group) => *beams.entry(group).or_insert(voice),
                None => voice,
            };
        }
    }
}

/// The times up to `end` that the spans leave free.
fn gaps(mut spans: Vec<Span>, end: i64) -> Vec<Span> {
    spans.sort();
    let mut start = 0;
    let mut result = Vec::new();
    for (span_start, span_end) in spans.into_iter().chain([(end, end)]) {
        if span_start > start {
            result.push((start, span_start));
        }
        start = start.max(span_end);
    }
    result
}

/// Hidden rests where a voice has nothing printed, for example for a rest that it shares with
/// another voice. A plain gap would leave the note values open, and the tuplet they are in.
pub fn fill_gaps(part: &mut Part) {
    let whole = 4 * part.divisions;
    for measure in &mut part.measures {
        let mut voices: BTreeMap<usize, Vec<Note>> = BTreeMap::new();
        for chord in measure.chords().filter(|chord| !chord[0].is_grace) {
            voices.entry(chord[0].voice).or_default().push(chord[0].clone());
        }
        let end = measure.end();
        for (voice, notes) in voices {
            let on_lower = notes.iter().filter(|n| n.staff == 2).count();
            let staff = if 2 * on_lower > notes.len() { 2 } else { 1 };
            for gap in gaps(notes.iter().map(|n| (n.start, n.end())).collect(), end) {
                let before = notes.iter().find(|n| n.end() == gap.0);
                let after = notes.iter().find(|n| n.start == gap.1);
                for rest in rests(gap, whole, before, after).unwrap_or_default() {
                    measure.notes.push(Note { staff, voice, is_hidden: true, ..rest });
                }
            }
        }
    }
}

/// The rests which fill a gap, `None` if no note values fit.
fn rests(
    (start, end): Span,
    whole: i64,
    before: Option<&Note>,
    after: Option<&Note>,
) -> Option<Vec<Note>> {
    // The part of the gap which is outside of tuplets.
    let (mut first, mut last) = (start, end);
    let on_beat = |time: i64| (Length::new(time, whole).denom() & (Length::new(time, whole).denom() - 1)) == 0;
    // An eighth triplet takes a quarter.
    let tuplet_length = |note: &Note| match (note.tuplet, note.kern) {
        (Some((_, normal)), Some(kern)) => (whole * normal / kern).max(1),
        _ => whole,
    };
    let mut tail = Vec::new();
    if let Some(after) = after.filter(|_| !on_beat(end)) {
        last = start.max(end - end % tuplet_length(after));
        tail = split((last, end), whole, after.tuplet)?;
    }
    let mut result = Vec::new();
    if let Some(before) = before.filter(|_| !on_beat(first) && first < last) {
        let length = tuplet_length(before);
        first = last.min(first + (-first).rem_euclid(length));
        result = split((start, first), whole, before.tuplet)?;
    }
    result.extend(split((first, last), whole, None)?);
    result.extend(tail);
    Some(result)
}

/// The longest note values on their beats which fill the time.
fn split((mut start, end): Span, whole: i64, tuplet: Option<(i64, i64)>) -> Option<Vec<Note>> {
    let (actual, normal) = tuplet.unwrap_or((1, 1));
    let origin = if tuplet.is_some() { start } else { 0 };
    let mut result = Vec::new();
    while start < end {
        let (kern, duration) = [1, 2, 4, 8, 16, 32, 64, 128].into_iter().find_map(|kern| {
            let length = Length::new(whole * normal, kern * actual);
            let duration = length.to_integer();
            let fits = length.is_integer() && start + duration <= end && (start - origin) % duration == 0;
            fits.then_some((kern, duration))
        })?;
        result.push(Note { start, duration, kern: Some(kern), tuplet, ..Note::default() });
        start += duration;
    }
    Some(result)
}
