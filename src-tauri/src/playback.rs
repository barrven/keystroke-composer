//! Compiles a `Score` into a flat, time-stamped `Timeline` the audio engine can play.
//!
//! Pure Rust with no audio-device or Tauri dependency, so all musical rules here are unit-testable.

use std::collections::HashMap;

use crate::endings::{performance_order, routes, Route};
use crate::fermatas::{fermata_on, hold, Hold};
use crate::hairpins::{close_last, hairpins, is_level, Loudness};
use crate::mixer::{channel_setups, ChannelSetup};
use crate::model::{
    active_clef_at, key_signature_accidentals, midi_for_step, ClefType, Duration,
    DynamicMarking, NoteEvent, Score, Staff, StaffItem,
};
use crate::selection::fill_up;
use crate::soundfont::Sound;
use crate::voices::{group, groups};

/// Ticks per quarter note. Divisible enough that dotted and tuplet 64ths are whole tick counts.
pub const TICKS_PER_QUARTER: u64 = 20160;
/// Velocity before any dynamic marking is reached (mezzo-forte).
const DEFAULT_VELOCITY: u8 = 79;
const ACCENT_BOOST: u8 = 20;
/// Longest a grace note sounds (a 32nd). Several, or ones next to a short note, get less.
const GRACE_TICKS: u64 = TICKS_PER_QUARTER / 8;
/// How slow and how fast the user can have a score played, as parts of the written tempo.
const SPEEDS: std::ops::RangeInclusive<f64> = 0.25..=2.0;

/// The nearest speed the app can play at.
pub fn playable_speed(speed: f64) -> f64 {
    if speed.is_nan() {
        return 1.0;
    }
    speed.clamp(*SPEEDS.start(), *SPEEDS.end())
}

/// A note-on, or a note-off when `velocity` is zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimelineEvent {
    pub seconds: f64,
    pub staff: usize,
    pub channel: u8,
    pub key: u8,
    pub velocity: u8,
}

/// The moment a staff reaches a note, chord, or rest. Drives the visual playhead.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TrackStep {
    pub seconds: f64,
    pub item_index: usize,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct StaffTrack {
    pub steps: Vec<TrackStep>,
    pub end_seconds: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Timeline {
    /// One per staff, in score order.
    pub channels: Vec<ChannelSetup>,
    /// Sorted by time; note-offs come before note-ons at the same instant.
    pub events: Vec<TimelineEvent>,
    /// One track per staff, in score order.
    pub tracks: Vec<StaffTrack>,
    pub duration: f64,
    pub tempo: TempoCurve,
}

impl Timeline {
    /// Time at which playback should start for a cursor on `item_index` of `staff_index`.
    /// `None` when that staff has nothing left to play from there.
    pub fn seconds_at(&self, staff_index: usize, item_index: usize) -> Option<f64> {
        self.tracks
            .get(staff_index)?
            .steps
            .iter()
            .find(|s| s.item_index >= item_index)
            .map(|s| s.seconds)
    }
}

/// Pitches to sound briefly when a note or chord is entered or changes pitch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Audition {
    pub setup: ChannelSetup,
    pub velocity: u8,
    keys: [u8; Audition::MAX_KEYS],
    len: usize,
}

impl Audition {
    const MAX_KEYS: usize = 12;

    fn new(setup: ChannelSetup, velocity: u8, pitches: &[u8]) -> Self {
        let len = pitches.len().min(Self::MAX_KEYS);
        let mut keys = [0; Self::MAX_KEYS];
        keys[..len].copy_from_slice(&pitches[..len]);
        Self {
            setup,
            velocity,
            keys,
            len,
        }
    }

    pub fn keys(&self) -> &[u8] {
        &self.keys[..self.len]
    }
}

pub fn duration_ticks(d: Duration) -> u64 {
    d.ticks(TICKS_PER_QUARTER as u32).into()
}

/// Time an item takes: none for grace notes and everything that isn't a note or rest.
pub(crate) fn length(item: &StaffItem) -> u64 {
    match item {
        StaffItem::Rest(d) | StaffItem::Space(d) => duration_ticks(*d),
        _ if item.is_grace() => 0,
        _ => item.notes().first().map_or(0, |n| duration_ticks(n.duration)),
    }
}

/// `ppp` = 25 to `fff` = 120 (spec Section 5).
pub const DYNAMIC_VELOCITIES: [(DynamicMarking, u8); 8] = [
    (DynamicMarking::Ppp, 25),
    (DynamicMarking::Pp, 38),
    (DynamicMarking::P, 52),
    (DynamicMarking::Mp, 65),
    (DynamicMarking::Mf, DEFAULT_VELOCITY),
    (DynamicMarking::F, 93),
    (DynamicMarking::Ff, 106),
    (DynamicMarking::Fff, 120),
];

