//! Typing words under the notes. Text goes in as it is typed: a space ends a word and a hyphen
//! ends a syllable, and either one moves on to the next note.

use serde::{Deserialize, Serialize};

use crate::layout::head_center;
use crate::lyrics::{continues, split_verse, text_width, Lyric, MAX_VERSES, TEXT_SIZE, VERSE_GAP};
use crate::model::{Score, StaffItem};
use crate::page_view::PageMap;
use crate::voices::group;

/// Where to go from a syllable, leaving its hyphen as it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LyricMove {
    /// To the next note, also one that is held on from the note before it.
    Next,
    Previous,
    /// To the next note that takes a syllable of its own, as typing a space does.
    Forward,
    Back,
    VerseUp,
    VerseDown,
    Done,
}

/// Where `StartLyrics` puts the text field: on the note at the cursor or the next one, and from
/// the end of the staff on the first note without words. `None` when there are no notes.
pub fn start(items: &[StaffItem], cursor: usize) -> Option<usize> {
    if items.get(cursor).is_some_and(takes_text) {
        return Some(cursor);
    }
    let first = (0..items.len()).find(|&i| is_sung(items, i, 0))?;
    let from = if cursor < items.len() {
        cursor
    } else {
        match items.iter().rposition(|item| lyric(item, 0).is_some()) {
            Some(last) => last + 1,
            None => first,
        }
    };
    Some((from..items.len()).find(|&i| is_sung(items, i, 0)).unwrap_or(first))
}

/// Staff, item and verse of the syllable at a point on the page, or of the note that would get
/// one there: in a line of lyrics, or where the first line under a staff would go.
pub(crate) fn at_point(score: &Score, map: &PageMap, x: f32, y: f32) -> Option<(usize, usize, u8)> {
    /// Furthest a point can be from a note without a syllable.
    const REACH: f32 = 30.0;
    let (line, x, y) = map.at(x, y);
    let xs = &line.xs;
    let has_lyrics = |staff: usize| verses(&score.staves[staff].items) > 0;
    let mut best: Option<(f32, (usize, usize, u8))> = None;
    for (index, staff) in score.staves.iter().enumerate() {
        // A voice without words has no line of its own when another voice has some.
        if !has_lyrics(index) && group(&score.staves, index).any(has_lyrics) {
            continue;
        }
        let first_verse = line.top_y + map.rows.lyrics[index] - TEXT_SIZE * 0.8;
        let verse = ((y - first_verse) / VERSE_GAP).floor();
        if verse < 0.0 || verse >= f32::from(verses(&staff.items).max(1)) {
            continue;
        }
        let verse = verse as u8;
        for (i, item) in line.ranges[index].clone().map(|i| (i, &staff.items[i])).filter(|(_, item)| takes_text(item)) {
            let distance = (head_center(Some(item), xs[index][i]) - x).abs();
            // On a word, that word counts, even if another note is nearer.
            let word = lyric(item, verse).map_or(0.0, |l| text_width(&l.text) * 0.5 + 3.0);
            let miss = (distance - word).max(0.0);
            if miss <= REACH && best.is_none_or(|(nearest, _)| miss < nearest) {
                best = Some((miss, (index, i, verse)));
            }
        }
    }
    best.map(|(_, place)| place)
}

/// The number of lines of lyrics under a staff.
fn verses(items: &[StaffItem]) -> u8 {
    items.iter().flat_map(|i| i.lyrics()).map(|l| l.verse + 1).max().unwrap_or(0)
}

/// The text to edit, with spaces inside a syllable shown as underscores.
pub fn shown_text(items: &[StaffItem], at: usize, verse: u8) -> String {
    let lyric = items.get(at).and_then(|item| lyric(item, verse));
    lyric.map(|l| l.text.replace(' ', "_")).unwrap_or_default()
}

/// Puts typed or pasted text on the note at `at` and those after it. Returns the note to go on
/// from, or the end of the staff, and how many syllables found no note.
pub fn type_text(items: &mut [StaffItem], at: usize, verse: u8, text: &str) -> (usize, usize) {
    let moves_on = text.ends_with(|c: char| c == '-' || c.is_whitespace());
    let mut syllables = split_verse(text, verse, true);
    if syllables.is_empty() {
        syllables.push(None);
    }
    let mut at = if items.get(at).is_some_and(takes_text) { at } else { next(items, at, verse) };
    let count = syllables.len();
    for (i, syllable) in syllables.into_iter().enumerate() {
        if i > 0 {
            at = next(items, at, verse);
        }
        if at == items.len() {
            return (at, if syllable.is_some() || i + 1 < count { count - i } else { 0 });
        }
        put(&mut items[at], verse, syllable);
    }
    (if moves_on { next(items, at, verse) } else { at }, 0)
}

