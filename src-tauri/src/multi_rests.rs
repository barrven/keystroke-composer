//! Multi-measure rests: bars in a row in which every staff rests are drawn as one thick bar with
//! their number above it.
//!
//! The score always holds the single bars, each with its whole rest, so bar numbers, playback and
//! files need nothing special. `collapse` makes a copy to draw, in which one rest with
//! `Duration::bars` takes the place of the others and of the barlines between them. A part has
//! more of these rests than the full score, because fewer staves have to rest.
//!
//! In the editor a rest opens up into its bars while the cursor is inside it, so that they can be
//! changed. `EditorState::view` is the editor as it looks on the page, for whatever goes by
//! positions there.

use std::collections::BTreeSet;
use std::ops::Range;

use crate::arrange::Element;
use crate::bar_rests::bar_rest;
use crate::beaming::item_ticks;
use crate::endings::new_barline;
use crate::editor::{Cursor, EditorCommand, EditorState};
use crate::hairpins::{item_before, skip_marks, takes_no_place};
use crate::layout::{build_playhead, LayoutScene, Labeled, NameLabel, PlayheadTrack};
use crate::model::{BarlineType, Duration, DurationBase, Score, Staff, StaffItem};
use crate::playback::Timeline;
use crate::rehearsal;
use crate::selection::Extent;
use crate::voices::{group, shares_staff};

/// Most bars that can be entered at once.
pub const MAX_BARS: u16 = 200;
/// Length of the thick bar where nothing stretches it.
pub(crate) const LENGTH: f32 = 102.0;
/// From there to the place of the barline, which leaves as much room as on the other side.
pub(crate) const GAP: f32 = 10.0;
/// How far the number reaches out of the staff.
pub(crate) const NUMBER_ROOM: f32 = 34.0;

/// Bars that are drawn as one rest.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MultiRest {
    /// When it starts, in ticks.
    pub tick: u32,
    pub bars: u16,
    /// The first and last rest on each staff; `None` where the staff has ended before.
    pub rests: Vec<Option<(usize, usize)>>,
}

/// A bar on one staff with nothing but a whole rest to play.
struct RestBar {
    ticks: Range<u32>,
    /// Which of the staff's bars it is.
    number: usize,
    rest: usize,
    starts_afresh: bool,
    ends_here: bool,
}

/// Whether something at the start of a bar has to show, so that a rest can't go on into it.
/// `before` is everything between the barline and the bar's own rest.
fn starts_afresh(before: &[StaffItem]) -> bool {
    !before.is_empty()
}

/// The same for the end of a bar, from its rest to its barline.
fn ends_here(after: &[StaffItem], barline: Option<&StaffItem>) -> bool {
    !after.is_empty() || barline != Some(&StaffItem::Barline(BarlineType::Single))
}

fn rest_bars(staff: &Staff, shares_lines: bool) -> Vec<RestBar> {
    let items = &staff.items;
    let mut bars = Vec::new();
    let (mut start, mut tick) = (0, 0);
    for number in 0.. {
        let len = items[start..].iter().position(|i| matches!(i, StaffItem::Barline(_)));
        let end = len.map_or(items.len(), |len| start + len);
        let bar = &items[start..end];
        let ticks = tick..tick + bar.iter().map(item_ticks).sum::<u32>();
        let is_whole = |d: &Duration| d.bars == 1 && Duration { fills_bar: None, ..*d } == bar_rest((4, 4));
        let is_rest = |i: &StaffItem| match i {
            StaffItem::Rest(d) => is_whole(d),
            // In the first voice it is there to print nothing.
            StaffItem::Space(d) => shares_lines && is_whole(d),
            _ => false,
        };
        let others = |i: &StaffItem| {
            // An ending may be over after its first bar, and a fermata holds only one.
            item_ticks(i) > 0 || !i.notes().is_empty() || matches!(i, StaffItem::Ending(_))
        };
        if let Some(rest) = bar.iter().position(is_rest) {
            let (before, after) = (&bar[..rest], &bar[rest + 1..]);
            if !before.iter().chain(after).any(others) && !after.contains(&StaffItem::Fermata) {
                bars.push(RestBar {
                    ticks: ticks.clone(),
                    number,
                    rest: start + rest,
                    starts_afresh: starts_afresh(before),
                    ends_here: ends_here(after, items.get(end)),
                });
            }
        }
        tick = ticks.end;
        start = end + 1;
        if len.is_none() {
            break;
        }
    }
    bars
}

