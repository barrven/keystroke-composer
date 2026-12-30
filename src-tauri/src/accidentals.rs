//! Accidentals on selected notes. Only those notes change: where a later note in the bar relied on
//! what stood before, it gets a sign of its own, as when transposing.

use std::collections::HashSet;

use crate::model::{Accidental, Score, Staff, StaffItem};
use crate::selected_notes::{notes_mut, read_staff, sign as written_as, Pitch, Ranges, Reader, Reading};

/// Writes `sign` on the selected notes, or takes it away when they all have it. With `only`, just
/// that note of the chord changes.
pub(crate) fn toggle(
    score: &mut Score,
    ranges: &Ranges,
    only: Option<usize>,
    sign: Accidental,
) -> Result<(), &'static str> {
    let before = score.clone();
    set(score, ranges, only, Some(sign))?;
    if *score == before {
        set(score, ranges, only, None)?;
    }
    Ok(())
}

/// Goes from double sharps to double flats to none.
pub(crate) fn cycle_double(
    score: &mut Score,
    ranges: &Ranges,
    only: Option<usize>,
) -> Result<(), &'static str> {
    let steps = [Some(Accidental::DoubleSharp), Some(Accidental::DoubleFlat), None];
    for (now, next) in steps.into_iter().zip(steps.into_iter().skip(1)) {
        let mut same = score.clone();
        set(&mut same, ranges, only, now)?;
        if same == *score {
            return set(score, ranges, only, next);
        }
    }
    set(score, ranges, only, steps[0])
}

fn set(
    score: &mut Score,
    ranges: &Ranges,
    only: Option<usize>,
    sign: Option<Accidental>,
) -> Result<(), &'static str> {
    let mut found = false;
    for (staff, range) in ranges {
        let staff = &mut score.staves[*staff];
        let heads = |i: usize| (0..staff.items[i].notes().len()).map(move |head| (i, head));
        let all = range.clone().flat_map(heads);
        let notes: HashSet<_> = all.filter(|(_, head)| only.map_or(true, |o| o == *head)).collect();
        found |= !notes.is_empty();
        set_on_staff(staff, notes, sign)?;
    }
    if found { Ok(()) } else { Err("There are no notes in the selection") }
}

