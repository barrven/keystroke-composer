//! Beam grouping and geometry.
//!
//! Grouping walks a staff's flat item stream and decides which notes share a beam: by beat of the
//! active time signature, or across two beats for plain eighths, unless a note carries a manual
//! `BeamMode`. Geometry then fits one straight beam per group. Both are pure functions, so `layout.rs` only draws the result.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;

use crate::layout::{STAFF_LINE_SPACING, STEP_Y};
use crate::model::{
    BeamMode, Duration, DurationBase, MidiPatch, NoteEvent, Score, Staff, StaffItem, StaffJoin, StemMode,
    Voice,
};
use crate::tuplets;
use crate::voices::{placements, Placement};

/// Ticks per quarter note. The smallest value that keeps every supported duration, down to a
/// double-dotted 64th in any `Tuplet`, a whole number.
const TICKS_PER_QUARTER: u32 = 80640;
pub(crate) const TICKS_PER_WHOLE: u32 = TICKS_PER_QUARTER * 4;

pub const BEAM_THICKNESS: f32 = STAFF_LINE_SPACING * 0.5;
/// Distance between the outer edges of neighbouring beams in a stack.
const BEAM_PITCH: f32 = STAFF_LINE_SPACING * 0.75;
pub(crate) const STEM_LENGTH: f32 = STAFF_LINE_SPACING * 3.5;
const STUB_LENGTH: f32 = STAFF_LINE_SPACING;
const MAX_RISE: f32 = STAFF_LINE_SPACING;
const MAX_SLOPE: f32 = 0.25;
/// Size of a grace note relative to a normal one.
pub const GRACE_SCALE: f32 = 0.6;
const CUE_SCALE: f32 = 0.7;

/// Size of a note or chord relative to a normal one.
pub(crate) fn note_scale(notes: &[NoteEvent]) -> f32 {
    match notes.first() {
        Some(note) if note.grace => GRACE_SCALE,
        Some(note) if note.cue => CUE_SCALE,
        _ => 1.0,
    }
}
/// How far a rest reaches from the staff's center line.
const REST_HALF_HEIGHT: f32 = STAFF_LINE_SPACING * 1.75;

fn duration_ticks(dur: Duration) -> u32 {
    dur.ticks(TICKS_PER_QUARTER)
}

/// Musical length of an item; 0 for everything but rests, notes and chords, and for grace notes.
pub(crate) fn item_ticks(item: &StaffItem) -> u32 {
    match item {
        StaffItem::Rest(d) | StaffItem::Space(d) => duration_ticks(*d),
        _ if item.is_grace() => 0,
        _ => item
            .notes()
            .first()
            .map(|n| duration_ticks(n.duration))
            .unwrap_or(0),
    }
}

/// Beat structure of one measure.
pub(crate) struct Meter {
    pub(crate) measure: u32,
    /// End tick of each beat within the measure.
    beat_ends: Vec<u32>,
    /// End tick of each stretch that plain eighths are beamed across.
    eighth_ends: Vec<u32>,
}

/// Running end ticks of consecutive stretches, each given as a number of `unit`s.
fn stretch_ends(stretches: &[u32], unit: u32) -> Vec<u32> {
    let mut end = 0;
    stretches
        .iter()
        .map(|s| {
            end += s * unit;
            end
        })
        .collect()
}

/// Splits a count into twos, with a three at the end if it is odd: 5 = 2+3, 7 = 2+2+3.
fn in_twos(count: u32) -> Vec<u32> {
    match count {
        1 => vec![1],
        _ if count % 2 == 0 => vec![2; (count / 2) as usize],
        _ => {
            let mut twos = vec![2; ((count - 3) / 2) as usize];
            twos.push(3);
            twos
        }
    }
}