/// All rests of two bars or more that the staves have in common.
pub(crate) fn find(staves: &[Staff]) -> Vec<MultiRest> {
    let lanes: Vec<Vec<RestBar>> =
        staves.iter().enumerate().map(|(i, s)| rest_bars(s, shares_staff(staves, i))).collect();
    let ends: Vec<u32> = staves.iter().map(|s| s.items.iter().map(item_ticks).sum()).collect();
    let places: BTreeSet<(u32, u32)> =
        lanes.iter().flatten().map(|b| (b.ticks.start, b.ticks.end)).collect();

    let mut found: Vec<MultiRest> = Vec::new();
    let mut previous: Option<Vec<Option<&RestBar>>> = None;
    for (start, end) in places {
        let here: Option<Vec<Option<&RestBar>>> = (lanes.iter().zip(&ends))
            .map(|(lane, &lane_end)| {
                let at = lane.binary_search_by_key(&start, |b| b.ticks.start);
                match at.ok().map(|i| &lane[i]).filter(|b| b.ticks.end == end) {
                    Some(bar) => Some(Some(bar)),
                    None => (lane_end <= start).then_some(None),
                }
            })
            .collect();
        let Some(here) = here else {
            previous = None;
            continue;
        };
        let goes_on = previous.is_some_and(|previous| {
            previous.iter().zip(&here).all(|pair| match pair {
                (Some(a), Some(b)) => b.number == a.number + 1 && !a.ends_here && !b.starts_afresh,
                (None, None) => true,
                _ => false,
            })
        });
        match found.last_mut().filter(|_| goes_on) {
            Some(rest) => {
                rest.bars += 1;
                for (range, bar) in rest.rests.iter_mut().zip(&here) {
                    if let (Some(range), Some(bar)) = (range, bar) {
                        range.1 = bar.rest;
                    }
                }
            }
            None => found.push(MultiRest {
                tick: start,
                bars: 1,
                rests: here.iter().map(|b| b.map(|b| (b.rest, b.rest))).collect(),
            }),
        }
        previous = Some(here);
    }
    found.retain(|r| r.bars > 1);
    found
}

/// Which items of the score are left in a collapsed copy.
pub(crate) struct Kept {
    /// For every staff the index in the score of each item, and of the end.
    indices: Vec<Vec<usize>>,
}

impl Kept {
    fn in_score(&self, staff: usize, index: usize) -> usize {
        let indices = &self.indices[staff];
        indices[index.min(indices.len() - 1)]
    }

    /// Items that were left out go by what comes after them.
    fn in_copy(&self, staff: usize, index: usize) -> usize {
        let indices = &self.indices[staff];
        indices.partition_point(|&i| i < index).min(indices.len() - 1)
    }
}

/// A copy of the staves with these rests drawn together.
fn collapse_rests(staves: &[Staff], rests: &[MultiRest]) -> (Vec<Staff>, Kept) {
    let mut indices = Vec::new();
    let copies = staves.iter().enumerate().map(|(s, staff)| {
        let mut items = Vec::with_capacity(staff.items.len());
        let mut kept = Vec::with_capacity(staff.items.len() + 1);
        let mut from = 0;
        for (rest, (first, last)) in rests.iter().filter_map(|r| Some((r, r.rests[s]?))) {
            items.extend_from_slice(&staff.items[from..=first]);
            kept.extend(from..=first);
            if let Some(StaffItem::Rest(d) | StaffItem::Space(d)) = items.last_mut() {
                d.bars = rest.bars;
            }
            from = last + 1;
        }
        items.extend_from_slice(&staff.items[from..]);
        kept.extend(from..=staff.items.len());
        let layout = staff.layout.with_places(|index| kept.binary_search(&index).ok());
        indices.push(kept);
        Staff {
            name: staff.name.clone(),
            instrument: staff.instrument.clone(),
            transposition: staff.transposition,
            voice: staff.voice,
            joined: staff.joined,
            layout,
            items,
        }
    });
    let copies = copies.collect();
    (copies, Kept { indices })
}

