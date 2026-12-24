//! Beam grouping and geometry.
//!
//! Grouping walks a staff's flat item stream and decides which notes share a beam: by beat of the
//! active time signature, unless a note carries a manual `BeamMode`. Geometry then fits one
//! straight beam per group. Both are pure functions, so `layout.rs` only draws the result.

use std::collections::HashMap;
use std::ops::Range;

use crate::layout::{STAFF_LINE_SPACING, STEP_Y};
use crate::model::{BeamMode, Duration, DurationBase, NoteEvent, Staff, StaffItem};
use crate::voices::Placement;

/// Ticks per quarter note. The smallest value that keeps every supported duration
/// (down to a double-dotted triplet 64th) a whole number.
const TICKS_PER_QUARTER: u32 = 192;
const TICKS_PER_WHOLE: u32 = TICKS_PER_QUARTER * 4;

pub const BEAM_THICKNESS: f32 = STAFF_LINE_SPACING * 0.5;
/// Distance between the outer edges of neighbouring beams in a stack.
const BEAM_PITCH: f32 = STAFF_LINE_SPACING * 0.75;
const STEM_LENGTH: f32 = STAFF_LINE_SPACING * 3.5;
const STUB_LENGTH: f32 = STAFF_LINE_SPACING;
const MAX_RISE: f32 = STAFF_LINE_SPACING;
const MAX_SLOPE: f32 = 0.25;
/// Size of a grace note relative to a normal one.
pub const GRACE_SCALE: f32 = 0.6;
/// How far a rest reaches from the staff's center line.
const REST_HALF_HEIGHT: f32 = STAFF_LINE_SPACING * 1.75;

fn duration_ticks(dur: Duration) -> u32 {
    let base = base_ticks(dur.base);
    let dotted = match dur.dots {
        0 => base,
        1 => base * 3 / 2,
        _ => base * 7 / 4,
    };
    if dur.triplet {
        dotted * 2 / 3
    } else {
        dotted
    }
}

fn base_ticks(base: DurationBase) -> u32 {
    match base {
        DurationBase::Whole => TICKS_PER_WHOLE,
        DurationBase::Half => TICKS_PER_WHOLE / 2,
        DurationBase::Quarter => TICKS_PER_QUARTER,
        DurationBase::Eighth => TICKS_PER_QUARTER / 2,
        DurationBase::Sixteenth => TICKS_PER_QUARTER / 4,
        DurationBase::ThirtySecond => TICKS_PER_QUARTER / 8,
        DurationBase::SixtyFourth => TICKS_PER_QUARTER / 16,
    }
}

/// Musical length of an item; 0 for everything but rests, notes and chords, and for grace notes.
pub(crate) fn item_ticks(item: &StaffItem) -> u32 {
    match item {
        StaffItem::Rest(d) => duration_ticks(*d),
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
        } else if num % 2 == 0 {
            vec![2; (num / 2) as usize]
        } else if num == 1 {
            vec![1]
        } else {
            // 5/8 = 2+3, 7/8 = 2+2+3
            let mut beats = vec![2; ((num - 3) / 2) as usize];
            beats.push(3);
            beats
        };

        let mut end = 0;
        let beat_ends = beats
            .iter()
            .map(|b| {
                end += b * unit;
                end
            })
            .collect();
        Self {
            measure: end,
            beat_ends,
        }
    }

    /// Number of the beat containing `tick`, counting on through an overfull measure so that
    /// notes typed before their barlines still group by beat.
    fn beat_at(&self, tick: u32) -> u32 {
        let within = tick % self.measure;
        let beat = self.beat_ends.iter().take_while(|&&end| end <= within).count() as u32;
        (tick / self.measure) * self.beat_ends.len() as u32 + beat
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

/// Groups of two or more notes that share a beam, in staff order.
fn beam_groups(staff: &Staff) -> Vec<Vec<Member>> {
    let mut groups: Vec<Vec<Member>> = Vec::new();
    // Grace notes beam among themselves and leave the beams around them alone.
    let mut grace_groups: Vec<Vec<Member>> = Vec::new();
    let mut meter = Meter::new(4, 4);
    let mut tick = 0;
    let mut first_measure = true;

    // Beat of the previous note, while automatic beaming may still continue from it.
    let mut auto_beat: Option<u32> = None;
    // Whether the last group may still be extended by a manual join.
    let mut joinable = false;

    for (item_index, item) in staff.items.iter().enumerate() {
        match item {
            StaffItem::TimeSignature {
                numerator,
                denominator,
            } => {
                meter = Meter::new(*numerator, *denominator);
                tick = 0;
                auto_beat = None;
                if first_measure {
                    tick = pickup_offset(&staff.items[item_index + 1..], &meter);
                }
            }
            StaffItem::Barline(_) => {
                tick = 0;
                auto_beat = None;
                first_measure = false;
            }
            StaffItem::Rest(_) => auto_beat = None,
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
                    auto_beat = None;
                    joinable = false;
                } else {
                    let beat = meter.beat_at(tick);
                    let connect = match mode {
                        BeamMode::Join => joinable,
                        BeamMode::Auto => auto_beat == Some(beat),
                        BeamMode::Break | BeamMode::Flag => false,
                    };
                    let member = Member { item_index, tick };
                    match groups.last_mut() {
                        Some(group) if connect => group.push(member),
                        _ => groups.push(vec![member]),
                    }
                    auto_beat = Some(beat);
                    joinable = true;
                }
            }
            _ => {}
        }
        tick += item_ticks(item);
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

/// Triplet numeral centered over a beam.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TripletLabel {
    pub x: f32,
    pub y: f32,
    pub up: bool,
}

