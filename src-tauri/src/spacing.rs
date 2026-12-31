//! Horizontal spacing of a system, and which bars hold the wrong number of beats.
//!
//! All staves share one timeline: whatever starts on the same beat gets the same x. Barlines
//! follow the same rule, so they line up exactly when the staves agree on how many beats came
//! before them.

use std::iter::Peekable;
use std::vec::IntoIter;

use crate::beaming::{item_ticks, Meter};
use crate::dynamics::{level_rooms, LevelRoom};
use crate::layout::head_center;
use crate::lyrics::LyricRoom;
use crate::model::{Duration, DurationBase, Staff, StaffItem};
use crate::multi_rests;
use crate::signatures::items_for_spacing;

pub const BARLINE_ADVANCE: f32 = 26.0;
/// Least distance between two different moments, even when they are on different staves.
const MIN_MOMENT_GAP: f32 = 14.0;

/// One staff's progress through `system_item_xs`.
struct Lane<'a> {
    items: &'a [StaffItem],
    xs: Vec<f32>,
    /// Musical time at which the next item starts.
    tick: u32,
    /// Where the staff's own content ends so far.
    end_x: f32,
    lyrics: LyricRoom,
    levels: Peekable<IntoIter<LevelRoom>>,
    /// Where the last dynamic ends.
    level_end: f32,
    done: bool,
}

impl<'a> Lane<'a> {
    /// Upcoming items that take no musical time: clefs, signatures, barlines, markings.
    fn untimed(&self) -> &'a [StaffItem] {
        let rest = &self.items[self.xs.len()..];
        let len = rest.iter().take_while(|i| item_ticks(i) == 0).count();
        &rest[..len]
    }

    /// Places untimed items side by side from `x` and returns where they end.
    fn place(&mut self, items: &[StaffItem], mut x: f32) -> f32 {
        for item in items {
            self.xs.push(x);
            x += item_advance(item);
        }
        x
    }

    /// Least x of the note or trailing slot at `index`, for its dynamic to clear the one before.
    fn earliest_for_level(&mut self, index: usize) -> f32 {
        while self.levels.next_if(|room| room.owner < index).is_some() {}
        match self.levels.peek().filter(|room| room.owner == index) {
            Some(room) => {
                let center = head_center(self.items.get(index), 0.0);
                self.level_end + room.gap + room.width * 0.5 - center
            }
            None => f32::MIN,
        }
    }

    fn place_level(&mut self, index: usize, x: f32) {
        if let Some(room) = self.levels.next_if(|room| room.owner == index) {
            self.level_end = head_center(self.items.get(index), x) + room.width * 0.5;
        }
    }
}

fn width(items: &[StaffItem]) -> f32 {
    items.iter().map(item_advance).sum()
}

