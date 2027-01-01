//! Lyrics: which syllable a note carries, how much room words need, and drawing them.
//!
//! A syllable belongs to its note, so it stays with it when notes around it come and go.

use std::ops::Range;

use serde::{Deserialize, Serialize};

use crate::arrange::{Part, Tags, PER_UNIT};
use crate::bar_numbers;
use crate::beaming::{stem_directions, tuplet_brackets, STEM_LENGTH};
use crate::hairpins::ROOM_UNDER_NOTES;
use crate::layout::{
    head_center, tempo_width, DrawPrimitive, STAFF_GAP, STAFF_LINE_SPACING, STEP_Y, TEMPO_GAP, TEMPO_ROW,
};
use crate::model::{Staff, StaffItem};
use crate::pagination::SMALL_TEXT_SCALE;
use crate::rehearsal;
use crate::slurs::{self, is_slurred};
use crate::texts;
use crate::tuplets::BRACKET_ROOM;
use crate::multi_rests::NUMBER_ROOM;
use crate::voices::{groups, placements, Placement};

/// One syllable under a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Lyric {
    /// Line of lyrics it belongs to, from 0.
    pub verse: u8,
    pub text: String,
    /// The word goes on with the next syllable of the verse.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hyphen: bool,
}

/// More lines than this are dropped on import.
pub const MAX_VERSES: usize = 32;

/// About 8 pt on paper, where a staff is 7 mm high.
pub(crate) const TEXT_SIZE: f32 = 20.0;
pub(crate) const VERSE_GAP: f32 = 23.0;
/// Room between two words, and between two syllables with a hyphen.
const WORD_GAP: f32 = 7.0;
const HYPHEN_GAP: f32 = 11.0;
/// Hyphens repeat at about this distance under long notes.
const HYPHEN_DISTANCE: f32 = 70.0;
/// Least room between the lyrics of a staff and the next staff, for its name and tempo marks.
const ROOM_ABOVE: f32 = 40.0;

/// Clear space between the notes of two staves, with room for a tuplet number.
const NOTES_GAP: f32 = 20.0;
/// What tempo marks leave free over a staff, less the gap under them.
const TEMPO_LEAST: f32 = 26.0 - TEMPO_GAP;

/// Estimated width, on the generous side: the fonts are only known to the frontend.
pub(crate) fn text_width(text: &str) -> f32 {
    let em = |c: char| match c {
        'i' | 'j' | 'l' | 't' | 'f' | '.' | ',' | ';' | ':' | '!' | '\'' | '’' | '|' | ' ' => 0.32,
        'm' | 'w' | 'M' | 'W' | '—' => 0.92,
        c if c.is_uppercase() => 0.74,
        c if (c as u32) < 0x2E80 => 0.53,
        _ => 1.0, // CJK is full width
    };
    text.chars().map(em).sum::<f32>() * TEXT_SIZE
}

/// Keeps the syllables of one staff apart while its notes are being placed.
#[derive(Default)]
pub(crate) struct LyricRoom {
    /// Right end of the last syllable of each verse, with the gap that must follow it.
    ends: Vec<f32>,
}

/// Height of lyrics over their baseline.
const ASCENT: f32 = 14.0;
/// How far a slur bends out past the stems of its notes.
const SLUR_OVER_STEM: f32 = 10.0;

impl LyricRoom {
    /// Leftmost x at which `item` can go without its syllables running into those before them.
    pub(crate) fn earliest_x(&self, item: &StaffItem) -> f32 {
        let fits = |lyric: &Lyric| {
            let end = self.ends.get(lyric.verse as usize)?;
            Some(end + text_width(&lyric.text) * 0.5 - head_center(Some(item), 0.0))
        };
        item.lyrics().iter().filter_map(fits).fold(f32::MIN, f32::max)
    }

    pub(crate) fn place(&mut self, item: &StaffItem, x: f32) {
        for lyric in item.lyrics() {
            let verse = lyric.verse as usize;
            if self.ends.len() <= verse {
                self.ends.resize(verse + 1, f32::MIN);
            }
            let gap = if lyric.hyphen { HYPHEN_GAP } else { WORD_GAP };
            self.ends[verse] = head_center(Some(item), x) + text_width(&lyric.text) * 0.5 + gap;
        }
    }
}

/// Vertical positions within a system, relative to the top line of its first staff. Take them
/// from the whole score, so that every system comes out the same.
#[derive(Debug, Clone, PartialEq)]
pub struct StaffRows {
    /// Top line of each staff.
    pub tops: Vec<f32>,
    /// Baseline of each staff's first line of lyrics.
    pub lyrics: Vec<f32>,
    /// Where a further staff would go.
    pub end: f32,
}

