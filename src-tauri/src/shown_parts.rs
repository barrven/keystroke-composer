//! Showing only some parts of the score on the page, such as one of several instruments.
//!
//! Hidden parts stay in the score: they are played, saved and exported as before, and commands for
//! the whole score, such as a new time signature, change them too. What is shown is a choice for
//! the screen, so it is no undo step, isn't saved, and ends when another score is opened.
//!
//! The page is drawn from a copy of the score without the hidden staves (`parts::select`), and
//! commands that go by places on the page run on that copy. Multi-measure rests are joined in it
//! afterwards (`multi_rests.rs`), so they go by the parts that show.

use serde::Serialize;

use crate::editor::{Cursor, EditorCommand, EditorState};
use crate::layout::{LayoutScene, Labeled, NameLabel, PlayheadTrack};
use crate::model::Score;
use crate::parts::{list_parts, select, Part, Selected};
use crate::playback::build_timeline;
use crate::selection::Place;
use crate::voices::{group, groups};

/// A part, and whether it is on the page.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ShownPart {
    #[serde(flatten)]
    pub part: Part,
    pub shown: bool,
}

impl EditorState {
    fn is_hidden(&self, staff: usize) -> bool {
        if self.hidden_staves.is_empty() {
            return false;
        }
        let first = group(&self.score.staves, staff).start;
        self.hidden_staves.contains(&self.staff_ids()[first])
    }

    /// Every part of the score, and whether it is on the page.
    pub fn shown_parts(&self) -> Vec<ShownPart> {
        let parts = list_parts(&self.score).into_iter();
        parts.map(|part| ShownPart { shown: part.staves.iter().any(|&s| !self.is_hidden(s)), part }).collect()
    }

    /// The numbers of the staves on the page, as they are drawn in the full score.
    pub(crate) fn shown_rows(&self) -> Vec<usize> {
        let rows = groups(&self.score.staves).into_iter().enumerate();
        rows.filter(|(_, voices)| !self.is_hidden(voices.start)).map(|(row, _)| row).collect()
    }

    /// The first voice of the next staff on the page above or below the cursor.
    pub(crate) fn staff_beside(&self, above: bool) -> Option<usize> {
        let starts = groups(&self.score.staves).into_iter().map(|voices| voices.start);
        let mut shown = starts.filter(|&s| !self.is_hidden(s));
        let own = group(&self.score.staves, self.cursor.staff_index);
        match above {
            true => shown.take_while(|&s| s < own.start).last(),
            false => shown.find(|&s| s >= own.end),
        }
    }

    /// Shows the parts with these staves and hides the others.
    pub(crate) fn show_parts(&mut self, staves: &[usize]) {
        let is_shown = |part: &Part| part.staves.iter().any(|s| staves.contains(s));
        let (shown, hidden): (Vec<Part>, Vec<Part>) = list_parts(&self.score).into_iter().partition(is_shown);
        if shown.is_empty() {
            self.notice = Some("At least one part has to show".into());
            return;
        }
        let hidden = hidden.iter().flat_map(|part| &part.staves);
        self.hidden_staves = hidden.map(|&staff| self.staff_ids()[staff]).collect();
    }

    /// Keeps the cursor and the selection on staves that show, after `cmd`.
    pub(crate) fn settle_on_shown(&mut self, cmd: &EditorCommand) {
        if self.hidden_staves.is_empty() {
            return;
        }
        if self.is_hidden(self.cursor.staff_index) {
            // What is undone or redone has to be seen.
            let in_place = matches!(cmd, EditorCommand::Undo | EditorCommand::Redo);
            match self.staff_beside(false).or_else(|| self.staff_beside(true)).filter(|_| !in_place) {
                Some(staff) => {
                    let items = &self.score.staves[self.cursor.staff_index].items;
                    let place = Place::of(items, self.cursor.item_index.min(items.len()));
                    let item_index = place.find(&self.score.staves[staff].items);
                    self.cursor = Cursor { staff_index: staff, item_index, ..self.cursor };
                    self.on_sign = false;
                    self.lyric_verse = None;
                }
                None => self.reveal_cursor(),
            }
        }
        if let Some(mut selection) = self.selection.take() {
            selection.keep_staves(|staff| !self.is_hidden(staff));
            self.selection = Some(selection);
        }
    }