/// The score as it is printed.
pub(crate) fn collapse(score: &Score) -> Score {
    Score {
        metadata: score.metadata.clone(),
        staves: collapse_rests(&score.staves, &find(&score.staves)).0,
        tempo_map: score.tempo_map.clone(),
    }
}

/// Whether a cursor before the item at `index` is between the bars of a rest.
fn is_inside(rest: &MultiRest, staff: usize, index: usize) -> bool {
    rest.rests[staff].is_some_and(|(first, last)| first < index && index <= last)
}

/// Commands that go by places on the page, or for which such a rest is a single bar.
pub(crate) fn goes_by_view(cmd: &EditorCommand) -> bool {
    use EditorCommand::*;
    goes_by_point(cmd)
        || matches!(
            cmd,
            JumpMeasureLeft | JumpMeasureRight | Extend { to: Extent::BarLeft | Extent::BarRight }
        )
}

pub(crate) fn goes_by_point(cmd: &EditorCommand) -> bool {
    use EditorCommand::*;
    matches!(cmd, PointAt { .. } | HighlightAt { .. } | SelectArea { .. } | EditLyricAt { .. })
}

impl EditorState {
    fn closed_rests(&self) -> Vec<MultiRest> {
        let mut rests = find(&self.score.staves);
        rests.retain(|r| !self.open_rests.contains(&r.tick));
        rests
    }

    /// Opens the rests that the cursor or an end of the selection is in, and closes the others.
    /// The mouse leaves them as they are, or the page would move away under it.
    pub(crate) fn update_open_rests(&mut self, after: &EditorCommand) {
        if goes_by_point(after) {
            return;
        }
        if let Some((mut view, _)) = self.shown_view() {
            view.update_open_rests(after);
            self.open_rests = view.open_rests;
            return;
        }
        let mut places = vec![(self.cursor.staff_index, self.cursor.item_index)];
        if let Some(selection) = &self.selection {
            places.extend(selection.ends());
        }
        let is_open = |r: &MultiRest| places.iter().any(|&(staff, index)| is_inside(r, staff, index));
        let rests = find(&self.score.staves);
        self.open_rests = rests.iter().filter(|r| is_open(r)).map(|r| r.tick).collect();
    }

    /// The editor with the rests that are closed now drawn together, unless there are none.
    fn view(&self) -> Option<(EditorState, Kept)> {
        let rests = self.closed_rests();
        if rests.is_empty() {
            return None;
        }
        let (staves, kept) = collapse_rests(&self.score.staves, &rests);
        let score = Score {
            metadata: self.score.metadata.clone(),
            staves,
            tempo_map: self.score.tempo_map.clone(),
        };
        let cursor = Cursor {
            item_index: kept.in_copy(self.cursor.staff_index, self.cursor.item_index),
            ..self.cursor
        };
        let selection = self.selection.as_ref().and_then(|s| s.mapped(|staff, i| Some((staff, kept.in_copy(staff, i)))));
        Some((self.with_score(score, cursor, selection), kept))
    }

    /// Runs a command on the score as it looks on the page. Returns whether that was needed.
    pub(crate) fn run_in_view(&mut self, cmd: &EditorCommand) -> bool {
        if !goes_by_view(cmd) {
            return false;
        }
        let Some((mut view, kept)) = self.view() else { return false };
        view.run(cmd.clone());
        let selection = view.selection.take().and_then(|s| s.mapped(|staff, i| Some((staff, kept.in_score(staff, i)))));
        let cursor = Cursor {
            item_index: kept.in_score(view.cursor.staff_index, view.cursor.item_index),
            ..view.cursor
        };
        self.adopt_place(view, cursor, selection);
        true
    }