/// Staves can't be brought closer than this, from top line to top line.
const CLOSEST_STAVES: f32 = 5.0 * STAFF_LINE_SPACING;

impl StaffRows {
    /// With the distances that were set by hand, which only count on paper.
    pub fn on_paper(staves: &[Staff]) -> Self {
        let mut rows = Self::new(staves);
        let mut by = 0.0;
        for voices in groups(staves).into_iter().skip(1) {
            by += Self::gap(&rows, staves, voices.start, by);
            for i in voices {
                rows.tops[i] += by;
                rows.lyrics[i] += by;
            }
        }
        rows.end += by;
        rows
    }

    /// How much is added above the staff whose first voice is at `index`. Those before it have
    /// been moved already, by `moved`.
    fn gap(&self, staves: &[Staff], index: usize, moved: f32) -> f32 {
        let distance = self.tops[index] + moved - self.tops[index - 1];
        (staves[index].layout.gap as f32 / PER_UNIT).max(CLOSEST_STAVES - distance)
    }


    pub fn new(staves: &[Staff]) -> Self {
        let mut rows = Self { tops: Vec::new(), lyrics: Vec::new(), end: 0.0 };
        let stems: Vec<StemRoom> =
            staves.iter().zip(placements(staves)).map(|(s, p)| StemRoom::of(s, &p)).collect();
        let mut groups =
            groups(staves).into_iter().map(|range| (&staves[range.clone()], &stems[range])).peekable();
        while let Some((voices, stems)) = groups.next() {
            let top = rows.end;
            let baseline = voices.iter().map(first_baseline).fold(0.0, f32::max);
            let baseline = stems.iter().map(|s| s.below + ASCENT).fold(baseline, f32::max);
            // Texts go between the staff and its lyrics.
            let texts_below: f32 = voices.iter().map(|s| texts::room(&s.items, true)).sum();
            let baseline = if texts_below > 0.0 {
                // and clear of dynamics, which are below the stems
                let has_dynamics = voices.iter().any(|s| s.items.iter().any(|i| matches!(i, StaffItem::Dynamic(_))));
                let dynamics = if has_dynamics { ROOM_UNDER_NOTES } else { 0.0 };
                stems.iter().map(|s| s.below + ASCENT + dynamics).fold(baseline, f32::max) + texts_below
            } else {
                baseline
            };
            // The verses of one voice go below those of the voices before it.
            let mut verses = 0;
            for staff in voices {
                rows.tops.push(top);
                rows.lyrics.push(top + baseline + f32::from(verses) * VERSE_GAP);
                verses += staff.items.iter().flat_map(|i| i.lyrics()).map(|l| l.verse + 1).max().unwrap_or(0);
            }
            let next_texts = groups.peek().map_or(0.0, |next| texts_above(next.0));
            let words = |item: &StaffItem| {
                use StaffItem::{Ending, Flow, Rehearsal, Tempo};
                matches!(item, Tempo(_) | Ending(_) | Flow(_) | Rehearsal(_))
            };
            let next_words = groups.peek().is_some_and(|next| next.0.iter().any(|s| s.items.iter().any(words)));
            let above_next = groups.peek().map_or(ROOM_ABOVE, |next| all_above(next.0, next.1));
            let needed = match verses {
                0 if texts_below + next_texts > 0.0 || next_words => baseline - ASCENT + above_next,
                0 => {
                    // Just enough for the notes, which seldom reach out this far
                    let low = voices.iter().map(lowest_note).chain(stems.iter().map(|s| s.below)).fold(0.0, f32::max);
                    let high = groups.peek().map_or(0.0, |next| highest_ink(next.0, next.1));
                    low + high + NOTES_GAP
                }
                n => baseline + f32::from(n - 1) * VERSE_GAP + 5.0 + above_next,
            };
            rows.end = top + needed.max(STAFF_GAP);
        }
        rows
    }
}

fn texts_above(voices: &[Staff]) -> f32 {
    voices.iter().map(|s| texts::room(&s.items, false)).sum()
}

/// Lines of tempo marks over a staff.
fn tempo_rows(voices: &[Staff]) -> usize {
    let width = |item: &StaffItem| match item {
        StaffItem::Tempo(mark) => Some(tempo_width(mark) * SMALL_TEXT_SCALE),
        _ => None,
    };
    voices.iter().map(|s| texts::rows(&s.items, width)).sum()
}