/// Changes the given notes, by item and notehead, and those tied to them.
fn set_on_staff(
    staff: &mut Staff,
    mut notes: HashSet<(usize, usize)>,
    sign: Option<Accidental>,
) -> Result<(), &'static str> {
    let Reading { mut pitches, reminders, tied } = read_staff(staff, |_, _, _, _| Ok(()))?;
    for (from, to) in tied.iter().rev() {
        if notes.contains(to) {
            notes.insert(*from);
        }
    }
    for (from, to) in &tied {
        if notes.contains(from) {
            notes.insert(*to);
        }
    }
    let tied_to: HashSet<_> = tied.into_iter().map(|(_, to)| to).collect();

    let mut reader = Reader::new();
    // Lines and spaces where one of the notes has shown the sign in this bar
    let mut shown: HashSet<i32> = HashSet::new();
    for (index, item) in staff.items.iter_mut().enumerate() {
        reader.reach(item);
        if matches!(item, StaffItem::Barline(_)) {
            shown.clear();
        }
        for (head, note) in notes_mut(item).iter_mut().enumerate() {
            let at = (index, head);
            let Pitch { step, alter } = &mut pitches[index][head];
            let implied = reader.implied(*step);
            if !notes.contains(&at) {
                let needed = implied != *alter;
                note.accidental = (needed || reminders[index][head]).then(|| written_as(*alter));
                continue;
            }
            *alter = sign.map_or(implied, Accidental::semitones);
            // Even when the key has it already, so that the key always does something.
            let seen = shown.contains(step) || tied_to.contains(&at);
            let writes = implied != *alter || !seen || note.accidental == sign;
            note.accidental = sign.filter(|_| writes);
            if note.accidental.is_some() {
                shown.insert(*step);
            }
        }
        reader.pass(item, index, &pitches[index]);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::editor::{EditorCommand, EditorState};
    use crate::model::Accidental::{self, *};
    use crate::selected_notes::tests::{chord, editor, n, select, tied, written, BAR};

    fn press(ed: &mut EditorState, accidental: Accidental) -> String {
        ed.apply(EditorCommand::ToggleAccidental { accidental });
        written(ed)
    }

    #[test]
    fn a_highlighted_note_changes_and_not_the_next_one_entered() {
        let mut ed = editor(0, vec![n("C4"), n("D4")]);
        let original = ed.score.clone();
        let entry = ed.entry;
        select(&mut ed, 0, 1);
        assert_eq!(press(&mut ed, Flat), "Cb4 D4");
        assert_eq!(press(&mut ed, Sharp), "C#4 D4");
        assert_eq!(press(&mut ed, Natural), "Cn4 D4");
        assert_eq!(press(&mut ed, Natural), "C4 D4");
        assert!(ed.entry == entry && ed.status().has_selection);
        (0..4).for_each(|_| ed.apply(EditorCommand::Undo));
        assert_eq!(ed.score, original);
        ed.apply(EditorCommand::ClearSelection);
        press(&mut ed, Flat);
        assert_eq!((&ed.score, ed.entry.accidental), (&original, Some(Flat)));
    }

    #[test]
    fn double_accidentals_cycle() {
        let mut ed = editor(0, vec![n("C4"), n("D#4")]);
        select(&mut ed, 0, 2);
        for expected in ["Cx4 Dx4", "Cbb4 Dbb4", "C4 D4", "Cx4 Dx4"] {
            ed.apply(EditorCommand::CycleDoubleAccidental);
            assert_eq!(written(&ed).replace("𝄪", "x").replace("𝄫", "bb").replace("##", "x"), expected);
        }
    }

    #[test]
    fn a_mix_gets_the_sign_first_and_loses_it_then() {
        let mut ed = editor(0, vec![n("C4"), n("D#4"), n("C4"), BAR, n("C4")]);
        select(&mut ed, 0, 5);
        // Once a bar is enough.
        assert_eq!(press(&mut ed, Sharp), "C#4 D#4 C4 | C#4");
        assert_eq!(press(&mut ed, Sharp), "C4 D4 C4 | C4");
    }

    #[test]
    fn other_notes_keep_their_sound() {
        let mut ed = editor(0, vec![n("C4"), n("C4"), n("C4")]);
        select(&mut ed, 0, 1);
        assert_eq!(press(&mut ed, Sharp), "C#4 Cn4 C4");
        assert_eq!(press(&mut ed, Sharp), "C4 C4 C4");
    }

    #[test]
    fn a_sign_the_key_already_has_is_shown_as_a_reminder() {
        let mut ed = editor(1, vec![n("F4"), n("F4")]);
        select(&mut ed, 1, 1);
        assert_eq!(press(&mut ed, Sharp), "F4 F#4");
        assert_eq!(press(&mut ed, Sharp), "F4 F4");
        assert_eq!(press(&mut ed, Natural), "F4 Fn4");
    }

    #[test]
    fn tied_notes_change_together() {
        for selected in [0, 2] {
            let mut ed = editor(0, vec![tied("F4"), BAR, n("F4"), n("F4")]);
            select(&mut ed, selected, 1);
            assert_eq!(press(&mut ed, Sharp), "F#4~ | F4 F4");
            assert_eq!(press(&mut ed, Sharp), "F4~ | F4 F4");
        }
    }

    #[test]
    fn a_chord_changes_as_a_whole_unless_one_of_its_notes_is_picked() {
        let mut ed = editor(0, vec![chord("C4 E4")]);
        select(&mut ed, 0, 1);
        assert_eq!(press(&mut ed, Flat), "Cb4+Eb4");
        ed.apply(EditorCommand::MoveUp); // picks the C
        assert_eq!(press(&mut ed, Flat), "C4+Eb4");
        // At a ghost note, the sign is for the note that is added there.
        ed.apply(EditorCommand::MoveUp);
        assert_eq!(press(&mut ed, Sharp), "C4+Eb4");
        ed.apply(EditorCommand::AddChordNote);
        assert_eq!(written(&ed), "C4+D#4+Eb4");
    }

    #[test]
    fn rests_have_no_accidentals() {
        let mut ed = editor(0, vec![crate::model::StaffItem::Rest(Default::default())]);
        select(&mut ed, 0, 1);
        press(&mut ed, Sharp);
        assert!(ed.status().notice.is_some() && !ed.status().can_undo);
    }
}