    /// The closed rest that ends right before the cursor or, with `after`, starts at it, as the
    /// items from its first bar to its last. Right after the barline, that goes with it, so that
    /// `Backspace` takes back what `InsertBarRests` entered.
    pub(crate) fn rest_beside_cursor(&self, after: bool) -> Option<Range<usize>> {
        if let Some((view, shown)) = self.shown_view() {
            let bars = view.rest_beside_cursor(after)?;
            let in_score = |index| shown.in_score(view.cursor.staff_index, index).1;
            return Some(in_score(bars.start)..in_score(bars.end - 1) + 1);
        }
        let staff = self.cursor.staff_index;
        let items = &self.score.staves[staff].items;
        let index = match after {
            _ if self.on_sign => None,
            true => Some(skip_marks(items, self.cursor.item_index)),
            false => item_before(items, self.cursor.item_index),
        }?;
        let rests = self.closed_rests().into_iter().filter_map(|r| r.rests[staff]);
        let closing = StaffItem::Barline(BarlineType::Single);
        let mut beside = rests.filter_map(|(first, last)| match after {
            true => (index == first).then_some(first..last + 1),
            false if index == last + 1 && items[index] == closing => Some(first..index + 1),
            false => (index == last).then_some(first..last + 1),
        });
        beside.next()
    }

    /// Draws the editor's page.
    pub(crate) fn draw_page(&self, draw: impl Fn(&EditorState) -> LayoutScene) -> LayoutScene {
        let Some((view, kept)) = self.view() else { return draw(self) };
        let mut scene = draw(&view);
        let in_score = |label: &mut NameLabel| {
            match &mut label.what {
                Labeled::Text { staff, index, .. } => *index = kept.in_score(*staff, *index),
                Labeled::Rehearsal { bar } => {
                    if let Some((staff, at)) = rehearsal::place(&view.score.staves, *bar) {
                        let before = &self.score.staves[staff].items[..kept.in_score(staff, at)];
                        *bar = before.iter().filter(|i| matches!(i, StaffItem::Barline(_))).count();
                    }
                }
                _ => {}
            }
        };
        let at_cursor = scene.text_at_cursor.iter_mut().chain(&mut scene.rehearsal_at_cursor);
        scene.names.iter_mut().chain(at_cursor).for_each(in_score);
        for movable in &mut scene.movables {
            if let Element::Item { staff, index, .. } = &mut movable.element {
                *index = kept.in_score(*staff, *index);
            }
        }
        scene
    }

    /// The playheads for a page with all staves. They go along a rest one bar after the other.
    pub(crate) fn playhead_along(&self, timeline: &Timeline) -> Vec<PlayheadTrack> {
        let rests = self.closed_rests();
        let (staves, kept) = collapse_rests(&self.score.staves, &rests);
        let score = Score { staves, ..self.score.clone() };
        let view = self.with_score(score, self.cursor, None);
        build_playhead(&view.score, &view.page_map(), timeline, |staff, index| {
            let inside = |r: &&MultiRest| r.rests[staff].is_some_and(|(a, b)| (a..=b).contains(&index));
            match rests.iter().find(inside).and_then(|r| Some((r.bars, r.rests[staff]?.0))) {
                // A rest and a barline for every bar
                Some((bars, first)) => {
                    let along = ((index - first) / 2) as f32 + 0.5;
                    (kept.in_copy(staff, first), (along / f32::from(bars) - 0.5) * LENGTH)
                }
                None => (kept.in_copy(staff, index), 0.0),
            }
        })
    }