/// Puts `text` on the note at `at`, unless it is `None`, and returns the new place and verse.
pub fn leave(
    items: &mut [StaffItem],
    at: usize,
    verse: u8,
    text: Option<&str>,
    to: LyricMove,
) -> (usize, u8) {
    if let Some(text) = text.filter(|_| items.get(at).is_some_and(takes_text)) {
        let hyphen = lyric(&items[at], verse).is_some_and(|l| l.hyphen);
        let text = text.replace('_', " ").trim().to_string();
        let syllable = (!text.is_empty()).then_some(Lyric { verse, text, hyphen });
        put(&mut items[at], verse, syllable);
    }
    let after = || (at + 1).min(items.len())..items.len();
    let before = || (0..at.min(items.len())).rev();
    match to {
        LyricMove::Next => (after().find(|&i| takes_text(&items[i])).unwrap_or(items.len()), verse),
        LyricMove::Previous => (before().find(|&i| takes_text(&items[i])).unwrap_or(at), verse),
        LyricMove::Forward => (next(items, at, verse), verse),
        LyricMove::Back => (before().find(|&i| is_sung(items, i, verse)).unwrap_or(at), verse),
        LyricMove::VerseUp => (at, verse.saturating_sub(1)),
        LyricMove::VerseDown => {
            // One line past those in use, so that none is left empty in between.
            (at, (verse + 1).min(verses(items)).min(MAX_VERSES as u8 - 1))
        }
        LyricMove::Done => (at, verse),
    }
}

fn lyric(item: &StaffItem, verse: u8) -> Option<&Lyric> {
    item.lyrics().iter().find(|l| l.verse == verse)
}

fn takes_text(item: &StaffItem) -> bool {
    !item.notes().is_empty() && !item.is_grace()
}

/// Whether typing stops at this note: not when it holds on the syllable of the note before it.
fn is_sung(items: &[StaffItem], at: usize, verse: u8) -> bool {
    let item = &items[at];
    if !takes_text(item) {
        return false;
    }
    let mut before = items[..at].iter().rev();
    let previous = before.find(|i| matches!(i, StaffItem::Rest(_) | StaffItem::Space(_)) || takes_text(i));
    lyric(item, verse).is_some() || !previous.is_some_and(|p| continues(p, item))
}

fn next(items: &[StaffItem], at: usize, verse: u8) -> usize {
    (at + 1..items.len()).find(|&i| is_sung(items, i, verse)).unwrap_or(items.len())
}