/// X position of every item on every staff, plus one trailing insertion slot per staff.
pub fn system_item_xs(staves: &[Staff], start_x: f32) -> Vec<Vec<f32>> {
    let measured: Vec<Vec<StaffItem>> = staves.iter().map(items_for_spacing).collect();
    let mut lanes: Vec<Lane> = measured
        .iter()
        .map(|items| Lane {
            items,
            xs: Vec::with_capacity(items.len() + 1),
            tick: 0,
            end_x: start_x,
            lyrics: LyricRoom::default(),
            levels: level_rooms(items).into_iter().peekable(),
            level_end: f32::MIN,
            done: false,
        })
        .collect();

    let mut earliest_x = start_x;
    while let Some(tick) = lanes.iter().filter(|l| !l.done).map(|l| l.tick).min() {
        let mut now: Vec<&mut Lane> = lanes
            .iter_mut()
            .filter(|l| !l.done && l.tick == tick)
            .collect();
        let mut x = now.iter().map(|l| l.end_x).fold(earliest_x, f32::max);

        // Untimed items of each staff, cut into the parts before, between and after barlines.
        let parts: Vec<Vec<&[StaffItem]>> = now
            .iter()
            .map(|l| l.untimed().split(is_barline).collect())
            .collect();
        let barlines = parts.iter().map(|p| p.len() - 1).max().unwrap_or(0);
        let start = x;
        for bar in 0..barlines {
            let has_bar = |p: &Vec<&[StaffItem]>| p.len() - 1 > bar;
            let bar_x = parts
                .iter()
                .filter(|p| has_bar(p))
                .map(|p| x + width(p[bar]))
                .fold(x, f32::max);
            for (lane, p) in now.iter_mut().zip(&parts).filter(|(_, p)| has_bar(p)) {
                lane.place(p[bar], x);
                lane.xs.push(bar_x);
                lane.end_x = bar_x + BARLINE_ADVANCE;
            }
            x = bar_x + BARLINE_ADVANCE;
        }

        // Then every note, rest or trailing slot that starts on this beat.
        let own_start = |lane: &Lane, p: &[&[StaffItem]]| {
            if p.len() > 1 { lane.end_x } else { start }
        };
        for (lane, p) in now.iter_mut().zip(&parts) {
            let tail = p[p.len() - 1];
            x = x.max(own_start(lane, p) + width(tail));
            let index = lane.xs.len() + tail.len();
            x = x.max(lane.earliest_for_level(index));
            if let Some(item) = lane.items.get(index) {
                x = x.max(lane.lyrics.earliest_x(item));
            }
        }
        for (lane, p) in now.iter_mut().zip(&parts) {
            let tail = p[p.len() - 1];
            // In mid-bar, markings sit right before their note; after a barline, next to it.
            let from = if p.len() > 1 || tick == 0 {
                own_start(lane, p)
            } else {
                x - width(tail)
            };
            // Grace notes go right before what they lead into, even then.
            let graces = tail.iter().rev().take_while(|i| i.is_grace()).count();
            let (marks, graces) = tail.split_at(tail.len() - graces);
            let marks_end = lane.place(marks, from);
            lane.place(graces, marks_end.max(x - width(graces)));
            lane.place_level(lane.xs.len(), x);
            let item = lane.items.get(lane.xs.len());
            lane.xs.push(x);
            match item {
                Some(item) => {
                    lane.lyrics.place(item, x);
                    lane.end_x = x + item_advance(item);
                    lane.tick += item_ticks(item);
                }
                None => lane.done = true,
            }
        }
        earliest_x = x + MIN_MOMENT_GAP;
    }
    lanes.into_iter().map(|l| l.xs).collect()
}

/// Bars whose beats don't add up to the time signature, each given as the index of the barline
/// that opens it (`None` for the first bar). A last bar without a closing barline is still being
/// entered, so it only counts once it is too long.
pub fn miscounted_bars(staff: &Staff) -> Vec<Option<usize>> {
    let mut out = Vec::new();
    let mut measure = Meter::new(4, 4).measure;
    let mut opened_by = None;
    let mut ticks = 0;
    for (index, item) in staff.items.iter().enumerate() {
        match item {
            StaffItem::TimeSignature {
                numerator,
                denominator,
            } => measure = Meter::new(*numerator, *denominator).measure,
            StaffItem::Barline(_) => {
                if ticks != measure {
                    out.push(opened_by);
                }
                opened_by = Some(index);
                ticks = 0;
            }
            _ => ticks += item_ticks(item) / u32::from(item.multi_rest().unwrap_or(1)),
        }
    }
    if ticks > measure {
        out.push(opened_by);
    }
    out
}

fn is_barline(item: &StaffItem) -> bool {
    matches!(item, StaffItem::Barline(_))
}

pub(crate) fn item_advance(item: &StaffItem) -> f32 {
    match item {
        _ if item.is_grace() => grace_head_offset(item) + 20.0,
        StaffItem::Clef(_) => 48.0,
        StaffItem::KeySignature(fifths) => {
            if *fifths == 0 {
                0.0
            } else {
                (fifths.unsigned_abs().min(7) as f32) * 11.0 + 12.0
            }
        }
        StaffItem::TimeSignature { .. } => 34.0,
        StaffItem::Barline(_) => BARLINE_ADVANCE,
        StaffItem::Note(n) => note_spacing(n.duration),
        StaffItem::Chord(notes) => notes
            .first()
            .map(|n| note_spacing(n.duration))
            .unwrap_or(42.0),
        _ if item.multi_rest().is_some() => multi_rests::LENGTH + multi_rests::GAP,
        StaffItem::Rest(d) | StaffItem::Space(d) => note_spacing(*d),
        StaffItem::Tempo(_) => 14.0,
        StaffItem::Ending(_)
        | StaffItem::Dynamic(_)
        | StaffItem::Text(_)
        | StaffItem::Fermata
        | StaffItem::LineBreak
        | StaffItem::Rehearsal(_) => 0.0,
        StaffItem::Flow(_) => 14.0,
    }
}