    /// Enters bars of rest from `at` on: there if the bar has nothing to play yet, and otherwise
    /// from the next barline on.
    pub(crate) fn insert_bar_rests(&mut self, at: usize, bars: u16) {
        let bars = bars.clamp(1, MAX_BARS);
        self.push_undo();
        self.dirty = true;
        self.on_sign = false;
        let own = self.cursor.staff_index;
        let is_barline = |i: &StaffItem| matches!(i, StaffItem::Barline(_));
        let items = &self.score.staves[own].items;
        let bar_start = items[..at].iter().rposition(is_barline).map_or(0, |i| i + 1);
        let begun = items[bar_start..at].iter().any(|i| item_ticks(i) > 0);
        let bar = items[..at].iter().filter(|i| is_barline(i)).count() + usize::from(begun);

        // All voices of the staff get the bars, to stay together.
        for index in group(&self.score.staves, own) {
            let base = DurationBase::Whole;
            let whole = Duration { base, ..Duration::default() };
            let rest = match shares_staff(&self.score.staves, index) && index != own {
                true => StaffItem::Space(whole),
                false => StaffItem::Rest(whole),
            };
            let starts = |items: &[StaffItem]| match bar {
                0 => Some(0),
                _ => (0..items.len()).filter(|&i| is_barline(&items[i])).nth(bar - 1).map(|i| i + 1),
            };
            let mut start = starts(&self.score.staves[index].items);
            if start.is_none() && index == own {
                self.add_barline(index); // closes the bar that was begun
                start = starts(&self.score.staves[index].items);
            }
            let Some(start) = start else { continue };
            let items = &self.score.staves[index].items;
            let bar_end = items[start..].iter().position(is_barline).map(|i| start + i);
            let content = &items[start..bar_end.unwrap_or(items.len())];
            let mut place = match index == own && !begun {
                true => at,
                // Behind the signs at the start of the bar
                false => {
                    let marks = content.iter().take_while(|i| item_ticks(i) == 0 && i.notes().is_empty());
                    let own_marks = |i: &StaffItem| takes_no_place(i) && !matches!(i, StaffItem::Fermata | StaffItem::LineBreak);
                    let marks = marks.collect::<Vec<_>>();
                    let signs = marks.iter().rposition(|i| !own_marks(i)).map_or(0, |i| i + 1);
                    start + signs
                }
            };
            // An empty bar that is closed already takes the last rest.
            let is_empty = !content.iter().any(|i| item_ticks(i) > 0);
            let fills_last = bar_end.is_some() && is_empty;
            for n in 0..bars {
                self.score.staves[index].items.insert(place, rest.clone());
                place += 1;
                if n + 1 == bars && fills_last {
                    place += 1;
                    break;
                }
                let cursor = Cursor { staff_index: index, item_index: place, ..self.cursor };
                let kind = new_barline(&self.score, &cursor);
                self.score.staves[index].items.insert(place, StaffItem::Barline(kind));
                place += 1;
            }
            if index == own {
                self.cursor.item_index = place;
            }
        }
    }