/// Height of what is drawn over a staff with these voices: the notes, the marks over them, tempo
/// marks, texts and rehearsal marks, from the staff up.
fn all_above(voices: &[Staff], stems: &[StemRoom]) -> f32 {
    ROOM_ABOVE.max(height_above(voices, stems))
}

fn height_above(voices: &[Staff], stems: &[StemRoom]) -> f32 {
    let marks = highest_ink(voices, stems) + voices.iter().map(marks_above).fold(0.0, f32::max);
    let tempo = match tempo_rows(voices) {
        0 => marks,
        rows => marks.max(TEMPO_LEAST) + rows as f32 * TEMPO_ROW,
    };
    let rehearsals = voices.iter().map(|s| rehearsal::room(&s.items)).fold(0.0, f32::max);
    tempo + texts_above(voices) + rehearsals
}

/// Room that high notes, marks and texts over the first staff need on top of what is always there.
/// Bar numbers are counted in even if they are off, so that switching them on doesn't move the music.
pub(crate) fn extra_room_on_top(staves: &[Staff]) -> f32 {
    let Some(first) = groups(staves).into_iter().next() else { return 0.0 };
    let voices = &staves[..first.end];
    let stems: Vec<StemRoom> =
        staves.iter().zip(placements(staves)).take(first.end).map(|(s, p)| StemRoom::of(s, &p)).collect();
    (height_above(voices, &stems) + bar_numbers::ROOM - ROOM_ABOVE).max(0.0)
}

/// How far stems, and slurs around them, reach out of a staff, from its top line.
struct StemRoom {
    above: f32,
    below: f32,
}

impl StemRoom {
    fn of(staff: &Staff, placements: &[Placement]) -> Self {
        let slur = if staff.items.iter().any(is_slurred) { SLUR_OVER_STEM } else { 0.0 };
        let mut room = Self { above: 0.0, below: 0.0 };
        for (item, up) in staff.items.iter().zip(stem_directions(staff, placements)) {
            let ys = item.notes().iter().map(|n| (4 - n.pos) as f32 * STEP_Y);
            match up {
                Some(true) => {
                    let highest = ys.fold(f32::MAX, f32::min);
                    room.above = room.above.max(STEM_LENGTH + slur - highest);
                }
                Some(false) => {
                    let lowest = ys.fold(0.0, f32::max);
                    room.below = room.below.max(lowest + STEM_LENGTH + slur);
                }
                None => {}
            }
        }
        for below in tuplet_brackets(staff, placements) {
            if below {
                room.below = room.below.max(lowest_note(staff)) + BRACKET_ROOM;
            } else {
                room.above = room.above.max(notes_above(staff)).max(0.0) + BRACKET_ROOM;
            }
        }
        room
    }
}

/// How far the notes of these voices reach out of their staff, from its top line.
fn highest_ink(voices: &[Staff], stems: &[StemRoom]) -> f32 {
    voices.iter().map(notes_above).chain(stems.iter().map(|s| s.above)).fold(0.0, f32::max)
}

/// How far the noteheads reach out of a staff, from its top line.
fn notes_above(staff: &Staff) -> f32 {
    let highest = staff.items.iter().flat_map(|i| i.notes()).map(|n| n.pos).max().unwrap_or(0);
    let notes = (highest - 4) as f32 * STEP_Y + 14.0;
    let has_number = staff.items.iter().any(|i| i.multi_rest().is_some());
    if has_number { notes.max(NUMBER_ROOM) } else { notes }
}

/// Height of the marks over the notes of a staff, without its tempo marks and texts.
fn marks_above(staff: &Staff) -> f32 {
    let any = |test: fn(&StaffItem) -> bool| staff.items.iter().any(test);
    let marks = [
        (any(|i| matches!(i, StaffItem::Ending(_))), 30.0),
        (any(|i| *i == StaffItem::Fermata), 22.0),
        (any(|i| matches!(i, StaffItem::Flow(_))), 34.0),
        (any(is_slurred), slurs::ROOM),
    ];
    marks.iter().filter(|(there, _)| *there).map(|(_, height)| height).sum()
}

/// Distance from the top line to the center of the lowest notehead.
fn lowest_note(staff: &Staff) -> f32 {
    let lowest = staff.items.iter().flat_map(|i| i.notes()).map(|n| n.pos).min();
    lowest.map_or(0.0, |pos| 2.0 * STAFF_LINE_SPACING - pos as f32 * STEP_Y)
}

