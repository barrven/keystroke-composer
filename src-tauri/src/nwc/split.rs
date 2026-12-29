//! Chords with two rhythms, and rests written together with notes.
//!
//! NoteWorthy keeps both in one item, and the next one starts when the shorter part is over. Here
//! the shorter part stays in its staff, and the longer one is held in another voice, which leaves
//! the rest of the time to the first.

use std::collections::HashMap;

use crate::beaming::item_ticks;
use crate::model::{Accidental, NoteEvent, Staff, StaffItem};
use crate::selection::rests;
use crate::voices::{advance, shared_signs, BarPlace};

/// The longer part of an item, and where it starts.
#[derive(Debug, Clone)]
pub(super) struct Held {
    pub place: BarPlace,
    pub item: StaffItem,
}

impl Held {
    fn end(&self) -> u32 {
        self.place.1 + item_ticks(&self.item)
    }
}

#[derive(Debug, Default, PartialEq)]
pub(super) struct Shortened {
    pub chords: usize,
    pub rests: usize,
    /// Slurs from a held note that lead into the first voice.
    pub slurs: usize,
}

/// Takes the held items into at most `room` voices of their own, which are returned. The others go
/// back to `staff`, as short as what they started with.
pub(super) fn split(staff: &mut Staff, held: Vec<Held>, room: usize) -> (Vec<Vec<StaffItem>>, Shortened) {
    let mut lost = Shortened::default();
    if held.is_empty() {
        return (Vec::new(), lost);
    }
    let bars = bar_lengths(&staff.items);
    let mut lanes: Vec<Vec<Held>> = Vec::new();
    for held in held {
        let free = |lane: &Vec<Held>| {
            lane.last().is_none_or(|l| l.place.0 != held.place.0 || l.end() <= held.place.1)
        };
        let fits = bars.get(held.place.0).is_some_and(|&length| held.end() <= length);
        match lanes.iter().position(free) {
            Some(lane) if fits => lanes[lane].push(held),
            None if fits && lanes.len() < room => lanes.push(vec![held]),
            _ => put_back(&mut staff.items, held, &mut lost),
        }
    }
    for lane in &mut lanes {
        // A voice without notes in a bar doesn't show its rests there.
        let with_notes: Vec<usize> =
            lane.iter().filter(|h| !h.item.notes().is_empty()).map(|h| h.place.0).collect();
        lane.retain(|h| {
            let shown = with_notes.contains(&h.place.0);
            lost.rests += usize::from(!shown);
            shown
        });
        for i in 0..lane.len() {
            let goes_on = lane.get(i + 1).is_some_and(|next| {
                (next.place == (lane[i].place.0, lane[i].end())
                    || next.place == (lane[i].place.0 + 1, 0) && bars[lane[i].place.0] == lane[i].end())
                    && !next.item.notes().is_empty()
            });
            if !goes_on && lane[i].item.notes().iter().any(|n| n.slur) {
                notes_mut(&mut lane[i].item).iter_mut().for_each(|n| n.slur = false);
                lost.slurs += 1;
            }
        }
    }
    lanes.retain(|lane| !lane.is_empty());
    keep_pitches(&mut staff.items, &mut lanes);
    let voices = lanes.into_iter().map(|lane| voice_of(&staff.items, &bars, lane)).collect();
    (voices, lost)
}

fn notes_mut(item: &mut StaffItem) -> &mut [NoteEvent] {
    match item {
        StaffItem::Note(note) => std::slice::from_mut(note),
        StaffItem::Chord(notes) => notes,
        _ => &mut [],
    }
}

fn bar_lengths(items: &[StaffItem]) -> Vec<u32> {
    let bars = items.split(|i| matches!(i, StaffItem::Barline(_)));
    bars.map(|bar| bar.iter().map(item_ticks).sum()).collect()
}

/// Makes one chord again of both parts, as short as the one in the staff.
fn put_back(items: &mut [StaffItem], held: Held, lost: &mut Shortened) {
    let mut place = (0, 0);
    let target = items.iter_mut().find(|item| {
        let here = place == held.place && item_ticks(item) > 0;
        advance(&mut place, item);
        here
    });
    let Some(target) = target else {
        return;
    };
    let mut notes = held.item.notes().to_vec();
    match target {
        StaffItem::Rest(duration) if !notes.is_empty() => {
            lost.rests += 1;
            notes.iter_mut().for_each(|n| n.duration = *duration);
        }
        _ if notes.is_empty() => {
            lost.rests += 1;
            return;
        }
        _ => {
            lost.chords += 1;
            let first = target.notes()[0].clone();
            for note in &mut notes {
                (note.duration, note.beam, note.stem) = (first.duration, first.beam, first.stem);
            }
            notes.extend(target.notes().iter().cloned());
        }
    }
    *target = chord(notes);
}