#[derive(Debug, Default)]
pub struct StaffBeams {
    /// Stems of beamed notes, by item index. Notes missing here keep their own stem and flag.
    pub stems: HashMap<usize, BeamedStem>,
    pub segments: Vec<BeamSegment>,
    pub triplets: Vec<TripletLabel>,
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
    for group in beam_groups(staff) {
        if !items.contains(&group[0].item_index) {
            continue;
        }
        layout_group(&mut out, staff, &group, notehead_xs, placements, center_y);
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
    let scale = if grace { GRACE_SCALE } else { 1.0 };
    let up = grace || placements[first.item_index].stem_up.unwrap_or(lowest + highest < 0);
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

    // One numeral per complete triplet: its length is a plain, non-triplet duration again.
    let plain = base_ticks(DurationBase::SixtyFourth);
    let mut start: Option<usize> = None;
    let mut total = 0;
    for (i, m) in group.iter().enumerate() {
        if !item(m).notes()[0].duration.triplet {
            continue;
        }
        let from = *start.get_or_insert(i);
        total += item_ticks(item(m));
        let run_ends = group
            .get(i + 1)
            .map_or(true, |next| !item(next).notes()[0].duration.triplet);
        if run_ends || total % plain == 0 {
            let x = (x_of(&group[from]) + x_of(m)) * 0.5;
            out.triplets.push(TripletLabel {
                x,
                y: beam_y(x),
                up,
            });
            start = None;
            total = 0;
        }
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
    let level_ticks = base_ticks(DurationBase::Eighth) >> level;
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
        with_duration(item, |d| d.triplet = true)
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
    fn groups_by_beat_in_simple_meter() {
        assert_eq!(
            groups(4, 4, vec![eighth(); 8]),
            vec![vec![0, 1], vec![2, 3], vec![4, 5], vec![6, 7]]
        );
        assert_eq!(
            groups(4, 4, vec![sixteenth(); 8]),
            vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]]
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
            vec![vec![1, 2]]
        );
    }

    #[test]
    fn triplets_fill_exactly_one_beat() {
        assert_eq!(
            groups(4, 4, vec![triplet(eighth()); 6]),
            vec![vec![0, 1, 2], vec![3, 4, 5]]
        );
        assert_eq!(layout(vec![triplet(eighth()); 6]).triplets.len(), 2);
        // Joined into one beam, each triplet still keeps its own numeral.
        let mut joined = vec![triplet(eighth()); 6];
        joined[3].set_beam_mode(BeamMode::Join);
        assert_eq!(layout(joined).triplets.len(), 2);
    }

    #[test]
    fn manual_modes_override_automatic_grouping() {
        let mut items = vec![eighth(); 4];
        items[2].set_beam_mode(BeamMode::Join);
        assert_eq!(groups(4, 4, items), vec![vec![0, 1, 2, 3]]);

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