/// `None` for hairpins, which carry no level of their own; see `Loudness`.
pub(crate) fn dynamic_velocity(d: DynamicMarking) -> Option<u8> {
    DYNAMIC_VELOCITIES.iter().find(|(marking, _)| *marking == d).map(|(_, velocity)| *velocity)
}

struct SoundingNote {
    start: u64,
    /// Written end, including any tied continuation.
    end: u64,
    /// Audible end after articulation.
    release: u64,
    key: u8,
    velocity: u8,
    /// Takes its time, but is not heard.
    cue: bool,
}

#[derive(Default)]
struct StaffPerformance {
    notes: Vec<SoundingNote>,
    /// (tick, item index) of every note, chord, and rest.
    steps: Vec<(u64, usize)>,
    tempos: Vec<(u64, u16)>,
    /// Velocity from each tick on.
    levels: Vec<(u64, u8)>,
    /// Ends of ties that lead to no note of this voice: index in `notes`, and the tick.
    open_ties: Vec<(usize, u64)>,
    /// (tick, item index) of every arrival after a D.C., D.S. or To Coda.
    jumps: Vec<(u64, usize)>,
    holds: Vec<Hold>,
    /// Pitches and velocity of each note/chord item, by item index.
    pitches: HashMap<usize, (Vec<u8>, u8)>,
    end: u64,
}

/// Grace notes that have been reached but not given a time yet.
#[derive(Default)]
struct PendingGraces {
    /// Indices into `StaffPerformance::notes` and `StaffPerformance::steps` of each one.
    items: Vec<(Vec<usize>, usize)>,
}

impl PendingGraces {
    /// Total time to take from a neighbour that lasts `available` ticks.
    fn length(&self, available: u64) -> u64 {
        let count = self.items.len() as u64;
        count * GRACE_TICKS.min(available / 2 / count.max(1))
    }

    /// Spreads the grace notes evenly over the `length` ticks from `start`.
    fn place(&mut self, out: &mut StaffPerformance, start: u64, length: u64) {
        let each = length / (self.items.len() as u64).max(1);
        for (i, (notes, step)) in self.items.drain(..).enumerate() {
            let from = start + i as u64 * each;
            out.steps[step].0 = from;
            for note in notes {
                let note = &mut out.notes[note];
                (note.start, note.end, note.release) = (from, from + each, from + each);
            }
        }
    }

    /// Fits grace notes that end a bar into the end of the item before them.
    fn place_before(&mut self, out: &mut StaffPerformance, bar_end: u64, previous: Option<u64>) {
        if let (Some(start), false) = (previous, self.items.is_empty()) {
            let length = self.length(bar_end - start);
            let from = bar_end - length;
            for note in out.notes.iter_mut().rev().take_while(|n| n.end >= bar_end) {
                note.release = note.release.min(from);
            }
            self.place(out, from, length);
        }
    }
}

fn release_tick(note: &NoteEvent, start: u64, end: u64) -> u64 {
    let len = end - start;
    let sounding = if note.articulations.staccato {
        len / 2
    } else if note.articulations.tenuto || note.slur || note.tie {
        len
    } else {
        len * 15 / 16
    };
    start + sounding.max(1)
}

fn leave_open(out: &mut StaffPerformance, ties: &HashMap<i32, (usize, i8)>, tick: u64) {
    out.open_ties.extend(ties.values().map(|(note, _)| (*note, tick)));
}

/// Lets ties go on into a note of another voice of the staff, as in chords that a second voice
/// takes a note from.
fn tie_across_voices(voices: &mut [StaffPerformance]) {
    let mut open: Vec<(u64, usize, usize)> = Vec::new();
    for (voice, performance) in voices.iter().enumerate() {
        open.extend(performance.open_ties.iter().map(|&(note, tick)| (tick, voice, note)));
    }
    open.sort_unstable();
    // Notes that became part of the one before them, and which one that is
    let mut joined: HashMap<(usize, usize), (usize, usize)> = HashMap::new();
    for (tick, voice, note) in open {
        let first = joined.get(&(voice, note)).copied().unwrap_or((voice, note));
        let SoundingNote { key, cue, .. } = voices[voice].notes[note];
        let next = voices.iter().enumerate().filter(|(v, _)| *v != voice).find_map(|(v, p)| {
            let starts = |n: &SoundingNote| n.start == tick && n.key == key && n.cue == cue && n.end > tick;
            Some((v, p.notes.iter().position(starts)?))
        });
        if let Some(next) = next.filter(|n| !joined.contains_key(n)) {
            let SoundingNote { end, release, .. } = voices[next.0].notes[next.1];
            let held = &mut voices[first.0].notes[first.1];
            (held.end, held.release) = (end, release);
            joined.insert(next, first);
        }
    }
    for (voice, performance) in voices.iter_mut().enumerate() {
        let mut index = 0;
        performance.notes.retain(|_| {
            index += 1;
            !joined.contains_key(&(voice, index - 1))
        });
    }
}

