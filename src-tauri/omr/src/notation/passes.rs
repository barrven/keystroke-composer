//! Completes a part once all its symbols are laid out: beams and ties.
//! Ported from homr's `music_xml/passes.py`.

use std::collections::HashMap;

use super::model::{BeamState, Note, Part};

/// The transformer learned slurs and ties as one class, so a tie comes as a slur. It is a tie when
/// it joins a chord to the next chord of its own voice and both notes have the same pitch. A voice
/// can have another number in the next measure, its position tells it then.
pub fn convert_ties(part: &mut Part) {
    #[derive(PartialEq, Eq, Hash)]
    enum Voice {
        Number(usize),
        Position(String),
    }
    let mut previous: HashMap<(usize, Voice), (usize, usize, usize)> = HashMap::new();
    for m in 0..part.measures.len() {
        let mut start = 0;
        while start < part.measures[m].notes.len() {
            let length = part.measures[m].notes[start..]
                .chunk_by(|_, next| next.is_chord)
                .next()
                .map_or(1, <[Note]>::len);
            let first = &part.measures[m].notes[start];
            let staff = first.staff;
            let voices = [Voice::Number(first.voice), Voice::Position(first.position.clone())];
            for voice in voices {
                let Some((pm, ps, pl)) = previous.insert((staff, voice), (m, start, length)) else {
                    continue;
                };
                let mut before = part.measures[pm].notes[ps..ps + pl].to_vec();
                tie(&mut before, &mut part.measures[m].notes[start..start + length]);
                part.measures[pm].notes[ps..ps + pl].clone_from_slice(&before);
            }
            start += length;
        }
    }
}

/// Each slurred note looks for its own pitch in the next chord: the transformer marks the notehead
/// that the curve touches, not the whole chord.
fn tie(before: &mut [Note], after: &mut [Note]) {
    let mut is_tied = false;
    for start in before.iter_mut().filter(|n| n.slur_start && !n.is_rest()) {
        if let Some(stop) = after.iter_mut().find(|n| n.slur_stop && n.pitch == start.pitch) {
            start.slur_start = false;
            stop.slur_stop = false;
            start.tie_start = true;
            stop.tie_stop = true;
            is_tied = true;
        }
    }
    if !is_tied || before.len() < 2 || after.len() < 2 {
        return;
    }
    // A tied chord has a tie on every note that is held.
    for start in before.iter_mut().filter(|n| !n.tie_start && !n.is_rest()) {
        if let Some(stop) = after.iter_mut().find(|n| n.pitch == start.pitch && !n.tie_stop) {
            start.tie_start = true;
            stop.tie_stop = true;
        }
    }
}

/// A chord with its place: the measure and the index of its first note.
struct Event {
    measure: usize,
    note: usize,
    count: usize,
    position: String,
    staff: usize,
    is_grace: bool,
    state: Option<BeamState>,
    beams: usize,
    start: (usize, i64),
    end: (usize, i64),
}

/// Turns the main beam states into complete beams. Groups form by position rather than by voice.
/// Rests don't interrupt a group, and it can cross a barline. A beam which goes on in the other
/// staff joins the open group there. The other beams follow from the note values.
pub fn convert_beams(part: &mut Part) {
    let mut events: Vec<Event> = Vec::new();
    for (m, measure) in part.measures.iter().enumerate() {
        let mut index = 0;
        for chord in measure.chords() {
            let first = &chord[0];
            if !first.position.is_empty() && !first.is_rest() {
                events.push(Event {
                    measure: m,
                    note: index,
                    count: chord.len(),
                    position: first.position.clone(),
                    staff: first.staff,
                    is_grace: first.is_grace,
                    state: chord.iter().find_map(|n| n.beam_state),
                    beams: first.kern.map_or(0, |k| (k.max(1).ilog2() as usize).saturating_sub(2)),
                    start: (m, first.start),
                    end: (m, first.end()),
                });
            }
            index += chord.len();
        }
    }
    events.sort_by_key(|e| e.start);

    let mut open: Vec<Vec<Event>> = Vec::new();
    let mut groups: Vec<Vec<Event>> = Vec::new();
    for event in events {
        let own = open.iter().position(|g| g[0].position == event.position && g[0].is_grace == event.is_grace);
        let is_beamed = event.state.is_some() && event.beams > 0;
        if !is_beamed || event.state == Some(BeamState::Begin) {
            groups.extend(own.map(|own| open.remove(own)));
        }
        if !is_beamed {
            continue;
        }
        let ends = event.state == Some(BeamState::End);
        let target = match own {
            Some(own) if event.state != Some(BeamState::Begin) => Some(own),
            None if event.state != Some(BeamState::Begin) => other_staff_group(&open, &event),
            _ => None,
        };
        let target = target.unwrap_or_else(|| {
            open.push(Vec::new());
            open.len() - 1
        });
        open[target].push(event);
        if ends {
            groups.push(open.remove(target));
        }
    }
    groups.extend(open);
    groups.retain(|group| group.len() > 1);
    for (number, group) in groups.iter().enumerate() {
        for (i, event) in group.iter().enumerate() {
            let notes = &mut part.measures[event.measure].notes[event.note..][..event.count];
            notes.iter_mut().for_each(|note| note.beam_group = Some(number));
            notes[0].beams = (1..=event.beams)
                .map(|level| {
                    let before = i > 0 && group[i - 1].beams >= level;
                    let after = group.get(i + 1).is_some_and(|next| next.beams >= level);
                    match (before, after) {
                        (true, true) => "continue",
                        (true, false) => "end",
                        (false, true) => "begin",
                        (false, false) if i == 0 => "forward hook",
                        (false, false) => "backward hook",
                    }
                })
                .collect();
        }
    }
}

/// The open group on the other staff that the event can go on with, if there is just one.
fn other_staff_group(open: &[Vec<Event>], event: &Event) -> Option<usize> {
    let mut candidates = open.iter().enumerate().filter(|(_, group)| {
        group[0].is_grace == event.is_grace
            && group[0].staff != event.staff
            && group.last().is_some_and(|last| last.end <= event.start)
    });
    let first = candidates.next()?.0;
    candidates.next().is_none().then_some(first)
}

/// A part with nothing in its first measure gets a rest for a whole measure there. If another part
/// has a shorter first measure, it is a pickup and the rest has to be as short.
pub fn shorten_rests_in_pickup(parts: &mut [Part]) {
    let played = parts.iter().filter_map(|p| {
        let first = p.measures.first()?;
        let has_notes = first.notes.iter().any(|n| !n.is_rest());
        has_notes.then(|| crate::symbol::Length::new(first.end(), p.divisions))
    });
    let Some(pickup) = played.max() else {
        return;
    };
    for part in parts {
        let Some(measure) = part.measures.first_mut() else {
            continue;
        };
        let duration = (pickup * part.divisions).to_integer().max(1);
        if measure.notes.is_empty() {
            for staff in 1..=1 + part.has_two_staves as usize {
                measure.notes.push(Note {
                    staff,
                    voice: super::voices::voice_number(staff, 0),
                    is_measure_rest: true,
                    duration,
                    ..Note::default()
                });
            }
        } else if measure.notes.iter().all(|n| n.is_measure_rest) && measure.end() > duration {
            measure.notes.iter_mut().for_each(|n| n.duration = duration);
        }
    }
}