impl Meter {
    pub(crate) fn new(numerator: u8, denominator: u8) -> Self {
        let num = u32::from(numerator.max(1));
        let den = u32::from(denominator.max(1));
        let unit = (TICKS_PER_WHOLE / den).max(1);

        let beats: Vec<u32> = if den < 8 {
            vec![1; num as usize]
        } else if num % 3 == 0 {
            vec![3; (num / 3) as usize] // 3/8, 6/8, 9/8, 12/8
        } else {
            in_twos(num)
        };
        // Eighths cross two quarter-note beats: 4/4 = 4+4 eighths, 3/4 = all 6, 5/4 = 4+6.
        // Other meters already have beats that suit them (6/8 = 3+3, 2/2 = 4+4).
        let eighth_stretches = if den == 4 { in_twos(num) } else { beats.clone() };

        Self {
            measure: num * unit,
            beat_ends: stretch_ends(&beats, unit),
            eighth_ends: stretch_ends(&eighth_stretches, unit),
        }
    }

    /// Number of the stretch containing `tick`, counting on through an overfull measure so that
    /// notes typed before their barlines still group by beat.
    fn stretch_at(&self, ends: &[u32], tick: u32) -> u32 {
        let within = tick % self.measure;
        let stretch = ends.iter().take_while(|&&end| end <= within).count() as u32;
        (tick / self.measure) * ends.len() as u32 + stretch
    }
}

/// Where a short first measure starts, so that a pickup counts back from its barline.
fn pickup_offset(rest_of_staff: &[StaffItem], meter: &Meter) -> u32 {
    let mut total = 0;
    for item in rest_of_staff {
        match item {
            StaffItem::Barline(_) => return meter.measure.saturating_sub(total),
            StaffItem::TimeSignature { .. } => return 0,
            _ => total += item_ticks(item),
        }
    }
    0 // No barline yet: the measure is still being entered.
}

/// A beamable note or chord and where it starts in its measure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Member {
    item_index: usize,
    tick: u32,
}

/// Where an item starts. Beats and stretches are numbered within the bar.
#[derive(Debug, Clone, Copy)]
struct Position {
    bar: u32,
    tick: u32,
    beat: u32,
    eighth_stretch: u32,
}

fn positions(staff: &Staff) -> Vec<Position> {
    let mut meter = Meter::new(4, 4);
    let mut tick = 0;
    let mut bar = 0;
    let mut first_measure = true;
    let mut out = Vec::with_capacity(staff.items.len());
    for (i, item) in staff.items.iter().enumerate() {
        match item {
            StaffItem::TimeSignature {
                numerator,
                denominator,
            } => {
                meter = Meter::new(*numerator, *denominator);
                bar += 1;
                tick = if first_measure {
                    pickup_offset(&staff.items[i + 1..], &meter)
                } else {
                    0
                };
            }
            StaffItem::Barline(_) => {
                bar += 1;
                tick = 0;
                first_measure = false;
            }
            _ => {}
        }
        out.push(Position {
            bar,
            tick,
            beat: meter.stretch_at(&meter.beat_ends, tick),
            eighth_stretch: meter.stretch_at(&meter.eighth_ends, tick),
        });
        tick += item_ticks(item);
    }
    out
}

/// Whether a beamable item is an eighth without dots or tuplet.
fn is_plain_eighth(item: &StaffItem) -> bool {
    item.notes().first().is_some_and(|n| {
        n.duration.base == DurationBase::Eighth && n.duration.dots == 0 && n.duration.tuplet.is_none()
    })
}

/// What automatic beaming groups by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AutoGroup {
    Beat(u32),
    EighthStretch(u32),
    /// The tuplet that starts at this item, when it is longer than what is left of the beat.
    Tuplet(usize),
}