/// A note or chord of these, lowest first and without doubles.
pub(super) fn chord(mut notes: Vec<NoteEvent>) -> StaffItem {
    notes.sort_by_key(|note| note.pos);
    notes.dedup_by(|a, b| {
        let same = a.pos == b.pos;
        if same {
            b.tie |= a.tie;
            b.accidental = b.accidental.or(a.accidental);
            b.lyrics.append(&mut a.lyrics);
        }
        same
    });
    match notes.len() {
        1 => StaffItem::Note(notes.remove(0)),
        _ => StaffItem::Chord(notes),
    }
}

/// An accidental holds for the whole staff in the file, but only for its own voice here. Writes it
/// again where a note would change its pitch otherwise.
fn keep_pitches(items: &mut [StaffItem], lanes: &mut [Vec<Held>]) {
    #[derive(Default)]
    struct Voice {
        bar: HashMap<i32, Accidental>,
        /// Notes tied to the next one, with the accidental they have
        tied: HashMap<i32, Option<Accidental>>,
        ends: u32,
    }
    let mut staff: HashMap<i32, Accidental> = HashMap::new();
    let mut voices: Vec<Voice> = (0..=lanes.len()).map(|_| Voice::default()).collect();
    let mut place = (0, 0);
    let mut elapsed = 0;
    for item in items {
        if matches!(item, StaffItem::Barline(_)) {
            staff.clear();
            voices.iter_mut().for_each(|v| v.bar.clear());
        }
        let ticks = item_ticks(item);
        if !item.notes().is_empty() || ticks > 0 {
            let mut parts = vec![(0, &mut *item)];
            for (n, lane) in lanes.iter_mut().enumerate().filter(|_| ticks > 0) {
                let here = lane.iter_mut().find(|h| h.place == place);
                parts.extend(here.map(|h| (n + 1, &mut h.item)));
            }
            for (_, part) in &parts {
                staff.extend(part.notes().iter().filter_map(|n| Some((n.pos, n.accidental?))));
            }
            // What is tied into this moment, by any voice
            let arriving: HashMap<i32, (usize, Option<Accidental>)> = voices
                .iter()
                .enumerate()
                .filter(|(_, v)| v.ends == elapsed)
                .flat_map(|(n, v)| v.tied.iter().map(move |(&pos, &sign)| (pos, (n, sign))))
                .collect();
            for (n, part) in parts {
                let length = item_ticks(part);
                let mut tied = HashMap::new();
                for note in notes_mut(part) {
                    let into = arriving.get(&note.pos).filter(|_| note.accidental.is_none() && !note.grace);
                    let sign = match into {
                        Some((from, sign)) if *from == n => *sign,
                        Some((_, sign)) => {
                            if voices[n].bar.get(&note.pos) != sign.as_ref() {
                                note.accidental = *sign;
                            }
                            *sign
                        }
                        None => {
                            let wanted = staff.get(&note.pos).copied();
                            if note.accidental.is_none() && voices[n].bar.get(&note.pos).copied() != wanted {
                                note.accidental = wanted;
                            }
                            wanted
                        }
                    };
                    if let Some(written) = note.accidental {
                        voices[n].bar.insert(note.pos, written);
                    }
                    if note.tie {
                        tied.insert(note.pos, sign);
                    }
                }
                if length > 0 {
                    (voices[n].tied, voices[n].ends) = (tied, elapsed + length);
                }
            }
        }
        elapsed += ticks;
        advance(&mut place, item);
    }
}

/// A voice with the held items, under the clefs of the staff and with its bars.
fn voice_of(items: &[StaffItem], bars: &[u32], lane: Vec<Held>) -> Vec<StaffItem> {
    let mut signs = shared_signs(items).into_iter().peekable();
    let mut barlines = items.iter().filter(|i| matches!(i, StaffItem::Barline(_)));
    let mut lane = lane.into_iter().peekable();
    let mut out = Vec::new();
    for (bar, &length) in bars.iter().enumerate() {
        let in_use = lane.peek().is_some_and(|h| h.place.0 == bar);
        let gap = |ticks: u32| {
            rests(ticks).into_iter().map(move |rest| match rest {
                StaffItem::Rest(duration) if in_use => StaffItem::Space(duration),
                rest => rest,
            })
        };
        let mut tick = 0;
        while let Some(held) = lane.next_if(|h| h.place.0 == bar) {
            out.extend(gap(held.place.1 - tick));
            while let Some((_, sign)) = signs.next_if(|(at, _)| *at <= held.place) {
                out.push(sign.clone());
            }
            tick = held.end();
            out.push(held.item);
        }
        out.extend(gap(length - tick));
        while let Some((_, sign)) = signs.next_if(|(at, _)| at.0 == bar) {
            out.push(sign.clone());
        }
        out.extend(barlines.next().cloned());
    }
    out
}