/// `levels` replace the staff's own dynamics.
fn perform_staff(
    staff_index: usize,
    staff: &Staff,
    score: &Score,
    route: &Route,
    levels: Option<&[(u64, u8)]>,
) -> StaffPerformance {
    // Clef and key depend on position in the staff, not on how a repeat got us there.
    let mut clef = ClefType::Treble;
    let mut key = [0i8; 7];
    let context: Vec<(ClefType, [i8; 7])> = staff
        .items
        .iter()
        .map(|item| {
            match item {
                StaffItem::Clef(c) => clef = *c,
                StaffItem::KeySignature(fifths) => key = key_signature_accidentals(*fifths),
                _ => {}
            }
            (clef, key)
        })
        .collect();

    let mut out = StaffPerformance::default();
    let mut tick = 0u64;
    let mut loudness = Loudness::new(&staff.items, DEFAULT_VELOCITY);
    // Accidentals last until the barline and apply to their own line or space only.
    let mut measure_accidentals: HashMap<i32, i8> = HashMap::new();
    // Notes waiting for a tied partner: diatonic step -> (index in `out.notes`, alteration).
    let mut open_ties: HashMap<i32, (usize, i8)> = HashMap::new();
    let mut graces = PendingGraces::default();
    // Where the last note or rest of the current bar starts.
    let mut previous = None;

    for played in performance_order(&staff.items, route) {
        let index = played.index;
        if played.after_jump {
            out.jumps.push((tick, index));
            // Dynamics are the ones written there, not those from where the jump came from.
            loudness = Loudness::new(&staff.items, DEFAULT_VELOCITY);
            for (i, item) in staff.items[..index].iter().enumerate() {
                loudness.reach(i, item);
            }
        }
        for change in &score.tempo_map.changes {
            if change.staff_index == staff_index && change.item_index == index {
                out.tempos.push((tick, change.bpm));
            }
        }
        let ticks = length(&staff.items[index]);
        if ticks > 0 && fermata_on(&staff.items, index).is_some() {
            out.holds.extend(hold(tick, tick + ticks));
        }
        let mut level = loudness.reach(index, &staff.items[index]);
        if let Some(levels) = levels {
            let next = levels.partition_point(|l| l.0 <= tick);
            level = next.checked_sub(1).map_or(level, |i| levels[i].1);
        }
        out.levels.push((tick, level));
        let (clef, key) = context[index];
        let notes: &[NoteEvent] = match &staff.items[index] {
            StaffItem::Barline(_) => {
                measure_accidentals.clear();
                if fermata_on(&staff.items, index).is_some() {
                    out.holds.extend(hold(previous.unwrap_or(tick), tick));
                }
                graces.place_before(&mut out, tick, previous.take());
                continue;
            }
            StaffItem::Tempo(mark) => {
                out.tempos.push((tick, mark.bpm));
                continue;
            }
            StaffItem::Rest(d) | StaffItem::Space(d) => {
                leave_open(&mut out, &open_ties, tick);
                open_ties.clear();
                let length = duration_ticks(*d);
                let start = tick + graces.length(length);
                graces.place(&mut out, tick, start - tick);
                out.steps.push((start, index));
                previous = Some(start);
                tick += length;
                continue;
            }
            StaffItem::Note(n) => std::slice::from_ref(n),
            StaffItem::Chord(notes) if !notes.is_empty() => notes,
            _ => continue,
        };

        // A chord shares one stem, so its first notehead sets the duration (as in `layout.rs`).
        let grace = notes[0].grace;
        // A grace note's times are placeholders until the note it leads into is known.
        let length = duration_ticks(notes[0].duration);
        let (start, end) = if grace {
            (tick, tick)
        } else {
            let start = tick + graces.length(length);
            graces.place(&mut out, tick, start - tick);
            (start, tick + length)
        };
        let mut next_ties = if grace { open_ties.clone() } else { HashMap::new() };
        let mut own_notes = Vec::new();
        let mut continued = Vec::new();
        let mut keys = Vec::with_capacity(notes.len());
        out.steps.push((start, index));

        for note in notes {
            let step = clef.center_diatonic_step() + note.pos;
            let explicit = note.accidental.map(|a| a.semitones());
            if let Some(alter) = explicit {
                measure_accidentals.insert(step, alter);
            }
            // A tie carries its accidental over the barline without reinstating it for the bar.
            let tied = open_ties
                .get(&step)
                .copied()
                .filter(|(_, alter)| explicit.map_or(true, |e| e == *alter))
                .filter(|(i, _)| out.notes[*i].cue == note.cue);
            let alter = tied.map(|(_, alter)| alter).unwrap_or_else(|| {
                measure_accidentals
                    .get(&step)
                    .copied()
                    .unwrap_or(key[step.rem_euclid(7) as usize])
            });
            let midi = (midi_for_step(step, alter) + staff.transposition as i32).clamp(0, 127) as u8;
            keys.push(midi);

            let note_index = match tied {
                Some((i, _)) => {
                    continued.push(step);
                    out.notes[i].end = end;
                    out.notes[i].release = release_tick(note, start, end);
                    i
                }
                None => {
                    let boost = if note.articulations.accent { ACCENT_BOOST } else { 0 };
                    out.notes.push(SoundingNote {
                        start,
                        end,
                        release: release_tick(note, start, end),
                        key: midi,
                        velocity: (level + boost).min(127),
                        cue: note.cue,
                    });
                    own_notes.push(out.notes.len() - 1);
                    out.notes.len() - 1
                }
            };
            if note.tie {
                next_ties.insert(step, (note_index, alter));
            }
        }
        out.pitches.entry(index).or_insert((keys, level));
        if !grace {
            // The ones that a note here went on with are in `continued`
            open_ties.retain(|step, _| !continued.contains(step));
            leave_open(&mut out, &open_ties, tick);
        }
        open_ties = next_ties;
        if grace {
            graces.items.push((own_notes, out.steps.len() - 1));
        } else {
            previous = Some(start);
            tick = end;
        }
    }
    // Where a wedge at the very end leads to, for voices that go on longer
    let end = StaffItem::Barline(crate::model::BarlineType::Single);
    out.levels.push((tick, loudness.reach(staff.items.len(), &end)));
    graces.place_before(&mut out, tick, previous);
    // Nothing on either side to take time from
    let left = graces.items.len() as u64 * GRACE_TICKS;
    graces.place(&mut out, tick, left);
    tick += left;
    out.end = tick;
    out
}