    fn add_barline(&mut self, staff: usize) {
        let item_index = self.score.staves[staff].items.len();
        let kind = new_barline(&self.score, &Cursor { staff_index: staff, item_index, ..self.cursor });
        self.score.staves[staff].items.push(StaffItem::Barline(kind));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{build_layout, first_item_x, DrawPrimitive};
    use crate::model::{NoteEvent, TempoMark, Voice};
    use crate::pagination::layout_systems;
    use crate::spacing::{miscounted_bars, system_item_xs};

    const REST: StaffItem = StaffItem::Rest(Duration {
        base: DurationBase::Whole,
        dots: 0,
        tuplet: None,
        fills_bar: None,
        bars: 1,
    });
    const BAR: StaffItem = StaffItem::Barline(BarlineType::Single);

    fn enter(bars: u16) -> EditorCommand {
        EditorCommand::InsertBarRests { bars }
    }

    fn run(ed: &mut EditorState, commands: &[EditorCommand]) {
        commands.iter().for_each(|c| ed.apply(c.clone()));
    }

    /// Rests of two bars and more, as the bar each starts in and how many it has.
    fn found(ed: &EditorState) -> Vec<(usize, u16)> {
        let bar = |r: &MultiRest| {
            let (staff, first) = r.rests.iter().enumerate().find_map(|(s, r)| Some((s, r.as_ref()?.0))).unwrap();
            ed.score.staves[staff].items[..first].iter().filter(|i| matches!(i, StaffItem::Barline(_))).count()
        };
        find(&ed.score.staves).iter().map(|r| (bar(r), r.bars)).collect()
    }

    /// The numbers drawn over rests on the screen.
    fn drawn(primitives: &[DrawPrimitive]) -> Vec<String> {
        let digit = |c: char| char::from_digit((c as u32).checked_sub(0xE080)?, 10);
        let numbers = primitives.iter().filter_map(|p| match p {
            DrawPrimitive::Text { text, y, .. } => {
                let number: Option<String> = text.chars().map(digit).collect();
                number.map(|n| (n, *y))
            }
            _ => None,
        });
        // Time signatures have two, one under the other on the staff.
        let all: Vec<(String, f32)> = numbers.collect();
        let lines: Vec<f32> = primitives.iter().filter_map(|p| match p {
            DrawPrimitive::Line { y1, y2, color, .. } if color == "staff" && y1 == y2 => Some(*y1),
            _ => None,
        }).collect();
        let on_staff = |y: f32| lines.chunks(5).any(|l| l[0] <= y && y <= l[4]);
        all.into_iter().filter(|(_, y)| !on_staff(*y)).map(|(n, _)| n).collect()
    }

    fn on_screen(ed: &EditorState) -> Vec<String> {
        drawn(&build_layout(ed).primitives)
    }

    #[test]
    fn entered_bars_are_drawn_as_one_rest() {
        let mut ed = EditorState::new();
        run(&mut ed, &[enter(12)]);
        let items = &ed.score.staves[0].items[3..];
        assert_eq!(items.len(), 24);
        assert!(items.chunks(2).all(|bar| bar == [REST, BAR]));
        assert_eq!(ed.status().bar_number, 13);
        assert_eq!(on_screen(&ed), ["12"]);
        run(&mut ed, &[EditorCommand::Undo]);
        assert_eq!(ed.score.staves[0].items.len(), 3);
    }

    #[test]
    fn they_start_at_the_next_barline_after_a_note() {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        run(&mut ed, &[InsertNote, enter(2)]);
        let note = ed.score.staves[0].items[3].clone();
        assert_eq!(ed.score.staves[0].items[3..], [note.clone(), BAR, REST, BAR, REST, BAR]);
        run(&mut ed, &[JumpStaffStart, MoveRight, enter(1), InsertNote]);
        assert_eq!(ed.score.staves[0].items[3..], [note.clone(), BAR, REST, BAR, note, REST, BAR, REST, BAR]);
    }

    #[test]
    fn an_empty_bar_takes_the_last_one() {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        run(&mut ed, &[InsertBarline, InsertNote, JumpStaffStart, enter(3)]);
        assert_eq!(ed.score.staves[0].items[3..8], [REST, BAR, REST, BAR, REST]);
        assert_eq!(ed.score.staves[0].items[8], BAR);
        assert!(!ed.score.staves[0].items[9].notes().is_empty());
        assert_eq!(ed.cursor.item_index, 9);
    }

    #[test]
    fn all_voices_of_the_staff_get_the_bars() {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        let whole = SetDurationBase { base: DurationBase::Whole };
        run(&mut ed, &[whole, InsertNote, InsertBarline, InsertNote, InsertBarline]);
        run(&mut ed, &[SelectVoice { voice: Voice::Bottom }, JumpStaffStart, InsertNote, JumpMeasureRight, InsertNote]);
        run(&mut ed, &[SelectVoice { voice: Voice::Top }, JumpStaffStart, JumpMeasureRight, enter(4)]);
        assert_eq!(found(&ed), [(1, 4)]);
        assert_eq!(on_screen(&ed), ["4"]);
        assert_eq!(miscounted_bars(&ed.score.staves[0]), []);
        assert_eq!(miscounted_bars(&ed.score.staves[1]), []);
    }

    #[test]
    fn only_bars_that_every_staff_rests_are_joined() {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        run(&mut ed, &[enter(8), StaffDown, enter(3), SetDurationBase { base: DurationBase::Whole }, InsertNote]);
        assert_eq!(found(&ed), [(0, 3), (4, 4)]);
        assert_eq!(on_screen(&ed), ["3", "4", "3"]);
        // The bass gets its own once it is that far.
        run(&mut ed, &[InsertBarline, enter(4)]);
        assert_eq!(found(&ed), [(0, 3), (4, 4)]);
        assert_eq!(on_screen(&ed), ["3", "4", "3", "4"]);
        // The part of the staff that rests has them all.
        let treble = crate::parts::extract(&ed.score, &[0]);
        assert_eq!(find(&treble.staves).iter().map(|r| r.bars).collect::<Vec<_>>(), [8]);
    }

    #[test]
    fn marks_and_signs_start_a_new_rest() {
        let rests = |marks: &[(usize, StaffItem)]| {
            let mut ed = EditorState::new();
            let items = &mut ed.score.staves[0].items;
            for bar in 0..6 {
                let here = |after: bool| marks.iter().filter(move |(b, i)| *b == bar && after == (*i == StaffItem::Fermata));
                items.extend(here(false).map(|(_, i)| i.clone()));
                items.push(REST);
                items.extend(here(true).map(|(_, i)| i.clone()));
                items.push(BAR);
            }
            crate::voices::sync(&mut ed.score, &mut ed.cursor);
            found(&ed)
        };
        assert_eq!(rests(&[]), [(0, 6)]);
        assert_eq!(rests(&[(0, StaffItem::KeySignature(2))]), [(0, 6)]);
        for mark in [
            StaffItem::KeySignature(2),
            StaffItem::TimeSignature { numerator: 3, denominator: 4 },
            StaffItem::Tempo(TempoMark { bpm: 90, words: String::new() }),
            StaffItem::LineBreak,
            StaffItem::Rehearsal("A".into()),
        ] {
            assert_eq!(rests(&[(2, mark)]), [(0, 2), (2, 4)]);
        }
        assert_eq!(rests(&[(2, StaffItem::Fermata)]), [(0, 2), (3, 3)]);
    }

    #[test]
    fn rehearsal_marks_after_a_rest_name_the_bars_of_the_score() {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        run(&mut ed, &[enter(8), InsertNote, JumpStaffStart, SetRehearsalMark { bar: 4, text: "A".into() }]);
        assert_eq!(on_screen(&ed), ["4", "4"]);
        let bars = |ed: &EditorState| -> Vec<usize> {
            let scene = build_layout(ed);
            let labels = scene.names.iter().chain(&scene.rehearsal_at_cursor);
            labels.filter_map(|l| match l.what { Labeled::Rehearsal { bar } => Some(bar), _ => None }).collect()
        };
        assert_eq!(bars(&ed), [4, 0]);
        run(&mut ed, &[JumpStaffEnd]);
        assert_eq!(bars(&ed), [4, 8]);
        run(&mut ed, &[ToggleRehearsalMark]);
        assert_eq!(bars(&ed), [4, 8, 8]);
        assert_eq!(rehearsal::of(&ed.score).into_iter().collect::<Vec<_>>(), [(4, "A".into()), (8, "B".into())]);
    }

    #[test]
    fn a_special_barline_ends_a_rest() {
        let mut ed = EditorState::new();
        run(&mut ed, &[enter(6)]);
        ed.score.staves[0].items[6] = StaffItem::Barline(BarlineType::Double);
        assert_eq!(found(&ed), [(0, 2), (2, 4)]);
    }

    #[test]
    fn it_opens_while_the_cursor_is_inside() {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        run(&mut ed, &[enter(5), InsertNote, JumpStaffStart]);
        assert_eq!(on_screen(&ed), ["5"]);
        run(&mut ed, &[MoveRight]);
        assert!(on_screen(&ed).is_empty());
        // One bar at a time inside, and all at once from outside
        run(&mut ed, &[JumpMeasureRight, JumpMeasureRight]);
        assert_eq!(ed.status().bar_number, 3);
        run(&mut ed, &[DeleteAt, InsertNote]);
        assert_eq!(on_screen(&ed), ["2", "2"]);
        run(&mut ed, &[Undo, Undo, JumpStaffStart, JumpMeasureRight]);
        assert_eq!((on_screen(&ed), ed.status().bar_number), (vec!["5".to_string()], 6));
        run(&mut ed, &[JumpMeasureLeft]);
        assert_eq!((on_screen(&ed), ed.status().bar_number), (vec!["5".to_string()], 1));
        run(&mut ed, &[Extend { to: Extent::BarRight }]);
        assert_eq!((on_screen(&ed), ed.status().bar_number), (vec!["5".to_string()], 6));
        assert_eq!(ed.selection.as_ref().unwrap().on_staff(0), Some(3..13));
    }

    #[test]
    fn it_is_deleted_as_one() {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        run(&mut ed, &[enter(5), InsertNote, JumpStaffStart, DeleteAt]);
        assert_eq!(ed.score.staves[0].items[3], BAR);
        assert_eq!(ed.score.staves[0].items.len(), 5);
        run(&mut ed, &[Undo, JumpStaffStart, JumpMeasureRight, DeleteBefore]);
        assert_eq!(ed.score.staves[0].items.len(), 4);
        run(&mut ed, &[Undo, JumpStaffStart, JumpMeasureRight, MoveLeft, MoveLeft, DeleteBefore]);
        assert_eq!(ed.score.staves[0].items.len(), 5);
    }

    #[test]
    fn the_mouse_goes_beside_it_and_selects_it_whole() {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        run(&mut ed, &[enter(5), InsertNote]);
        let (view, _) = ed.view().unwrap();
        let x = system_item_xs(&view.score.staves, first_item_x(&view.score))[0][3];
        let y = crate::layout::first_staff_top(&ed.score) as i32 + 24;
        let at = |along: f32| (x + LENGTH * along) as i32;
        run(&mut ed, &[PointAt { x: at(0.2), y, extend: false }]);
        assert_eq!(ed.cursor.item_index, 3);
        run(&mut ed, &[PointAt { x: at(0.8), y, extend: false }]);
        assert_eq!(ed.cursor.item_index, 12);
        run(&mut ed, &[HighlightAt { x: at(0.5), y }]);
        assert_eq!(ed.selection.as_ref().unwrap().on_staff(0), Some(3..12));
        run(&mut ed, &[ClearSelection, SelectArea { x1: at(0.4), y1: y, x2: at(0.6), y2: y }]);
        assert_eq!(ed.selection.as_ref().unwrap().on_staff(0), Some(3..12));
        assert_eq!(on_screen(&ed), ["5"]);
        run(&mut ed, &[DeleteAt]);
        assert_eq!(ed.score.staves[0].items.len(), 5);
    }

    #[test]
    fn a_page_with_rests_has_the_texts_of_the_score() {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        run(&mut ed, &[enter(5), InsertNote, MoveLeft]);
        let text = |ed: &EditorState| match build_layout(ed).text_at_cursor[0].what {
            Labeled::Text { index, .. } => index,
            _ => unreachable!(),
        };
        let index = text(&ed);
        assert_eq!(index, 13);
        run(&mut ed, &[SetText { staff: 0, index, text: "solo".into(), below: false }]);
        assert!(matches!(ed.score.staves[0].items[13], StaffItem::Text(_)));
        let names = build_layout(&ed).names;
        assert!(names.iter().any(|n| matches!(n.what, Labeled::Text { index: 13, .. })));
    }

    #[test]
    fn the_playhead_goes_along_it() {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        run(&mut ed, &[enter(4), InsertNote]);
        let steps = &ed.playhead()[0].steps;
        assert_eq!(steps.len(), 5);
        assert_eq!(steps[4].seconds, 8.0);
        assert!(steps.windows(2).all(|s| s[0].x < s[1].x));
        let length = steps[3].x - steps[0].x;
        assert!(length < LENGTH);
        // Longer once it is open
        run(&mut ed, &[JumpStaffStart, MoveRight]);
        let steps = &ed.playhead()[0].steps;
        assert!(steps[3].x - steps[0].x > 2.0 * LENGTH);
    }

    #[test]
    fn printed_bar_numbers_count_every_bar() {
        use EditorCommand::*;
        let mut ed = EditorState::new();
        let whole = SetDurationBase { base: DurationBase::Whole };
        run(&mut ed, &[whole, enter(30), InsertNote, InsertBarline, ToggleLineBreak]);
        run(&mut ed, &[InsertNote, InsertBarline]);
        let lines = layout_systems(&ed.score, 900.0, 0);
        assert_eq!(drawn(&lines[0].primitives), ["30"]);
        let has = |text: &str| {
            lines[1].primitives.iter().any(|p| matches!(p, DrawPrimitive::Text { text: t, .. } if t == text))
        };
        assert_eq!(lines.len(), 2);
        assert!(has("32"));
    }

    #[test]
    fn nothing_is_flagged_and_nothing_saved() {
        let mut ed = EditorState::new();
        for staff in &mut ed.score.staves {
            staff.items[2] = StaffItem::TimeSignature { numerator: 6, denominator: 8 };
        }
        run(&mut ed, &[enter(7)]);
        assert_eq!(on_screen(&ed), ["7"]);
        assert!(build_layout(&ed).bar_warnings.is_empty());
        assert!(ed.score.staves[0].items.iter().all(|i| i.multi_rest().is_none()));
        let note = StaffItem::Note(NoteEvent::default());
        ed.score.staves[0].items.push(note);
        assert_eq!(collapse(&ed.score).staves[0].items.len(), 6);
    }
}