    fn reveal_cursor(&mut self) {
        let parts = list_parts(&self.score);
        let Some(part) = parts.iter().find(|p| p.staves.contains(&self.cursor.staff_index)) else { return };
        let ids: Vec<u32> = part.staves.iter().map(|&s| self.staff_ids()[s]).collect();
        self.hidden_staves.retain(|id| !ids.contains(id));
        if self.notice.is_none() {
            self.notice = Some(format!("{} shows again", part.name));
        }
    }

    /// The editor with only the parts that show, unless that is all of them.
    pub(crate) fn shown_view(&self) -> Option<(EditorState, Selected)> {
        if self.hidden_staves.is_empty() {
            return None;
        }
        let staves: Vec<usize> = (0..self.score.staves.len()).filter(|&s| !self.is_hidden(s)).collect();
        if staves.len() == self.score.staves.len() {
            return None;
        }
        let mut shown = select(&self.score, &staves);
        let score = std::mem::replace(&mut shown.score, Score { staves: Vec::new(), ..self.score.clone() });
        let (staff_index, item_index) = shown.in_copy(self.cursor.staff_index, self.cursor.item_index)?;
        let cursor = Cursor { staff_index, item_index, ..self.cursor };
        let selection = self.selection.as_ref().and_then(|s| s.mapped(|staff, i| shown.in_copy(staff, i)));
        let mut view = self.with_score(score, cursor, selection);
        view.set_staff_ids(staves.iter().map(|&s| self.staff_ids()[s]).collect());
        // Moves by hand are for the lines of the full score.
        view.arranging = false;
        Some((view, shown))
    }

    /// Runs a command that goes by the page on what is there. Returns whether that was needed.
    pub(crate) fn run_in_shown(&mut self, cmd: &EditorCommand) -> bool {
        if !crate::multi_rests::goes_by_view(cmd) {
            return false;
        }
        let Some((mut view, shown)) = self.shown_view() else { return false };
        let place = |cursor: &Cursor| shown.in_score(cursor.staff_index, cursor.item_index);
        loop {
            let before = view.cursor;
            view.run(cmd.clone());
            // A step that only passed a mark from a hidden staff goes on.
            let stuck = before != view.cursor && place(&view.cursor) == place(&before);
            if !stuck || crate::multi_rests::goes_by_point(cmd) {
                break;
            }
        }
        // The cursor can't be on a mark that isn't on its staff.
        view.on_sign &= !shown.is_added(view.cursor.staff_index, view.cursor.item_index);
        let (staff_index, item_index) = place(&view.cursor);
        let cursor = Cursor { staff_index, item_index, ..view.cursor };
        let selection = view.selection.take().and_then(|s| s.mapped(|staff, i| Some(shown.in_score(staff, i))));
        self.adopt_place(view, cursor, selection);
        true
    }

    /// Draws the parts that show.
    pub(crate) fn draw_shown(&self, draw: impl Fn(&EditorState) -> LayoutScene) -> LayoutScene {
        let Some((view, shown)) = self.shown_view() else { return draw(self) };
        let mut scene = draw(&view);
        let rows = self.shown_rows();
        let in_score = |label: &mut NameLabel| match &mut label.what {
            Labeled::Staff { staff } | Labeled::Group { staff } => *staff = rows[*staff],
            Labeled::Text { staff, index, .. } => (*staff, *index) = shown.in_score(*staff, *index),
            // Bars have the same numbers on all staves.
            Labeled::Title | Labeled::Rehearsal { .. } => {}
        };
        let at_cursor = scene.text_at_cursor.iter_mut().chain(&mut scene.rehearsal_at_cursor);
        scene.names.iter_mut().chain(at_cursor).for_each(in_score);
        scene
    }