/// Piecewise-constant tempo, converting between ticks and seconds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TempoCurve {
    /// (start tick, start seconds, seconds per tick)
    segments: Vec<(u64, f64, f64)>,
}

impl TempoCurve {
    fn new(base_bpm: u16, mut changes: Vec<(u64, u16)>, holds: &[Hold]) -> Self {
        let rate = |bpm: u16| 60.0 / (bpm.max(1) as f64 * TICKS_PER_QUARTER as f64);
        changes.sort_by_key(|(tick, _)| *tick);
        let mut ticks: Vec<u64> = changes.iter().map(|c| c.0).collect();
        ticks.extend(holds.iter().flat_map(|h| [h.ticks.start, h.ticks.end]));
        ticks.sort_unstable();
        ticks.dedup();
        let mut segments = vec![(0u64, 0.0f64, rate(base_bpm))];
        let mut bpm = base_bpm;
        let mut changes = changes.into_iter().peekable();
        for tick in ticks {
            while let Some((_, next)) = changes.next_if(|c| c.0 <= tick) {
                bpm = next;
            }
            // Fermatas on several staves at once are one hold.
            let here = holds.iter().filter(|h| h.ticks.contains(&tick));
            let factor = here.map(|h| h.factor).fold(1.0, f64::max);
            let (start, seconds, per_tick) = segments[segments.len() - 1];
            let at = seconds + (tick - start) as f64 * per_tick;
            segments.push((tick, at, rate(bpm) * factor));
        }
        Self { segments }
    }

    fn seconds(&self, tick: u64) -> f64 {
        let i = self.segments.partition_point(|s| s.0 <= tick).max(1) - 1;
        let (start, seconds, per_tick) = self.segments[i];
        seconds + (tick - start) as f64 * per_tick
    }

    /// The tick closest to a time in seconds.
    pub fn tick(&self, at: f64) -> u64 {
        let i = self.segments.partition_point(|s| s.1 <= at).max(1) - 1;
        let (start, seconds, per_tick) = self.segments[i];
        start + ((at - seconds) / per_tick).round() as u64
    }

    /// Every tempo with the tick it starts at, as seconds per quarter note.
    pub fn changes(&self) -> impl Iterator<Item = (u64, f64)> + '_ {
        self.segments.iter().map(|&(tick, _, rate)| (tick, rate * TICKS_PER_QUARTER as f64))
    }
}

/// Fills up voices that end before the first voice of their staff, so that they are at the right
/// place again when something repeats.
fn with_full_voices(score: &Score) -> Score {
    let mut score = score.clone();
    for voices in groups(&score.staves) {
        let first = score.staves[voices.start].clone();
        for voice in voices.skip(1) {
            close_last(&mut score.staves[voice].items);
            fill_up(&mut score.staves[voice], &first, first.items.len());
        }
    }
    score
}