/// Distance from the top line to a baseline that clears everything drawn under the staff but texts.
fn first_baseline(staff: &Staff) -> f32 {
    let bottom = 4.0 * STAFF_LINE_SPACING;
    let notes = lowest_note(staff);
    let dynamic = |item: &StaffItem| matches!(item, StaffItem::Dynamic(_));
    let under_staff = if staff.items.iter().any(dynamic) { 50.0 } else { 34.0 };
    let under_notes = if staff.items.iter().any(dynamic) { ROOM_UNDER_NOTES } else { 0.0 };
    let slurs = if staff.items.iter().any(is_slurred) { slurs::ROOM } else { 0.0 };
    (bottom + under_staff).max(notes + 26.0 + under_notes + slurs)
}

/// Draws the syllables of the notes in `range`, with hyphens between the parts of a word and a
/// line after a word that is held over several notes. `xs` covers the whole staff.
pub(crate) fn draw_lyrics(
    out: &mut Vec<DrawPrimitive>,
    items: &[StaffItem],
    range: Range<usize>,
    xs: &[f32],
    baseline: f32,
    right: f32,
    tags: &mut Tags,
) {
    let text = |out: &mut Vec<DrawPrimitive>, x: f32, y: f32, text: &str| {
        out.push(DrawPrimitive::Text {
            x,
            y,
            text: text.to_string(),
            size: TEXT_SIZE,
            color: "ink".to_string(),
            font: "lyric".to_string(),
            align: "center".to_string(),
        })
    };
    let center = |i: usize| head_center(items.get(i), xs[i]);
    let mut held = Vec::new();
    // Words held on from an earlier system
    if let Some(first) = range.clone().find(|&i| !items[i].notes().is_empty()) {
        for verse in 0..MAX_VERSES as u8 {
            let sung = |i: &usize| items[*i].lyrics().iter().any(|l| l.verse == verse && !l.hyphen);
            let Some(last) = (0..range.start).rev().find(sung).and_then(|i| held_until(items, i, verse)) else {
                continue;
            };
            if last >= range.start {
                let to = if last < range.end { center(last) + 6.0 } else { right };
                held.push((center(first) - 8.0, to, baseline + f32::from(verse) * VERSE_GAP));
            }
        }
    }
    for index in range.clone() {
        for lyric in items[index].lyrics() {
            let y = baseline + f32::from(lyric.verse) * VERSE_GAP;
            let end = center(index) + text_width(&lyric.text) * 0.5;
            tags.add(Part::Syllable(lyric.verse), index, out.len()..out.len() + 1);
            text(out, center(index), y, &lyric.text);
            if lyric.hyphen {
                let next = (index + 1..range.end)
                    .find_map(|i| Some((i, items[i].lyrics().iter().find(|l| l.verse == lyric.verse)?)));
                let next_start = next.map_or(right, |(i, l)| center(i) - text_width(&l.text) * 0.5);
                let room = next_start - end;
                let count = (room / HYPHEN_DISTANCE).floor().max(1.0);
                for i in 0..count as usize {
                    text(out, end + room * (i as f32 + 0.5) / count, y, "-");
                }
            } else if let Some(last) = held_until(items, index, lyric.verse) {
                let to = if last < range.end { center(last) + 6.0 } else { right };
                if to - end > 12.0 {
                    held.push((end + 2.0, to, y));
                }
            }
        }
    }
    for (x1, x2, y) in held {
        out.push(DrawPrimitive::Line {
            x1,
            y1: y,
            x2,
            y2: y,
            color: "ink".to_string(),
            width: 1.0,
        });
    }
}

/// The last note sung on the syllable at `index`, if there is more than the one it stands under.
fn held_until(items: &[StaffItem], index: usize, verse: u8) -> Option<usize> {
    let mut last = index;
    for (i, item) in items.iter().enumerate().skip(index + 1) {
        match item {
            StaffItem::Rest(_) | StaffItem::Space(_) => break,
            StaffItem::Note(_) | StaffItem::Chord(_) if !item.is_grace() => {
                let next_word = item.lyrics().iter().any(|l| l.verse == verse);
                if next_word || !continues(&items[last], item) {
                    break;
                }
                last = i;
            }
            _ => {}
        }
    }
    (last > index).then_some(last)
}

/// Whether `item` is tied or slurred to `previous`, so that both share a syllable.
pub(crate) fn continues(previous: &StaffItem, item: &StaffItem) -> bool {
    let tied = |pos: i32| previous.notes().iter().any(|n| n.tie && n.pos == pos);
    previous.notes().iter().any(|n| n.slur) || item.notes().iter().any(|n| tied(n.pos))
}