    /// The playheads for the page as it is now. Hidden parts have none.
    pub fn playhead(&self) -> Vec<PlayheadTrack> {
        let mut timeline = build_timeline(&self.score);
        let Some((view, shown)) = self.shown_view() else { return self.playhead_along(&timeline) };
        let tracks = shown.staves.iter().filter_map(|&staff| {
            let mut track = timeline.tracks.get(staff)?.clone();
            for step in &mut track.steps {
                step.item_index = shown.in_copy(staff, step.item_index)?.1;
            }
            Some(track)
        });
        timeline.tracks = tracks.collect();
        view.playhead_along(&timeline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{build_layout, overlaps::random_score, DrawPrimitive};
    use crate::model::{BarlineType, DurationBase, StaffItem};
    use crate::page_view::PageSetup;
    use crate::pagination::{print_pages, PaperSize, PrintOptions};
    use crate::score_setup::SetupChange;
    use crate::selection::Extent;
    use crate::signatures::SignatureChange;
    use EditorCommand::*;

    fn run(ed: &mut EditorState, commands: &[EditorCommand]) {
        commands.iter().for_each(|c| ed.apply(c.clone()));
    }

    fn go_to(ed: &mut EditorState, staff: usize) {
        while ed.cursor.staff_index != staff {
            let down = ed.cursor.staff_index < staff;
            run(ed, &[if down { StaffDown } else { StaffUp }]);
        }
        run(ed, &[JumpStaffEnd]);
    }

    /// Horn, Flute and Trombone with two bars of quarter notes each, and the tempo on the horn.
    fn trio() -> EditorState {
        let mut ed = EditorState::new();
        ed.score.staves.truncate(1);
        let mut horn = ed.score.staves[0].clone();
        horn.items.retain(|i| !matches!(i, StaffItem::Tempo(_)));
        let names = ["Horn", "Flute", "Trombone"];
        ed.score.staves = names.map(|name| crate::model::Staff { name: name.into(), ..horn.clone() }).into();
        let score = ed.score.clone();
        ed.load_score(score, None);
        for staff in 0..3 {
            go_to(&mut ed, staff);
            let bar = [InsertNote, InsertNote, InsertNote, InsertNote, InsertBarline];
            run(&mut ed, &[bar.clone(), bar].concat());
        }
        go_to(&mut ed, 0);
        let mark = crate::model::TempoMark { bpm: 94, words: "Maestoso".into() };
        run(&mut ed, &[SetSignature { change: SignatureChange::Tempo(mark), at_start: true, all_staves: false }]);
        ed
    }

    fn show(ed: &mut EditorState, staves: &[usize]) {
        run(ed, &[ShowParts { staves: staves.to_vec() }]);
    }

    fn pages(ed: &mut EditorState) {
        ed.page_view = Some(PageSetup { paper: PaperSize::Letter, staff_mm: 7.0 });
    }

    fn texts(primitives: &[DrawPrimitive]) -> Vec<&str> {
        let texts = primitives.iter().filter_map(|p| match p {
            DrawPrimitive::Text { text, .. } => Some(text.as_str()),
            _ => None,
        });
        texts.collect()
    }

    #[test]
    fn only_the_chosen_parts_are_drawn() {
        for paged in [false, true] {
            let mut ed = trio();
            if paged {
                pages(&mut ed);
            }
            let (score, all) = (ed.score.clone(), build_layout(&ed));
            ed.dirty = false;
            show(&mut ed, &[2]);
            let scene = build_layout(&ed);
            let staves = |scene: &LayoutScene| {
                let named = scene.names.iter().filter_map(|n| match n.what {
                    Labeled::Staff { staff } => Some((staff, n.text.clone())),
                    _ => None,
                });
                named.collect::<Vec<_>>()
            };
            assert_eq!(staves(&all).len(), 3);
            assert_eq!(staves(&scene), [(2, "Trombone".to_string())]);
            assert!(texts(&scene.primitives).iter().any(|t| t.contains("Maestoso")), "the horn had the tempo");
            assert!(scene.caret.is_some());
            let status = ed.status();
            assert_eq!((status.parts, status.parts_shown, status.staff_index), (3, 1, 2));
            assert_eq!(ed.playhead().len(), 1);
            assert_eq!((&ed.score, ed.dirty), (&score, false), "only the view changes");
            show(&mut ed, &[0, 1, 2]);
            assert_eq!(staves(&build_layout(&ed)), staves(&all));
            show(&mut ed, &[]);
            assert_eq!(ed.status().parts_shown, 3);
        }
    }

    #[test]
    fn the_cursor_and_the_selection_pass_hidden_parts() {
        let mut ed = trio();
        show(&mut ed, &[0, 2]);
        run(&mut ed, &[StaffDown]);
        assert_eq!(ed.cursor.staff_index, 2);
        run(&mut ed, &[StaffDown]);
        assert_eq!(ed.cursor.staff_index, 2);
        run(&mut ed, &[StaffUp]);
        assert_eq!(ed.cursor.staff_index, 0);

        let flute = ed.score.staves[1].clone();
        let selected = |ed: &EditorState| ed.selection.as_ref().unwrap().ranges().map(|r| r.0).collect::<Vec<_>>();
        run(&mut ed, &[JumpStaffEnd, Extend { to: Extent::BarLeft }, Extend { to: Extent::StaffDown }]);
        assert_eq!(selected(&ed), [0, 2]);
        run(&mut ed, &[Cut]);
        assert_eq!(ed.score.staves[1], flute);
        let length = ed.score.staves[2].items.len();
        run(&mut ed, &[Paste, Paste]);
        assert_eq!(ed.score.staves[1], flute);
        assert_eq!(ed.score.staves[2].items.len(), length + 10);
        run(&mut ed, &[SelectAll]);
        assert_eq!(selected(&ed), [0, 2]);
        run(&mut ed, &[DeleteAt]);
        assert_eq!(ed.score.staves[1], flute);
    }

    #[test]
    fn a_click_lands_on_the_staff_that_shows_there() {
        for paged in [false, true] {
            let mut ed = trio();
            if paged {
                pages(&mut ed);
            }
            show(&mut ed, &[1]);
            let end = ed.score.staves[1].items.len();
            for item_index in crate::selection::music_start(&ed.score.staves[1].items)..=end {
                ed.cursor.item_index = item_index;
                ed.on_sign = false;
                let caret = build_layout(&ed).caret.unwrap();
                ed.cursor.item_index = 0;
                let (x, y) = (caret.x.round() as i32, (caret.y + caret.height * 0.5) as i32);
                run(&mut ed, &[PointAt { x, y, extend: false }]);
                assert_eq!((ed.cursor.staff_index, ed.cursor.item_index), (1, item_index));
            }
        }
    }

    #[test]
    fn a_part_shows_again_when_something_in_it_is_undone() {
        let mut ed = trio();
        go_to(&mut ed, 2);
        run(&mut ed, &[InsertNote]);
        show(&mut ed, &[0]);
        assert_eq!(ed.cursor.staff_index, 0);
        run(&mut ed, &[Undo]);
        assert_eq!((ed.cursor.staff_index, ed.status().parts_shown), (2, 2));
        assert_eq!(ed.status().notice.as_deref(), Some("Trombone shows again"));

        show(&mut ed, &[1]);
        run(&mut ed, &[EditSetup { change: SetupChange::RemoveStaff(1) }]);
        assert_eq!((ed.status().parts, ed.status().parts_shown), (2, 1), "one part always shows");
        let shown = build_layout(&ed);
        assert!(shown.caret.is_some());
    }

    #[test]
    fn rests_are_joined_in_the_parts_that_show() {
        let mut ed = trio();
        show(&mut ed, &[2]);
        run(&mut ed, &[JumpStaffEnd, InsertBarRests { bars: 3 }]);
        let drawn = |ed: &EditorState| {
            let scene = build_layout(ed);
            texts(&scene.primitives).contains(&"\u{E083}")
        };
        assert!(drawn(&ed));
        let end = ed.cursor.item_index;
        run(&mut ed, &[JumpMeasureLeft]);
        assert_eq!(ed.cursor.item_index, end - 6, "the rest is one bar");
        run(&mut ed, &[JumpMeasureRight, MoveLeft, MoveLeft, MoveLeft]);
        assert!(!drawn(&ed), "it opens around the cursor");
        run(&mut ed, &[JumpStaffEnd, DeleteBefore]);
        assert_eq!(ed.cursor.item_index, end - 6);
    }

    #[test]
    fn the_cursor_gets_through_any_score() {
        for seed in 0..60 {
            let score = random_score(seed).score;
            let parts = list_parts(&score);
            for part in parts.iter().filter(|_| parts.len() > 1) {
                let mut ed = EditorState::new();
                ed.load_score(score.clone(), None);
                show(&mut ed, &part.staves);
                let score = ed.score.clone(); // with its marks settled
                for (back, step) in [(false, JumpMeasureRight), (true, JumpMeasureLeft)] {
                    run(&mut ed, &[if back { JumpStaffEnd } else { JumpStaffStart }]);
                    let bars = ed.score.staves[ed.cursor.staff_index].items.iter();
                    let bars = bars.filter(|i| matches!(i, StaffItem::Barline(_))).count();
                    (0..=bars).for_each(|_| run(&mut ed, &[step.clone()]));
                    let there = ed.cursor;
                    run(&mut ed, &[if back { JumpStaffStart } else { JumpStaffEnd }]);
                    assert!(there.item_index.abs_diff(ed.cursor.item_index) <= 3, "{seed} {there:?} {:?}", ed.cursor);
                }
                assert!(part.staves.contains(&ed.cursor.staff_index));
                assert!(ed.score == score, "{seed}");
                build_layout(&ed);
                pages(&mut ed);
                build_layout(&ed);
                ed.playhead();
            }
        }
    }

    #[test]
    fn several_parts_print_as_they_show() {
        let ed = trio();
        let options = |staves: &[usize]| PrintOptions {
            paper: PaperSize::A4,
            staff_mm: 7.0,
            staves: staves.to_vec(),
            bar_number_interval: 0,
        };
        let (layout, part) = print_pages(&ed.score, "Trio", &options(&[1, 2])).unwrap();
        assert_eq!(part, None);
        let drawn: Vec<_> = layout.pages[0].blocks.iter().flat_map(|b| texts(&b.primitives)).collect();
        assert!(["Flute", "Trombone"].iter().all(|name| drawn.contains(name)) && !drawn.contains(&"Horn"));
        assert!(print_pages(&ed.score, "Trio", &options(&[1, 7])).is_err());
    }

    #[test]
    fn line_breaks_and_rehearsal_marks_of_hidden_staves_show() {
        let mut ed = trio();
        show(&mut ed, &[2]);
        let barline = ed.score.staves[2].items.iter().position(|i| *i == StaffItem::Barline(BarlineType::Single));
        ed.cursor.item_index = barline.unwrap() + 1;
        run(&mut ed, &[ToggleRehearsalMark, ToggleLineBreak, SetDurationBase { base: DurationBase::Half }]);
        assert!(ed.score.staves[0].items.contains(&StaffItem::LineBreak));
        let drawn = build_layout(&ed).primitives;
        assert!(["A", "\u{21B5}"].iter().all(|mark| texts(&drawn).contains(mark)));
        let at = ed.cursor.item_index;
        run(&mut ed, &[InsertNote]);
        assert_eq!(ed.score.staves[2].items[at].notes().len(), 1);
    }
}