/// Groups of two or more notes that share a beam, in staff order.
fn beam_groups(staff: &Staff) -> Vec<Vec<Member>> {
    let mut groups: Vec<Vec<Member>> = Vec::new();
    // Grace notes beam among themselves and leave the beams around them alone.
    let mut grace_groups: Vec<Vec<Member>> = Vec::new();

    // Any other beamable rhythm in a stretch of eighths makes the whole stretch follow the beat.
    let positions = positions(staff);
    let mixed: HashSet<(u32, u32)> = staff
        .items
        .iter()
        .zip(&positions)
        .filter(|(item, _)| item.is_beamable() && !item.is_grace() && !is_plain_eighth(item))
        .map(|(_, at)| (at.bar, at.eighth_stretch))
        .collect();

    let mut in_long_tuplet: HashMap<usize, usize> = HashMap::new();
    for tuplet in tuplets::groups(&staff.items) {
        let (first, last) = (tuplet.items[0], tuplet.items[tuplet.items.len() - 1]);
        if positions[first].beat != positions[last].beat {
            in_long_tuplet.extend(tuplet.items.iter().map(|&i| (i, first)));
        }
    }

    // Group of the previous note, while automatic beaming may still continue from it.
    let mut auto_group: Option<AutoGroup> = None;
    // Whether the last group may still be extended by a manual join.
    let mut joinable = false;

    for (item_index, (item, at)) in staff.items.iter().zip(&positions).enumerate() {
        let tick = at.tick;
        match item {
            StaffItem::TimeSignature { .. }
            | StaffItem::Barline(_)
            | StaffItem::Rest(_)
            | StaffItem::Space(_) => {
                auto_group = None
            }
            _ if item.is_grace() => {
                let mode = item.beam_mode();
                if !item.is_beamable() || mode == BeamMode::Flag {
                    continue;
                }
                let member = Member { item_index, tick };
                match grace_groups.last_mut() {
                    Some(group)
                        if mode != BeamMode::Break
                            && group.last().is_some_and(|m| m.item_index + 1 == item_index) =>
                    {
                        group.push(member)
                    }
                    _ => grace_groups.push(vec![member]),
                }
            }
            StaffItem::Note(_) | StaffItem::Chord(_) => {
                let mode = item.beam_mode();
                if !item.is_beamable() || mode == BeamMode::Flag {
                    auto_group = None;
                    joinable = false;
                } else {
                    let group = if let Some(&first) = in_long_tuplet.get(&item_index) {
                        AutoGroup::Tuplet(first)
                    } else if mixed.contains(&(at.bar, at.eighth_stretch)) {
                        AutoGroup::Beat(at.beat)
                    } else {
                        AutoGroup::EighthStretch(at.eighth_stretch)
                    };
                    // Cue notes don't share a beam with notes to be played.
                    let is_same = |g: &Vec<Member>| {
                        g.last().is_some_and(|m| staff.items[m.item_index].is_cue() == item.is_cue())
                    };
                    let connect = groups.last().is_some_and(is_same) && match mode {
                        BeamMode::Join => joinable,
                        BeamMode::Auto => auto_group == Some(group),
                        BeamMode::Break | BeamMode::Flag => false,
                    };
                    let member = Member { item_index, tick };
                    match groups.last_mut() {
                        Some(group) if connect => group.push(member),
                        _ => groups.push(vec![member]),
                    }
                    auto_group = Some(group);
                    joinable = true;
                }
            }
            _ => {}
        }
    }

    groups.append(&mut grace_groups);
    groups.retain(|g| g.len() > 1);
    groups.sort_by_key(|g| g[0].item_index);
    groups
}

/// Item indices of the notes in each beam, in staff order.
pub fn beamed_items(staff: &Staff) -> Vec<Vec<usize>> {
    beam_groups(staff)
        .into_iter()
        .map(|group| group.into_iter().map(|m| m.item_index).collect())
        .collect()
}

/// Stem of a beamed note: fixed by its group instead of by the note alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeamedStem {
    pub up: bool,
    pub y_end: f32,
}

/// One beam, from outer edge `(x1, y1)` to `(x2, y2)`; it thickens towards the noteheads.
/// `x` values are notehead origins: the renderer adds the active font's stem anchor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeamSegment {
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub up: bool,
    /// Size of the notes under the beam, relative to normal ones.
    pub scale: f32,
}

/// Number of a tuplet, centered over a beam.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TupletLabel {
    pub number: u8,
    pub x: f32,
    pub y: f32,
    pub up: bool,
}

/// How another program beamed a note.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum FileBeam {
    None,
    Starts,
    Continues,
}