/// Distance from a grace note's x to its notehead, leaving room for an accidental.
pub(crate) fn grace_head_offset(item: &StaffItem) -> f32 {
    if item.notes().iter().any(|n| n.accidental.is_some()) {
        11.0
    } else {
        2.0
    }
}

fn note_spacing(dur: Duration) -> f32 {
    match dur.base {
        DurationBase::Whole => 72.0,
        DurationBase::Half => 56.0,
        DurationBase::Quarter => 44.0,
        DurationBase::Eighth => 38.0,
        DurationBase::Sixteenth => 34.0,
        DurationBase::ThirtySecond => 32.0,
        DurationBase::SixtyFourth => 30.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{BarlineType, ClefType, DynamicMarking, NoteEvent, Score};
    use DurationBase::{Eighth, Half, Quarter, Sixteenth, Whole};

    const BAR: StaffItem = StaffItem::Barline(BarlineType::Single);

    fn rests(count: usize, base: DurationBase) -> Vec<StaffItem> {
        let rest = StaffItem::Rest(Duration {
            base,
            ..Default::default()
        });
        vec![rest; count]
    }

    /// A 4/4 staff whose first three items are its clef, key and time signature.
    fn staff(parts: &[Vec<StaffItem>]) -> Staff {
        let mut staff = Score::new_starter().staves.remove(0);
        staff.items.extend(parts.concat());
        staff
    }

    fn barline_xs(staff: &Staff, xs: &[f32]) -> Vec<f32> {
        let items = staff.items.iter().zip(xs);
        items.filter(|(i, _)| is_barline(i)).map(|(_, x)| *x).collect()
    }

    /// Every position is filled in, in order, with room for each item.
    fn assert_no_overlap(staves: &[Staff], xs: &[Vec<f32>]) {
        for (staff, xs) in staves.iter().zip(xs) {
            assert_eq!(xs.len(), staff.items.len() + 1);
            for (i, item) in staff.items.iter().enumerate() {
                assert!(xs[i] + item_advance(item) <= xs[i + 1] + 0.01, "item {i}");
            }
        }
    }

    #[test]
    fn notes_on_the_same_beat_line_up() {
        let staves = [
            staff(&[rests(4, Sixteenth), rests(2, Eighth)]),
            staff(&[rests(4, Eighth)]),
        ];
        let xs = system_item_xs(&staves, 64.0);
        assert_no_overlap(&staves, &xs);
        assert_eq!(xs[1][3], xs[0][3]); // beat 1
        assert_eq!(xs[1][4], xs[0][5]); // second eighth = third sixteenth
        assert_eq!(xs[1][5], xs[0][7]); // beat 2
        assert_eq!(xs[1][6], xs[0][8]);
    }

    #[test]
    fn barlines_line_up_when_beats_match() {
        let mut staves = [
            staff(&[rests(8, Eighth), vec![BAR], rests(1, Whole), vec![BAR]]),
            staff(&[rests(1, Whole), vec![BAR], rests(4, Quarter), vec![BAR]]),
            staff(&[rests(4, Quarter), vec![BAR], rests(8, Eighth), vec![BAR]]),
        ];
        staves[1].items[1] = StaffItem::KeySignature(-5);
        let xs = system_item_xs(&staves, 64.0);
        assert_no_overlap(&staves, &xs);
        let expected = barline_xs(&staves[0], &xs[0]);
        assert_eq!(barline_xs(&staves[1], &xs[1]), expected);
        assert_eq!(barline_xs(&staves[2], &xs[2]), expected);
    }

    #[test]
    fn barlines_stay_apart_until_beats_match_again() {
        let staves = [
            staff(&[rests(4, Quarter), vec![BAR], rests(4, Quarter), vec![BAR]]),
            staff(&[rests(3, Quarter), vec![BAR], rests(5, Quarter), vec![BAR]]),
        ];
        let xs = system_item_xs(&staves, 64.0);
        assert_no_overlap(&staves, &xs);
        let (top, bottom) = (barline_xs(&staves[0], &xs[0]), barline_xs(&staves[1], &xs[1]));
        assert!(bottom[0] < top[0]);
        assert_eq!(bottom[1], top[1]);
        // The fourth beat still lines up, although only one staff has a barline before it.
        assert_eq!(xs[0][6], xs[1][7]);
    }

    #[test]
    fn markings_and_mid_bar_clefs_keep_notes_aligned() {
        let marks = vec![
            StaffItem::Clef(ClefType::Bass),
            StaffItem::Dynamic(DynamicMarking::P),
        ];
        let staves = [
            staff(&[rests(1, Half), marks.clone(), rests(1, Half), vec![BAR], marks, rests(1, Whole)]),
            staff(&[rests(8, Eighth), vec![BAR, BAR], rests(1, Whole)]),
            staff(&[]),
        ];
        let xs = system_item_xs(&staves, 64.0);
        assert_no_overlap(&staves, &xs);
        assert_eq!(xs[0][6], xs[1][7]); // beat 3
        assert_eq!(xs[0][7], xs[1][11]); // barline
        assert_eq!(xs[0][10], xs[1][13]); // next downbeat
        assert_eq!(xs[2][3], xs[0][3]); // an empty staff waits on beat 1
    }

    #[test]
    fn grace_notes_stand_right_before_their_note() {
        let grace = StaffItem::Note(NoteEvent { grace: true, ..Default::default() });
        let wide = vec![StaffItem::Clef(ClefType::Alto)];
        let staves = [
            staff(&[rests(1, Whole), vec![BAR, grace.clone(), grace], rests(1, Whole)]),
            staff(&[rests(1, Whole), vec![BAR], wide, rests(1, Whole)]),
        ];
        let xs = system_item_xs(&staves, 64.0);
        assert_no_overlap(&staves, &xs);
        assert_eq!(xs[0][7], xs[1][6]); // the downbeats still line up
        assert_eq!(xs[0][7] - xs[0][6], item_advance(&staves[0].items[6]));
        assert!(miscounted_bars(&staves[0]).is_empty());
    }

    #[test]
    fn different_rhythms_never_run_backwards() {
        let mut triplets = rests(3, Eighth);
        for item in &mut triplets {
            if let StaffItem::Rest(d) = item {
                d.tuplet = Some(crate::tuplets::Tuplet::TRIPLET);
            }
        }
        let clef = vec![StaffItem::Clef(ClefType::Bass)];
        let staves = [
            staff(&[triplets, rests(1, Quarter)]),
            staff(&[rests(1, Sixteenth), clef, rests(3, Sixteenth), rests(1, Quarter)]),
        ];
        let xs = system_item_xs(&staves, 64.0);
        assert_no_overlap(&staves, &xs);
        assert!(xs[1][5] < xs[0][4]); // 1/4 of the beat comes before 1/3 of it
        assert_eq!(xs[0][6], xs[1][8]);
    }

    #[test]
    fn miscounted_bars_are_found_per_staff() {
        let four = rests(4, Quarter);
        let staff = staff(&[
            four.clone(),
            vec![BAR],
            rests(3, Quarter), // too short, opened by item 7
            vec![BAR],
            rests(5, Quarter), // too long, opened by item 11
            vec![BAR],
            vec![StaffItem::TimeSignature { numerator: 3, denominator: 4 }],
            rests(3, Quarter),
            vec![BAR],
            rests(2, Quarter), // unfinished
        ]);
        assert_eq!(miscounted_bars(&staff), vec![Some(7), Some(11)]);
        let mut first = super::tests::staff(&[rests(3, Quarter), vec![BAR]]);
        assert_eq!(miscounted_bars(&first), vec![None]);
        first.items.extend(rests(5, Quarter)); // open, but already too long
        assert_eq!(miscounted_bars(&first), vec![None, Some(6)]);
        assert!(miscounted_bars(&super::tests::staff(&[four])).is_empty());
    }
}
