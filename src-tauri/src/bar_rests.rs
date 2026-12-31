//! A whole rest that is alone in its bar stands for the entire bar, whatever the time signature.
//!
//! `Duration::fills_bar` holds the length such a rest has. `update` works it out from the score
//! after every command and import, so it is never saved.

use crate::model::{Duration, DurationBase, StaffItem};

/// A whole rest for a bar of this time signature.
pub(crate) fn bar_rest((numerator, denominator): (u8, u8)) -> Duration {
    let whole = Duration { base: DurationBase::Whole, ..Duration::default() };
    let (numerator, denominator) = (numerator.max(1), denominator.max(1));
    let fills_bar = (numerator != denominator).then_some((numerator, denominator));
    Duration { fills_bar, ..whole }
}

/// Gives the whole rests that are alone in their bar its length, and all others their own.
/// Returns whether that changed anything.
pub(crate) fn update(items: &mut [StaffItem]) -> bool {
    let mut time = (4, 4);
    let mut changed = false;
    for bar in items.split_mut(|i| matches!(i, StaffItem::Barline(_))) {
        let timed = |i: &&StaffItem| {
            matches!(i, StaffItem::Rest(_) | StaffItem::Space(_)) || !i.notes().is_empty() && !i.is_grace()
        };
        let alone = bar.iter().filter(timed).count() == 1;
        for item in bar {
            match item {
                StaffItem::TimeSignature { numerator, denominator } => time = (*numerator, *denominator),
                StaffItem::Rest(duration) | StaffItem::Space(duration) => {
                    let plain = Duration { fills_bar: None, ..*duration };
                    let is_whole = plain == bar_rest((4, 4));
                    let wanted = if alone && is_whole { bar_rest(time) } else { plain };
                    changed |= *duration != wanted;
                    *duration = wanted;
                }
                _ => {}
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::beaming::{item_ticks, TICKS_PER_WHOLE};
    use crate::editor::{EditorCommand, EditorState};
    use crate::model::{BarlineType, NoteEvent, Voice};
    use crate::playback::build_timeline;
    use crate::spacing::miscounted_bars;

    const WHOLE: StaffItem =
        StaffItem::Rest(Duration { base: DurationBase::Whole, dots: 0, tuplet: None, fills_bar: None, bars: 1 });
    const BAR: StaffItem = StaffItem::Barline(BarlineType::Single);

    fn time(numerator: u8, denominator: u8) -> StaffItem {
        StaffItem::TimeSignature { numerator, denominator }
    }

    fn run(ed: &mut EditorState, commands: &[EditorCommand]) {
        commands.iter().for_each(|c| ed.apply(c.clone()));
    }

    fn editor_in(numerator: u8, denominator: u8) -> EditorState {
        let mut ed = EditorState::new();
        for staff in &mut ed.score.staves {
            staff.items[2] = time(numerator, denominator);
        }
        ed
    }

    #[test]
    fn a_lone_whole_rest_fills_any_bar() {
        for (n, d) in [(2, 4), (3, 4), (4, 4), (5, 4), (6, 8), (7, 8), (12, 8), (3, 2), (1, 16)] {
            let mut items = vec![time(n, d), WHOLE, StaffItem::Fermata, BAR, WHOLE];
            update(&mut items);
            let bar = TICKS_PER_WHOLE * u32::from(n) / u32::from(d);
            assert_eq!([item_ticks(&items[1]), item_ticks(&items[4])], [bar; 2], "{n}/{d}");
            assert!(!update(&mut items));
        }
    }

    #[test]
    fn next_to_other_notes_it_keeps_its_length() {
        let quarter = StaffItem::Note(NoteEvent::default());
        let mut items = vec![time(6, 4), WHOLE, quarter, BAR, WHOLE, WHOLE];
        update(&mut items);
        assert_eq!([1, 4, 5].map(|i| item_ticks(&items[i])), [TICKS_PER_WHOLE; 3]);
    }

    #[test]
    fn it_follows_what_is_entered_and_the_time_signature() {
        use EditorCommand::*;
        let mut ed = editor_in(3, 4);
        run(&mut ed, &[SetDurationBase { base: DurationBase::Whole }, InsertRest, InsertBarline]);
        assert_eq!(item_ticks(&ed.score.staves[0].items[3]), TICKS_PER_WHOLE * 3 / 4);
        assert_eq!(miscounted_bars(&ed.score.staves[0]), []);
        // Another rest in the bar, and it is a whole rest again.
        run(&mut ed, &[DeleteBefore, InsertRest]);
        assert_eq!(item_ticks(&ed.score.staves[0].items[3]), TICKS_PER_WHOLE);
        assert_eq!(miscounted_bars(&ed.score.staves[0]), [None]);
        run(&mut ed, &[Undo]);
        assert_eq!(item_ticks(&ed.score.staves[0].items[3]), TICKS_PER_WHOLE * 3 / 4);
    }

    #[test]
    fn the_next_bar_plays_right_after_it() {
        let mut ed = editor_in(3, 4);
        ed.score.staves[0].items.extend([WHOLE, BAR, StaffItem::Note(NoteEvent::default())]);
        update(&mut ed.score.staves[0].items);
        let timeline = build_timeline(&ed.score);
        // Three beats at 120 to the minute.
        assert_eq!(timeline.events[0].seconds, 1.5);
    }

    #[test]
    fn saved_files_keep_it() {
        let mut ed = editor_in(6, 8);
        ed.score.staves[0].items.extend([WHOLE, BAR]);
        update(&mut ed.score.staves[0].items);
        let ksc = crate::ksc::serialize_ksc(&ed.score).unwrap();
        assert!(!ksc.contains("fills_bar"));
        assert_eq!(crate::ksc::deserialize_ksc(&ksc).unwrap(), ed.score);
    }

    #[test]
    fn a_note_in_another_voice_takes_its_place() {
        use EditorCommand::*;
        let mut ed = editor_in(3, 4);
        let select = |voice| SelectVoice { voice };
        run(&mut ed, &[InsertNote, InsertNote, InsertNote, InsertBarline, JumpStaffStart]);
        run(&mut ed, &[select(Voice::Bottom), SetDurationBase { base: DurationBase::Whole }, InsertRest]);
        let bottom = |ed: &EditorState| ed.score.staves[1].items.iter().map(item_ticks).sum::<u32>();
        assert_eq!(bottom(&ed), TICKS_PER_WHOLE * 3 / 4);
        // The bar is full, so what follows goes to the next one.
        run(&mut ed, &[SetDurationBase { base: DurationBase::Quarter }, InsertNote]);
        assert_eq!(miscounted_bars(&ed.score.staves[1]), []);
        assert_eq!(bottom(&ed), TICKS_PER_WHOLE);
    }
}