/// Sets manual beaming wherever automatic beaming would differ from an imported file.
pub(crate) fn match_beams(items: Vec<StaffItem>, wanted: &[(usize, FileBeam)]) -> Vec<StaffItem> {
    let mut staff = Staff {
        name: String::new(),
        instrument: MidiPatch::default(),
        transposition: 0,
        voice: Voice::Top,
        joined: StaffJoin::Apart,
        layout: Default::default(),
        items,
    };
    // Setting one note can change how automatic beaming treats the next, hence several passes.
    for _ in 0..8 {
        let joined: HashSet<usize> = beamed_items(&staff)
            .iter()
            .flat_map(|group| group[1..].iter().copied())
            .collect();
        let mut changed = false;
        for &(index, beam) in wanted {
            let item = &mut staff.items[index];
            if !item.is_beamable() || joined.contains(&index) == (beam == FileBeam::Continues) {
                continue;
            }
            let mode = match beam {
                FileBeam::Continues => BeamMode::Join,
                FileBeam::Starts => BeamMode::Break,
                FileBeam::None => BeamMode::Flag,
            };
            changed |= item.beam_mode() != mode;
            item.set_beam_mode(mode);
        }
        if !changed {
            break;
        }
    }
    staff.items
}

/// Which way the stem of every note points; `None` for everything else.
pub(crate) fn stem_directions(staff: &Staff, placements: &[Placement]) -> Vec<Option<bool>> {
    // They don't depend on where the notes stand.
    let xs = vec![0.0; staff.items.len()];
    let beams = layout_beams(staff, 0..staff.items.len(), &xs, placements, 0.0);
    let own = |(i, item): (usize, &StaffItem)| {
        if item.notes().is_empty() {
            return None;
        }
        let (lowest, highest) = pos_range(item.notes());
        let up = item.is_grace() || placements[i].stem_up.unwrap_or(lowest + highest < 0);
        Some(beams.stems.get(&i).map_or(up, |stem| stem.up))
    };
    staff.items.iter().enumerate().map(own).collect()
}

/// Which sides of the staff have tuplets with a bracket: `true` for below.
pub(crate) fn tuplet_brackets(staff: &Staff, placements: &[Placement]) -> BTreeSet<bool> {
    if tuplets::groups(&staff.items).is_empty() {
        return BTreeSet::new();
    }
    let xs = vec![0.0; staff.items.len()];
    let brackets = layout_beams(staff, 0..staff.items.len(), &xs, placements, 0.0).brackets;
    brackets.iter().map(|(_, items)| tuplets::bracket_below(&placements[items[0]])).collect()
}

/// Turns the stems of notes around, or lets them follow the pitch again when they already are.
/// Beamed notes share a direction. Returns what to tell the user, if anything.
pub fn toggle_stems(score: &mut Score, targets: &[(usize, usize)]) -> Option<String> {
    let staves = &score.staves;
    let grouped: Vec<Vec<Vec<usize>>> = staves.iter().map(beamed_items).collect();
    let mut notes: Vec<(usize, usize)> = Vec::new();
    for &(staff, item) in targets {
        let note = &staves[staff].items[item];
        if note.notes().is_empty() || note.is_grace() {
            continue;
        }
        match grouped[staff].iter().find(|g| g.contains(&item)) {
            Some(group) => notes.extend(group.iter().map(|&i| (staff, i))),
            None => notes.push((staff, item)),
        }
    }
    if notes.is_empty() {
        return Some("Go to a note first to turn its stem around".into());
    }
    let is_set = |&(staff, item): &(usize, usize)| staves[staff].items[item].stem_mode() != StemMode::Auto;
    let modes: Vec<StemMode> = if notes.iter().all(is_set) {
        vec![StemMode::Auto; notes.len()]
    } else {
        let placed = placements(staves);
        let now: Vec<_> = staves.iter().zip(&placed).map(|(s, p)| stem_directions(s, p)).collect();
        let turned = |&(staff, item): &(usize, usize)| match staves[staff].items[item].stem_mode() {
            StemMode::Auto => StemMode::from_up(now[staff][item] != Some(true)),
            set => set,
        };
        notes.iter().map(turned).collect()
    };
    for ((staff, item), mode) in notes.into_iter().zip(modes) {
        score.staves[staff].items[item].set_stem_mode(mode);
    }
    None
}