/// A jump goes back to the tempo written at the place it leads to, on whichever staff that is.
fn tempos_after_jumps(score: &Score, staves: &[StaffPerformance]) -> Vec<(u64, u16)> {
    let Some(index) = staves.iter().position(|s| !s.jumps.is_empty()) else {
        return Vec::new();
    };
    let ticks_before = |staff: usize, index: usize| -> u64 {
        score.staves[staff].items.iter().take(index).map(length).sum()
    };
    let mut written: Vec<(u64, u16)> = Vec::new();
    for (staff, Staff { items, .. }) in score.staves.iter().enumerate() {
        let mut tick = 0;
        for item in items {
            if let StaffItem::Tempo(mark) = item {
                written.push((tick, mark.bpm));
            }
            tick += length(item);
        }
        let changes = score.tempo_map.changes.iter().filter(|c| c.staff_index == staff);
        written.extend(changes.map(|c| (ticks_before(staff, c.item_index), c.bpm)));
    }
    written.sort_by_key(|(tick, _)| *tick);
    if written.is_empty() {
        return Vec::new();
    }
    let jumps = staves[index].jumps.iter();
    jumps
        .map(|&(tick, target)| {
            let at = ticks_before(index, target);
            let last = written.iter().take_while(|w| w.0 <= at).last();
            (tick, last.map_or(score.tempo_map.base_bpm, |w| w.1))
        })
        .collect()
}

pub fn build_timeline(written: &Score) -> Timeline {
    let score = &with_full_voices(written);
    let mut staves: Vec<StaffPerformance> = Vec::with_capacity(score.staves.len());
    for (i, (staff, route)) in score.staves.iter().zip(routes(&score.staves)).enumerate() {
        // A voice without dynamics of its own goes by those of the first one.
        let has_own = staff.items.iter().any(is_level) || !hairpins(&staff.items).is_empty();
        let first = group(&score.staves, i).start;
        let levels = (first < i && !has_own).then(|| staves[first].levels.clone());
        staves.push(perform_staff(i, staff, score, &route, levels.as_deref()));
    }
    for voices in groups(&score.staves).into_iter().filter(|g| g.len() > 1) {
        tie_across_voices(&mut staves[voices]);
    }
    let mut tempos = tempos_after_jumps(score, &staves);
    tempos.extend(staves.iter().flat_map(|s| s.tempos.iter().copied()));
    let holds: Vec<Hold> = staves.iter().flat_map(|s| s.holds.iter().cloned()).collect();
    let tempo = TempoCurve::new(score.tempo_map.base_bpm, tempos, &holds);

    let mut events = Vec::new();
    let mut tracks = Vec::with_capacity(staves.len());
    let channels = channel_setups(score);
    for (staff, performance) in staves.iter().enumerate() {
        let channel = channels[staff].channel;
        for note in performance.notes.iter().filter(|n| !n.cue) {
            for (tick, velocity) in [(note.start, note.velocity), (note.release, 0)] {
                events.push(TimelineEvent {
                    seconds: tempo.seconds(tick),
                    staff,
                    channel,
                    key: note.key,
                    velocity,
                });
            }
        }
        tracks.push(StaffTrack {
            steps: performance
                .steps
                .iter()
                .filter(|(_, item)| *item < written.staves[staff].items.len())
                .map(|&(tick, item_index)| TrackStep {
                    seconds: tempo.seconds(tick),
                    item_index,
                })
                .collect(),
            end_seconds: tempo.seconds(performance.end),
        });
    }
    events.sort_by(|a, b| {
        a.seconds
            .total_cmp(&b.seconds)
            .then((a.velocity > 0).cmp(&(b.velocity > 0)))
    });

    Timeline {
        channels,
        events,
        duration: tracks.iter().map(|t| t.end_seconds).fold(0.0, f64::max),
        tracks,
        tempo,
    }
}

/// What the note or chord at `item_index` sounds like in context (key, bar accidentals, ties).
pub fn audition(score: &Score, staff_index: usize, item_index: usize) -> Option<Audition> {
    let staff = score.staves.get(staff_index)?;
    // Without endings and jumps to follow, every note is reached.
    let performance = perform_staff(staff_index, staff, score, &Route::default(), None);
    let (keys, velocity) = performance.pitches.get(&item_index)?;
    Some(Audition::new(channel_setups(score)[staff_index], *velocity, keys))
}