/// Splits a verse as typed in NoteWorthy: spaces and line breaks end a word, a hyphen ends a
/// syllable. A hyphen on its own leaves a note without text, which comes back as `None`.
pub fn split_verse(text: &str, verse: u8, underscore_is_space: bool) -> Vec<Option<Lyric>> {
    let mut out = Vec::new();
    let mut syllable = String::new();
    let mut finish = |syllable: &mut String, hyphen: bool| {
        let text = std::mem::take(syllable);
        if !text.is_empty() {
            out.push(Some(Lyric { verse, text, hyphen }));
        } else if hyphen {
            out.push(None);
        }
    };
    for c in text.chars() {
        match c {
            '-' => finish(&mut syllable, true),
            '_' if underscore_is_space => syllable.push(' '),
            c if c.is_whitespace() => finish(&mut syllable, false),
            c => syllable.push(c),
        }
    }
    finish(&mut syllable, false);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{NoteEvent, Score};

    fn sung(text: &str, hyphen: bool) -> StaffItem {
        let lyrics = vec![Lyric { text: text.to_string(), hyphen, verse: 0 }];
        StaffItem::Note(NoteEvent { lyrics, ..Default::default() })
    }

    fn slurred(mut item: StaffItem) -> StaffItem {
        if let StaffItem::Note(note) = &mut item {
            note.slur = true;
        }
        item
    }

    #[test]
    fn verses_split_into_syllables() {
        let verse = split_verse("1._A-maz-ing grace!\nHow - sweet", 0, true);
        let texts: Vec<_> = verse
            .iter()
            .map(|l| l.as_ref().map(|l| (l.text.as_str(), l.hyphen)))
            .collect();
        assert_eq!(
            texts,
            [
                Some(("1. A", true)),
                Some(("maz", true)),
                Some(("ing", false)),
                Some(("grace!", false)),
                Some(("How", false)),
                None,
                Some(("sweet", false)),
            ]
        );
        assert_eq!(split_verse("a_b", 0, false)[0].as_ref().unwrap().text, "a_b");
    }

    #[test]
    fn long_words_push_notes_apart() {
        let mut staff = Score::new_starter().staves.remove(0);
        staff.items = vec![sung("strengthening", false), sung("throughout", false)];
        let xs = &crate::spacing::system_item_xs(&[staff], 0.0)[0];
        let needed = (text_width("strengthening") + text_width("throughout")) * 0.5 + WORD_GAP;
        assert!((xs[1] - xs[0] - needed).abs() < 0.01);
    }

    #[test]
    fn hyphens_join_syllables_and_lines_follow_held_words() {
        let plain = StaffItem::Note(NoteEvent::default());
        let items = [sung("A", true), slurred(sung("men", false)), slurred(plain.clone()), plain];
        let xs = [0.0, 60.0, 120.0, 180.0, 240.0];
        let mut out = Vec::new();
        draw_lyrics(&mut out, &items, 0..4, &xs, 100.0, 300.0, &mut Tags::default());
        let texts: Vec<&str> = out
            .iter()
            .filter_map(|p| match p {
                DrawPrimitive::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["A", "-", "men"]);
        assert!(matches!(out[3], DrawPrimitive::Line { x2, .. } if x2 == 202.0));

        // The word goes on below a system that starts in the middle of it.
        out.clear();
        draw_lyrics(&mut out, &items, 2..4, &xs, 100.0, 300.0, &mut Tags::default());
        assert!(matches!(out[..], [DrawPrimitive::Line { x1, x2, .. }] if x1 == 128.0 && x2 == 202.0));
    }

    #[test]
    fn staves_make_room_for_their_verses() {
        let mut staves = Score::new_starter().staves;
        assert_eq!(StaffRows::new(&staves).tops, [0.0, STAFF_GAP]);
        let mut item = sung("la", false);
        if let StaffItem::Note(note) = &mut item {
            note.lyrics.push(Lyric { verse: 3, ..note.lyrics[0].clone() });
        }
        staves[0].items.push(item);
        let rows = StaffRows::new(&staves);
        assert!(rows.tops[1] >= rows.lyrics[0] + 3.0 * VERSE_GAP + ROOM_ABOVE);

        // More where stems reach out of the staves.
        staves[0].items[3].set_stem_mode(crate::model::StemMode::Down);
        let mut high = StaffItem::Note(NoteEvent { pos: 5, ..Default::default() });
        high.set_stem_mode(crate::model::StemMode::Up);
        staves[1].items.push(high);
        let with_stems = StaffRows::new(&staves);
        assert!(with_stems.lyrics[0] >= rows.lyrics[0]);
        assert!(with_stems.tops[1] - with_stems.lyrics[0] > rows.tops[1] - rows.lyrics[0]);
    }
}