#[derive(Debug, Default)]
pub struct StaffBeams {
    /// Stems of beamed notes, by item index. Notes missing here keep their own stem and flag.
    pub stems: HashMap<usize, BeamedStem>,
    pub segments: Vec<BeamSegment>,
    pub tuplets: Vec<TupletLabel>,
    /// Tuplets that are not under one beam and need a bracket, by item index.
    pub(crate) brackets: Vec<(u8, Vec<usize>)>,
}

/// Lays out the beams that start within `items` on one staff. `notehead_xs` holds the notehead
/// origin of every item, and `placements` how it keeps clear of other voices.
pub fn layout_beams(
    staff: &Staff,
    items: Range<usize>,
    notehead_xs: &[f32],
    placements: &[Placement],
    center_y: f32,
) -> StaffBeams {
    let mut out = StaffBeams::default();
    let groups = beam_groups(staff);
    let tuplets = tuplets::groups(&staff.items).into_iter();
    // Under one beam from the first to the last note
    let (beamed, others): (Vec<_>, Vec<_>) = tuplets.partition(|t| {
        let ends = [t.items[0], t.items[t.items.len() - 1]];
        t.items.len() > 1
            && groups.iter().any(|g| ends.iter().all(|i| g.iter().any(|m| m.item_index == *i)))
    });
    let number = |t: tuplets::Group| (t.tuplet.actual, t.items);
    out.brackets = others.into_iter().filter(|t| items.contains(&t.items[0])).map(number).collect();
    let beamed: Vec<_> = beamed.into_iter().map(number).collect();
    for group in groups {
        if !items.contains(&group[0].item_index) {
            continue;
        }
        layout_group(&mut out, staff, &group, &beamed, notehead_xs, placements, center_y);
    }
    out
}

fn pos_range(notes: &[NoteEvent]) -> (i32, i32) {
    let min = notes.iter().map(|n| n.pos).min().unwrap_or(0);
    let max = notes.iter().map(|n| n.pos).max().unwrap_or(0);
    (min, max)
}