/// One note on the middle line of the staff, to hear its instrument.
pub fn audition_instrument(score: &Score, staff_index: usize) -> Option<Audition> {
    const SNARE: u8 = 38;
    let staff = score.staves.get(staff_index)?;
    let setup = channel_setups(score)[staff_index];
    let key = if setup.sound() == Sound::Drums {
        SNARE
    } else {
        let step = active_clef_at(staff, staff.items.len()).center_diatonic_step();
        (midi_for_step(step, 0) + staff.transposition as i32).clamp(0, 127) as u8
    };
    Some(Audition::new(setup, DEFAULT_VELOCITY, &[key]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DurationBase;
    use crate::model::{BarlineType, Accidental, Articulations, TempoChange};

    fn note(pos: i32) -> NoteEvent {
        NoteEvent {
            pos,
            duration: Duration::default(),
            accidental: None,
            tie: false,
            slur: false,
            articulations: Articulations::default(),
            ..Default::default()
        }
    }

    fn sharp(pos: i32) -> NoteEvent {
        NoteEvent {
            accidental: Some(Accidental::Sharp),
            ..note(pos)
        }
    }

    fn tied(n: NoteEvent) -> NoteEvent {
        NoteEvent { tie: true, ..n }
    }

    fn bar() -> StaffItem {
        StaffItem::Barline(BarlineType::Single)
    }

    /// Starter score with `items` appended to the treble staff (120 BPM, so a quarter is 0.5 s).
    fn treble(items: Vec<StaffItem>) -> Score {
        let mut score = Score::new_starter();
        score.staves[0].items.extend(items);
        score
    }

    fn note_ons(t: &Timeline) -> Vec<(f64, u8)> {
        t.events
            .iter()
            .filter(|e| e.velocity > 0)
            .map(|e| ((e.seconds * 1000.0).round() / 1000.0, e.key))
            .collect()
    }

    #[test]
    fn cue_notes_are_silent_but_take_their_time() {
        let cue = |n: NoteEvent| StaffItem::Note(NoteEvent { cue: true, ..n });
        let score = treble(vec![cue(tied(note(0))), cue(note(0)), StaffItem::Note(tied(note(2))), StaffItem::Note(note(2))]);
        let timeline = build_timeline(&score);
        assert_eq!(note_ons(&timeline), [(1.0, 74)]);
        assert_eq!(timeline.duration, 2.0);
        let first = score.staves[0].items.iter().position(|i| i.is_cue()).unwrap();
        assert!(audition(&score, 0, first).is_some(), "can be heard while editing");
    }

    #[test]
    fn a_fermata_holds_all_staves() {
        let half = Duration { base: DurationBase::Half, ..Default::default() };
        let mut score = treble(vec![
            StaffItem::Note(note(0)),
            StaffItem::Note(note(0)),
            StaffItem::Fermata,
            StaffItem::Note(note(0)),
        ]);
        let long = || StaffItem::Note(NoteEvent { duration: half, ..note(0) });
        score.staves[1].items.extend([long(), StaffItem::Fermata, long()]);
        let t = build_timeline(&score);
        // The half note adds two beats, all of them on its last one
        let starts = |staff: usize| -> Vec<f64> {
            t.tracks[staff].steps.iter().map(|s| s.seconds).collect()
        };
        assert_eq!(starts(0), [0.0, 0.5, 2.0]);
        assert_eq!(starts(1), [0.0, 2.0]);
        assert!((t.duration - 3.0).abs() < 1e-9);
        // It sounds through the hold
        let off = t.events.iter().find(|e| e.staff == 1 && e.velocity == 0).unwrap();
        assert!(off.seconds > 1.8, "{}", off.seconds);
    }

    #[test]
    fn going_back_restores_the_tempo_and_dynamics_written_there() {
        use crate::jumps::FlowMark;
        let mut score = treble(vec![
            StaffItem::Note(note(0)),
            bar(),
            StaffItem::Dynamic(DynamicMarking::Ff),
            StaffItem::Note(note(0)),
            bar(),
        ]);
        let rest = || StaffItem::Rest(Duration::default());
        // Written on the other staff
        score.staves[1].items.extend([
            rest(),
            bar(),
            StaffItem::tempo(60),
            rest(),
            StaffItem::Flow(FlowMark::DaCapo),
            bar(),
        ]);
        let t = build_timeline(&score);
        let ons: Vec<_> = t.events.iter().filter(|e| e.velocity > 0).collect();
        assert_eq!(ons.iter().map(|e| e.seconds).collect::<Vec<_>>(), [0.0, 0.5, 1.5, 2.0]);
        assert_eq!(ons.iter().map(|e| e.velocity).collect::<Vec<_>>(), [79, 106, 79, 106]);
        assert!((t.duration - 3.0).abs() < 1e-9);
    }

    fn grace(pos: i32) -> StaffItem {
        StaffItem::Note(NoteEvent { grace: true, ..note(pos) })
    }

    #[test]
    fn grace_notes_take_their_time_from_the_next_note() {
        let t = build_timeline(&treble(vec![
            StaffItem::Note(note(0)),
            grace(1),
            grace(2),
            StaffItem::Note(note(0)),
            StaffItem::Note(note(0)),
        ]));
        // A 32nd is 0.0625 s at 120 BPM.
        let times: Vec<f64> = note_ons(&t).iter().map(|n| n.0).collect();
        assert_eq!(times, vec![0.0, 0.5, 0.563, 0.625, 1.0]);
        assert!((t.duration - 1.5).abs() < 1e-9);
        let steps: Vec<usize> = t.tracks[0].steps.iter().map(|s| s.item_index).collect();
        assert_eq!(steps, vec![3, 4, 5, 6, 7]);
    }

    #[test]
    fn grace_notes_never_take_more_than_half_a_note() {
        let short = Duration { base: DurationBase::Sixteenth, ..Default::default() };
        let mut items = vec![grace(1); 4];
        items.push(StaffItem::Note(NoteEvent { duration: short, ..note(0) }));
        let t = build_timeline(&treble(items));
        assert_eq!(note_ons(&t).last(), Some(&(0.063, 71)));
        assert!((t.duration - 0.125).abs() < 1e-9);
    }

    #[test]
    fn grace_notes_at_the_end_of_a_bar_sound_before_the_barline() {
        for ending in [vec![bar(), StaffItem::Note(note(0))], vec![]] {
            let mut items = vec![StaffItem::Note(note(0)), grace(1)];
            items.extend(ending);
            let t = build_timeline(&treble(items));
            assert_eq!(note_ons(&t)[1], (0.438, 72));
            let first_off = t.events.iter().find(|e| e.velocity == 0).unwrap();
            assert!((first_off.seconds - 0.4375).abs() < 1e-9);
        }
        assert_eq!(note_ons(&build_timeline(&treble(vec![grace(1)]))), vec![(0.0, 72)]);
    }

    #[test]
    fn a_tie_reaches_past_grace_notes() {
        let t = build_timeline(&treble(vec![
            StaffItem::Note(tied(note(0))),
            grace(1),
            StaffItem::Note(note(0)),
        ]));
        assert_eq!(note_ons(&t).len(), 2);
    }

    #[test]
    fn notes_rests_and_barlines_follow_the_beat() {
        let t = build_timeline(&treble(vec![
            StaffItem::Note(note(0)),
            StaffItem::Rest(Duration::default()),
            bar(),
            StaffItem::Chord(vec![note(-2), note(0)]),
        ]));
        assert_eq!(note_ons(&t), vec![(0.0, 71), (1.0, 67), (1.0, 71)]);
        assert!((t.duration - 1.5).abs() < 1e-9);
        let steps: Vec<usize> = t.tracks[0].steps.iter().map(|s| s.item_index).collect();
        assert_eq!(steps, vec![3, 4, 6]);
    }

    #[test]
    fn staves_play_together() {
        let mut score = treble(vec![StaffItem::Note(note(0))]);
        score.staves[1].items.push(StaffItem::Note(note(0)));
        let t = build_timeline(&score);
        assert_eq!(note_ons(&t), vec![(0.0, 71), (0.0, 50)]);
        let channels: Vec<u8> = t.channels.iter().map(|c| c.channel).collect();
        assert_eq!(channels, vec![0, 1]);
    }

    #[test]
    fn accidentals_last_until_the_barline_on_their_own_line_only() {
        let t = build_timeline(&treble(vec![
            StaffItem::Note(sharp(-3)), // F#4
            StaffItem::Note(note(-3)),  // still F#4
            StaffItem::Note(note(4)),   // F5 is unaffected
            bar(),
            StaffItem::Note(note(-3)), // F4 again
        ]));
        let keys: Vec<u8> = note_ons(&t).iter().map(|n| n.1).collect();
        assert_eq!(keys, vec![66, 66, 77, 65]);
    }

    #[test]
    fn tie_holds_pitch_over_the_barline_as_one_note() {
        let t = build_timeline(&treble(vec![
            StaffItem::Note(tied(sharp(-3))),
            bar(),
            StaffItem::Note(note(-3)), // tied: still F#4, not struck again
            StaffItem::Note(note(-3)), // new note: accidental expired
        ]));
        assert_eq!(note_ons(&t), vec![(0.0, 66), (1.0, 65)]);
        let off = t.events.iter().find(|e| e.velocity == 0).unwrap();
        assert!(off.seconds > 0.9 && off.seconds < 1.0, "{off:?}");
    }

    #[test]
    fn unmatched_tie_still_ends() {
        let t = build_timeline(&treble(vec![
            StaffItem::Note(tied(note(0))),
            StaffItem::Note(note(2)),
        ]));
        assert_eq!(note_ons(&t), vec![(0.0, 71), (0.5, 74)]);
        assert_eq!(t.events.iter().filter(|e| e.velocity == 0).count(), 2);
    }

    #[test]
    fn repeated_note_is_released_before_it_is_struck_again() {
        let slurred = NoteEvent { slur: true, ..note(0) };
        let t = build_timeline(&treble(vec![
            StaffItem::Note(slurred),
            StaffItem::Note(note(0)),
        ]));
        let at_half: Vec<u8> = t
            .events
            .iter()
            .filter(|e| (e.seconds - 0.5).abs() < 1e-9)
            .map(|e| e.velocity)
            .collect();
        assert_eq!(at_half, vec![0, DEFAULT_VELOCITY]);
    }

    #[test]
    fn key_signature_transposition_and_velocity_apply() {
        let mut score = Score::new_starter();
        let accented = NoteEvent {
            articulations: Articulations {
                accent: true,
                ..Default::default()
            },
            ..note(0)
        };
        score.staves[0].transposition = -2;
        score.staves[0].items = vec![
            StaffItem::Clef(ClefType::Treble),
            StaffItem::KeySignature(-2),
            StaffItem::Dynamic(DynamicMarking::P),
            StaffItem::Note(accented),
        ];
        let t = build_timeline(&score);
        assert_eq!((t.events[0].key, t.events[0].velocity), (68, 72));
    }

    #[test]
    fn staccato_shortens_the_sound_but_not_the_beat() {
        let short = NoteEvent {
            articulations: Articulations {
                staccato: true,
                ..Default::default()
            },
            ..note(0)
        };
        let t = build_timeline(&treble(vec![StaffItem::Note(short), StaffItem::Note(note(1))]));
        assert!((t.events[1].seconds - 0.25).abs() < 1e-9);
        assert!((t.events[2].seconds - 0.5).abs() < 1e-9);
    }

    #[test]
    fn repeats_play_twice() {
        let t = build_timeline(&treble(vec![
            StaffItem::Note(note(0)),
            StaffItem::Barline(BarlineType::RepeatStart),
            StaffItem::Note(note(1)),
            StaffItem::Barline(BarlineType::RepeatEnd),
            StaffItem::Note(note(2)),
        ]));
        let keys: Vec<u8> = note_ons(&t).iter().map(|n| n.1).collect();
        assert_eq!(keys, vec![71, 72, 72, 74]);
    }

    #[test]
    fn tempo_changes_apply_to_every_staff() {
        let mut score = treble(vec![
            StaffItem::Note(note(0)),
            StaffItem::tempo(60),
            StaffItem::Note(note(0)),
            StaffItem::Note(note(0)),
        ]);
        score.staves[1]
            .items
            .extend(vec![StaffItem::Note(note(0)); 3]);
        let t = build_timeline(&score);
        for track in &t.tracks {
            let times: Vec<f64> = track.steps.iter().map(|s| s.seconds).collect();
            assert_eq!(times, vec![0.0, 0.5, 1.5]);
        }

        score.staves[0].items.remove(4);
        score.tempo_map.changes.push(TempoChange {
            staff_index: 0,
            item_index: 4,
            bpm: 60,
        });
        assert_eq!(build_timeline(&score).duration, t.duration);
    }

    #[test]
    fn dotted_and_triplet_durations_are_exact() {
        let d = |base, dots, triplet: bool| {
            let tuplet = triplet.then_some(crate::tuplets::Tuplet::TRIPLET);
            duration_ticks(Duration { base, dots, tuplet, fills_bar: None, bars: 1 })
        };
        assert_eq!(d(DurationBase::Quarter, 1, false), TICKS_PER_QUARTER * 3 / 2);
        assert_eq!(d(DurationBase::Eighth, 0, true) * 3, TICKS_PER_QUARTER);
        assert_eq!(d(DurationBase::ThirtySecond, 2, false), TICKS_PER_QUARTER * 7 / 32);
        assert_eq!(d(DurationBase::ThirtySecond, 2, true), TICKS_PER_QUARTER * 7 / 48);
    }

    #[test]
    fn cursor_maps_to_a_start_time() {
        let t = build_timeline(&treble(vec![
            StaffItem::Note(note(0)),
            bar(),
            StaffItem::Note(note(1)),
        ]));
        assert_eq!(t.seconds_at(0, 0), Some(0.0));
        assert_eq!(t.seconds_at(0, 4), Some(0.5)); // on the barline -> next note
        assert_eq!(t.seconds_at(0, 6), None); // past the last note
    }

    #[test]
    fn audition_uses_the_accidental_already_in_the_bar() {
        let score = treble(vec![
            StaffItem::Note(sharp(-3)),
            StaffItem::Chord(vec![note(-3), note(0)]),
        ]);
        assert_eq!(audition(&score, 0, 4).unwrap().keys(), &[66, 71]);
        assert!(audition(&score, 0, 0).is_none()); // a clef makes no sound
    }

    #[test]
    fn a_grace_note_sounds_as_it_is_entered() {
        let mut score = Score::new_starter();
        score.staves[0].items.push(StaffItem::Note(NoteEvent { grace: true, ..note(0) }));
        let last = score.staves[0].items.len() - 1;
        assert!(audition(&score, 0, last).is_some());
    }
}