/// Replaces the syllable of one verse, or takes it away.
fn put(item: &mut StaffItem, verse: u8, syllable: Option<Lyric>) {
    let notes = match item {
        StaffItem::Note(note) => std::slice::from_mut(note),
        StaffItem::Chord(notes) => notes,
        _ => return,
    };
    // A chord keeps all its syllables on one note.
    let holder = notes.iter().position(|n| !n.lyrics.is_empty()).unwrap_or(0);
    let lyrics = &mut notes[holder].lyrics;
    lyrics.retain(|l| l.verse != verse);
    lyrics.extend(syllable);
    lyrics.sort_by_key(|l| l.verse);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::first_staff_top;
    use crate::lyrics::StaffRows;
    use crate::selection::item_xs;
    use crate::model::{Duration, NoteEvent};

    fn note() -> StaffItem {
        StaffItem::Note(NoteEvent::default())
    }

    fn tune(notes: usize) -> Vec<StaffItem> {
        vec![note(); notes]
    }

    /// Syllables of a verse, `.` for a note without one.
    fn words(items: &[StaffItem], verse: u8) -> String {
        let sung = items.iter().map(|item| match lyric(item, verse) {
            Some(l) => format!("{}{}", l.text, if l.hyphen { "-" } else { " " }),
            None => ". ".to_string(),
        });
        sung.collect::<String>().trim_end().to_string()
    }

    #[test]
    fn a_space_or_hyphen_moves_on() {
        let mut items = tune(4);
        assert_eq!(type_text(&mut items, 0, 0, "A-"), (1, 0));
        assert_eq!(type_text(&mut items, 1, 0, "men "), (2, 0));
        assert_eq!(type_text(&mut items, 2, 0, " "), (3, 0)); // leaves a note without words
        assert_eq!(type_text(&mut items, 3, 0, "1._so"), (3, 0));
        assert_eq!(words(&items, 0), "A-men . 1. so");
        assert_eq!(shown_text(&items, 3, 0), "1._so");
    }

    #[test]
    fn pasted_verses_spread_over_the_notes() {
        let mut items = tune(5);
        assert_eq!(type_text(&mut items, 0, 1, "A-maz-ing\ngrace, how sweet the"), (5, 2));
        assert_eq!(words(&items, 1), "A-maz-ing grace, how");
        assert_eq!(words(&items, 0), ". . . . .");
        assert_eq!(type_text(&mut items, 5, 0, "more "), (5, 1));
        assert_eq!(type_text(&mut items, 5, 0, " "), (5, 0));
    }

    #[test]
    fn held_notes_graces_and_rests_are_passed_over() {
        let mut items = tune(6);
        if let StaffItem::Note(first) = &mut items[0] {
            first.slur = true;
        }
        if let StaffItem::Note(third) = &mut items[2] {
            third.grace = true;
        }
        items[3] = StaffItem::Rest(Duration::default());
        assert_eq!(type_text(&mut items, 0, 0, "oh "), (4, 0));
        // Reached on purpose, a held note takes a syllable and is then no longer passed over.
        assert_eq!(leave(&mut items, 0, 0, Some("oh"), LyricMove::Next), (1, 0));
        type_text(&mut items, 1, 0, "my ");
        assert_eq!(leave(&mut items, 0, 0, Some("oh"), LyricMove::Forward), (1, 0));
        assert_eq!(leave(&mut items, 4, 0, None, LyricMove::Back), (1, 0));
    }

    #[test]
    fn leaving_a_syllable_keeps_its_hyphen() {
        let mut items = tune(2);
        type_text(&mut items, 0, 0, "A-men");
        assert_eq!(leave(&mut items, 0, 0, Some("Ah"), LyricMove::Next), (1, 0));
        assert_eq!(leave(&mut items, 1, 0, None, LyricMove::Previous), (0, 0));
        assert_eq!(words(&items, 0), "Ah-men");
        leave(&mut items, 0, 0, Some(""), LyricMove::Done);
        assert_eq!(words(&items, 0), ". men");
    }

    #[test]
    fn verses_open_one_at_a_time() {
        let mut items = tune(1);
        assert_eq!(leave(&mut items, 0, 0, None, LyricMove::VerseDown), (0, 0));
        assert_eq!(leave(&mut items, 0, 0, Some("la"), LyricMove::VerseDown), (0, 1));
        assert_eq!(leave(&mut items, 0, 1, None, LyricMove::VerseDown), (0, 1));
        assert_eq!(leave(&mut items, 0, 1, Some("lo"), LyricMove::VerseUp), (0, 0));
        assert_eq!((words(&items, 0), words(&items, 1)), ("la".into(), "lo".into()));
    }

    #[test]
    fn starts_at_the_cursor_or_where_the_words_stopped() {
        let mut items = tune(3);
        items.insert(0, StaffItem::KeySignature(0));
        assert_eq!(start(&items, 0), Some(1));
        assert_eq!(start(&items, 2), Some(2));
        assert_eq!(start(&items, 4), Some(1));
        type_text(&mut items, 1, 0, "la la");
        assert_eq!(start(&items, 4), Some(3));
        type_text(&mut items, 3, 0, "la");
        assert_eq!(start(&items, 4), Some(1));
        assert_eq!(start(&items[..1], 1), None);
    }

    #[test]
    fn chords_keep_their_syllables_on_one_note() {
        let mut items = vec![StaffItem::Chord(vec![NoteEvent::default(); 2])];
        if let StaffItem::Chord(notes) = &mut items[0] {
            notes[1].lyrics.push(Lyric { verse: 1, text: "b".into(), hyphen: false });
        }
        type_text(&mut items, 0, 0, "a");
        let verses: Vec<u8> = items[0].lyrics().iter().map(|l| l.verse).collect();
        assert_eq!(verses, [0, 1]);
    }

    #[test]
    fn finds_the_word_at_a_point() {
        let mut score = Score::new_starter();
        for staff in &mut score.staves {
            staff.items = tune(3);
        }
        type_text(&mut score.staves[0].items, 0, 0, "strength is");
        type_text(&mut score.staves[0].items, 0, 1, "a b c");
        let xs = item_xs(&score);
        let center = |i: usize| head_center(score.staves[0].items.get(i), xs[0][i]);
        let line = |staff: usize, verse: f32| {
            let rows = StaffRows::new(&score.staves);
            first_staff_top(&score) + rows.lyrics[staff] + verse * VERSE_GAP - 5.0
        };
        assert_eq!(at_point(&score, &PageMap::strip(&score), center(1), line(0, 1.0)), Some((0, 1, 1)));
        // The end of a long word, and a note without one
        let end = center(0) + text_width("strength") * 0.5;
        assert_eq!(at_point(&score, &PageMap::strip(&score), end, line(0, 0.0)), Some((0, 0, 0)));
        assert_eq!(at_point(&score, &PageMap::strip(&score), center(2), line(0, 0.0)), Some((0, 2, 0)));
        // Under a staff without lyrics there is room for a first line.
        assert_eq!(at_point(&score, &PageMap::strip(&score), center(1), line(1, 0.0)), Some((1, 1, 0)));
        assert_eq!(at_point(&score, &PageMap::strip(&score), center(1), line(1, 1.0)), None);
        assert_eq!(at_point(&score, &PageMap::strip(&score), center(1), line(0, 0.0) - 60.0), None);
        assert_eq!(at_point(&score, &PageMap::strip(&score), center(2) + 200.0, line(0, 0.0)), None);
    }
}