fn layout_group(
    out: &mut StaffBeams,
    staff: &Staff,
    group: &[Member],
    tuplets: &[(u8, Vec<usize>)],
    notehead_xs: &[f32],
    placements: &[Placement],
    center_y: f32,
) {
    let item = |m: &Member| &staff.items[m.item_index];
    let x_of = |m: &Member| notehead_xs[m.item_index];
    let first = &group[0];
    let last = &group[group.len() - 1];

    let ranges: Vec<(i32, i32)> = group.iter().map(|m| pos_range(item(m).notes())).collect();
    let lowest = ranges.iter().map(|r| r.0).min().unwrap_or(0);
    let highest = ranges.iter().map(|r| r.1).max().unwrap_or(0);
    // Grace notes always point up, so they read apart from the notes they lead into.
    let grace = item(first).is_grace();
    let scale = note_scale(item(first).notes());
    let up = grace || group
            .iter()
            .find_map(|m| placements[m.item_index].stem_up)
            .unwrap_or(lowest + highest < 0);
    // Direction from noteheads to beam, in canvas y.
    let dir = if up { -1.0 } else { 1.0 };

    // Noteheads nearest the beam decide its slant and how far out it must sit.
    let near_y: Vec<f32> = ranges
        .iter()
        .map(|&(min, max)| center_y - (if up { max } else { min }) as f32 * STEP_Y)
        .collect();

    let (x0, x1) = (x_of(first), x_of(last));
    let (y0, y1) = (near_y[0], near_y[near_y.len() - 1]);
    let outer_end = if up { y0.min(y1) } else { y0.max(y1) };
    let inner_note_sticks_out = near_y[1..near_y.len() - 1]
        .iter()
        .any(|&y| (y - outer_end) * dir > 0.0);
    let slope = if inner_note_sticks_out || x1 <= x0 {
        0.0
    } else {
        let limit = MAX_RISE.min((x1 - x0) * MAX_SLOPE);
        ((y1 - y0) * 0.5).clamp(-limit, limit) / (x1 - x0)
    };

    // Slide the beam outwards until every stem is long enough and rests under it are clear.
    let max_beams = group.iter().map(|m| item(m).beam_count()).max().unwrap_or(1);
    let stack_depth = (f32::from(max_beams - 1) * BEAM_PITCH + BEAM_THICKNESS) * scale;
    let stem_length = (STEM_LENGTH + f32::from(max_beams.saturating_sub(2)) * BEAM_PITCH) * scale;
    let note_limits = group
        .iter()
        .zip(&near_y)
        .map(|(m, &y)| (x_of(m), y + dir * stem_length));
    let rest_limits = (first.item_index..last.item_index)
        .filter(|&i| matches!(staff.items[i], StaffItem::Rest(_)))
        .map(|i| {
            let rest_y = center_y - placements[i].rest_steps as f32 * STEP_Y;
            (notehead_xs[i], rest_y + dir * (REST_HALF_HEIGHT + stack_depth))
        });
    let y_at_start = note_limits
        .chain(rest_limits)
        .map(|(x, y)| y - slope * (x - x0))
        .reduce(|a, b| if up { a.min(b) } else { a.max(b) })
        .unwrap_or(center_y);
    let beam_y = |x: f32| y_at_start + slope * (x - x0);

    for m in group {
        out.stems.insert(
            m.item_index,
            BeamedStem {
                up,
                // End inside the beam so a slanted edge never exposes the stem's corner.
                y_end: beam_y(x_of(m)) - dir * BEAM_THICKNESS * 0.5 * scale,
            },
        );
    }

    for level in 0..max_beams {
        let inset = dir * f32::from(level) * BEAM_PITCH * scale;
        let mut push = |xa: f32, xb: f32| {
            out.segments.push(BeamSegment {
                x1: xa,
                y1: beam_y(xa) - inset,
                x2: xb,
                y2: beam_y(xb) - inset,
                up,
                scale,
            })
        };
        let has_level = |i: usize| item(&group[i]).beam_count() > level;
        let mut i = 0;
        while i < group.len() {
            if !has_level(i) {
                i += 1;
                continue;
            }
            let start = i;
            while i + 1 < group.len() && has_level(i + 1) {
                i += 1;
            }
            let x = x_of(&group[start]);
            if i > start {
                push(x, x_of(&group[i]));
            } else if stub_points_right(&group[start], start, group.len(), level) {
                push(x, x + STUB_LENGTH * scale);
            } else {
                push(x - STUB_LENGTH * scale, x);
            }
            i += 1;
        }
    }

    for (number, items) in tuplets.iter().filter(|t| group.iter().any(|m| m.item_index == t.1[0])) {
        let x = (notehead_xs[items[0]] + notehead_xs[items[items.len() - 1]]) * 0.5;
        out.tuplets.push(TupletLabel { number: *number, x, y: beam_y(x), up });
    }
}

/// A lone short note gets a partial beam pointing at the note it completes a pair with.
fn stub_points_right(member: &Member, index: usize, group_len: usize, level: u8) -> bool {
    if index == 0 {
        return true;
    }
    if index == group_len - 1 {
        return false;
    }
    let level_ticks = (TICKS_PER_QUARTER / 2) >> level;
    member.tick % (level_ticks * 2) == 0
}

#[cfg(test)]
mod tests {
    #[test]
    fn grace_notes_beam_among_themselves() {
        let grace = |pos| {
            let mut item = note(DurationBase::Sixteenth, pos);
            if let StaffItem::Note(n) = &mut item {
                n.grace = true;
            }
            item
        };
        let mut staff = Score::new_starter().staves.remove(0);
        staff.items = vec![
            note(DurationBase::Eighth, 4),
            grace(5),
            grace(6),
            note(DurationBase::Eighth, 4),
        ];
        assert_eq!(beamed_items(&staff), vec![vec![0, 3], vec![1, 2]]);
        let beams = layout_beams(&staff, 0..4, &[0.0, 40.0, 55.0, 80.0], &[Placement::default(); 4], 100.0);
        assert!(beams.stems[&1].up && !beams.stems[&0].up);
    }

    use super::*;
    use crate::model::{Articulations, BarlineType, Score};

    fn note(base: DurationBase, pos: i32) -> StaffItem {
        StaffItem::Note(NoteEvent {
            pos,
            duration: Duration {
                base,
                ..Duration::default()
            },
            accidental: None,
            tie: false,
            slur: false,
            articulations: Articulations::default(),
            ..Default::default()
        })
    }

    fn eighth() -> StaffItem {
        note(DurationBase::Eighth, 0)
    }

    fn sixteenth() -> StaffItem {
        note(DurationBase::Sixteenth, 0)
    }

    fn quarter() -> StaffItem {
        note(DurationBase::Quarter, 0)
    }

    fn with_mode(mut item: StaffItem, mode: BeamMode) -> StaffItem {
        item.set_beam_mode(mode);
        item
    }

    fn with_duration(mut item: StaffItem, edit: impl Fn(&mut Duration)) -> StaffItem {
        if let StaffItem::Note(n) = &mut item {
            edit(&mut n.duration);
        }
        item
    }

    fn triplet(item: StaffItem) -> StaffItem {
        with_duration(item, |d| d.tuplet = Some(tuplets::Tuplet::TRIPLET))
    }

    fn bar() -> StaffItem {
        StaffItem::Barline(BarlineType::Single)
    }

    fn staff(num: u8, den: u8, items: Vec<StaffItem>) -> Staff {
        let mut staff = Score::new_starter().staves.remove(0);
        staff.items = vec![StaffItem::TimeSignature {
            numerator: num,
            denominator: den,
        }];
        staff.items.extend(items);
        staff
    }

    /// Groups as indices into `items`.
    fn groups(num: u8, den: u8, items: Vec<StaffItem>) -> Vec<Vec<usize>> {
        beam_groups(&staff(num, den, items))
            .iter()
            .map(|g| g.iter().map(|m| m.item_index - 1).collect())
            .collect()
    }

    fn layout(items: Vec<StaffItem>) -> StaffBeams {
        let staff = staff(4, 4, items);
        let xs: Vec<f32> = (0..staff.items.len()).map(|i| i as f32 * 40.0).collect();
        layout_beams(&staff, 0..staff.items.len(), &xs, &vec![Placement::default(); xs.len()], 100.0)
    }

    #[test]
    fn eighths_cross_two_beats_and_shorter_notes_do_not() {
        assert_eq!(
            groups(4, 4, vec![eighth(); 8]),
            vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]]
        );
        assert_eq!(groups(2, 4, vec![eighth(); 4]), vec![vec![0, 1, 2, 3]]);
        assert_eq!(groups(3, 4, vec![eighth(); 6]), vec![vec![0, 1, 2, 3, 4, 5]]);
        assert_eq!(
            groups(4, 4, vec![sixteenth(); 8]),
            vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]]
        );
    }

    #[test]
    fn shorter_notes_make_their_two_beats_follow_the_beat() {
        // Eighths and 16ths in the first half of the bar, only eighths in the second.
        let mut items = vec![eighth(), eighth()];
        items.extend(vec![sixteenth(); 4]);
        items.extend(vec![eighth(); 4]);
        assert_eq!(
            groups(4, 4, items),
            vec![vec![0, 1], vec![2, 3, 4, 5], vec![6, 7, 8, 9]]
        );
    }

    #[test]
    fn groups_compound_and_irregular_meters() {
        assert_eq!(
            groups(6, 8, vec![eighth(); 6]),
            vec![vec![0, 1, 2], vec![3, 4, 5]]
        );
        assert_eq!(
            groups(7, 8, vec![eighth(); 7]),
            vec![vec![0, 1], vec![2, 3], vec![4, 5, 6]]
        );
    }

    #[test]
    fn off_beat_notes_rests_and_barlines_split_groups() {
        // Syncopation: eighth, quarter, eighth
        assert!(groups(4, 4, vec![eighth(), quarter(), eighth()]).is_empty());
        let rest = StaffItem::Rest(Duration {
            base: DurationBase::Sixteenth,
            ..Duration::default()
        });
        assert!(groups(4, 4, vec![sixteenth(), rest, sixteenth()]).is_empty());
        assert!(groups(4, 4, vec![eighth(), bar(), eighth()]).is_empty());
    }

    #[test]
    fn pickup_counts_back_from_its_barline() {
        assert_eq!(
            groups(4, 4, vec![eighth(), eighth(), eighth(), bar()]),
            vec![vec![0, 1, 2]] // The last three eighths of a 4/4 bar
        );
        assert_eq!(
            groups(4, 4, [vec![eighth(); 5], vec![bar()]].concat()),
            vec![vec![1, 2, 3, 4]]
        );
    }

    #[test]
    fn triplets_fill_exactly_one_beat() {
        assert_eq!(
            groups(4, 4, vec![triplet(eighth()); 6]),
            vec![vec![0, 1, 2], vec![3, 4, 5]]
        );
        assert_eq!(layout(vec![triplet(eighth()); 6]).tuplets.len(), 2);
        // Joined into one beam, each triplet still keeps its own numeral.
        let mut joined = vec![triplet(eighth()); 6];
        joined[3].set_beam_mode(BeamMode::Join);
        assert_eq!(layout(joined).tuplets.len(), 2);
    }

    #[test]
    fn manual_modes_override_automatic_grouping() {
        let mut items = vec![eighth(); 8];
        items[4].set_beam_mode(BeamMode::Join);
        assert_eq!(groups(4, 4, items), vec![vec![0, 1, 2, 3, 4, 5, 6, 7]]);

        let mut items = vec![eighth(); 4];
        items[2].set_beam_mode(BeamMode::Break);
        assert_eq!(groups(4, 4, items), vec![vec![0, 1], vec![2, 3]]);

        let mut items = vec![sixteenth(); 4];
        items[2].set_beam_mode(BeamMode::Break);
        assert_eq!(groups(4, 4, items), vec![vec![0, 1], vec![2, 3]]);

        let mut items = vec![sixteenth(); 4];
        items[1].set_beam_mode(BeamMode::Flag);
        assert_eq!(groups(4, 4, items), vec![vec![2, 3]]);
    }

    #[test]
    fn join_crosses_rests_and_barlines_but_not_longer_notes() {
        let joined = with_mode(eighth(), BeamMode::Join);
        let rest = StaffItem::Rest(Duration {
            base: DurationBase::Eighth,
            ..Duration::default()
        });
        assert_eq!(
            groups(4, 4, vec![eighth(), rest, joined.clone()]),
            vec![vec![0, 2]]
        );
        assert_eq!(
            groups(4, 4, vec![eighth(), bar(), joined.clone()]),
            vec![vec![0, 2]]
        );
        assert!(groups(4, 4, vec![eighth(), quarter(), joined.clone()]).is_empty());
        assert!(groups(4, 4, vec![joined]).is_empty());
    }

    #[test]
    fn dotted_eighth_sixteenth_gets_a_stub_pointing_left() {
        let dotted = with_duration(eighth(), |d| d.dots = 1);
        let beams = layout(vec![dotted, sixteenth()]);
        assert_eq!(beams.segments.len(), 2);
        let (full, stub) = (beams.segments[0], beams.segments[1]);
        assert_eq!((full.x1, full.x2), (40.0, 80.0));
        assert_eq!((stub.x1, stub.x2), (80.0 - STUB_LENGTH, 80.0));
        assert!(!stub.up && stub.y1 < full.y1); // Stacked towards the noteheads
    }

    #[test]
    fn group_shares_stem_direction_and_minimum_length() {
        let beams = layout(vec![
            note(DurationBase::Sixteenth, -8),
            note(DurationBase::Sixteenth, 1),
            note(DurationBase::Sixteenth, 3),
            note(DurationBase::Sixteenth, -2),
        ]);
        for (index, pos) in [(1, -8), (2, 1), (3, 3), (4, -2)] {
            let stem = beams.stems[&index];
            assert!(stem.up);
            let length = (100.0 - pos as f32 * STEP_Y) - stem.y_end;
            assert!(length >= STEM_LENGTH - BEAM_THICKNESS * 0.5 - 0.01);
        }
        // An inner note above both ends keeps the beam level.
        assert_eq!(beams.segments[0].y1, beams.segments[0].y2);
    }
}
