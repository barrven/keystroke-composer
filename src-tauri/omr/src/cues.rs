//! Tells cue notes, small ones that show what another instrument plays, from those to be played.
//!
//! The transformer reads both alike, and sometimes takes a cue note for a grace note. Here their
//! noteheads are measured on the page. Cue notes come in runs, so each note is judged along with
//! the ones around it.

use crate::parts::Page;
use crate::segments::Head;
use crate::staves::{Staff, LINES};
use crate::symbol::{group_into_chords, Length, Symbol};
use crate::words::{in_order, is_head_of, match_in_order};

/// The area of a normal notehead, in squares of the distance between two lines. Fonts differ by
/// about a tenth.
const NORMAL_AREA: f32 = 1.02;
const WHOLE_AREA: f32 = 1.35;
/// The share of the rectangle around it that a notehead fills.
const OVAL: f32 = 0.75;
/// Higher ones, in distances between two lines, are several heads of a chord.
const SINGLE_HEIGHT: f32 = 1.35;
/// A notehead with this share of the normal area could be either kind. In print, cue notes have
/// 0.4 to 0.65 of it.
const UNDECIDED: f32 = 0.72;
/// Less than this is only a part of a head.
const SMALLEST: f32 = 0.35;
/// Heads of notes to be played have at least this share of the normal area on any page.
const SMALLEST_NORMAL: f32 = 0.8;
/// How much the logarithm of the area varies.
const SPREAD: f32 = 0.1;
/// The most that one notehead says. Others can be damaged, or joined to something else.
const MOST: f32 = 2.5;
/// The most that a small hollow notehead says. Often only a part of a hollow one is found.
const MOST_IF_HOLLOW: f32 = 1.0;
/// What it says if the staff also has a rest for the whole measure, as it has below most cues.
const REST: f32 = 1.5;
/// How unlikely it is that cue notes start or end at a barline or clef, and elsewhere.
const SWITCH_AT_BARLINE: f32 = 1.5;
const SWITCH: f32 = 4.0;
/// A grace note within cue notes is smaller than this share of their area.
const GRACE_IN_CUE: f32 = 0.7;

/// Marks the cue notes of a page. `systems` has the staves of each line.
pub fn mark_cues(page: &mut Page, systems: &[Vec<Vec<usize>>], staves: &[Staff], heads: &[Head]) {
    let mut lines: Vec<(&mut Vec<Symbol>, bool, Vec<Option<f32>>)> = Vec::new();
    for (numbers, line) in systems.iter().flatten().zip(page.iter_mut().flatten()) {
        let sizes = numbers.iter().enumerate().map(|(index, &number)| {
            let staff = &staves[number];
            let own: Vec<&Head> = heads.iter().filter(|head| is_head_of(head, staff, staves)).collect();
            sizes_of(&line.symbols, index > 0, staff, &own)
        });
        // Each symbol is in one of the two staves of a grand staff.
        let sizes = sizes.reduce(|a, b| a.into_iter().zip(b).map(|(a, b)| a.or(b)).collect());
        lines.push((&mut line.symbols, numbers.len() > 1, sizes.unwrap_or_default()));
    }
    let normal = normal_size(lines.iter().flat_map(|(_, _, sizes)| sizes.iter().flatten().copied()).collect());
    for (symbols, is_grand_staff, sizes) in lines {
        let sizes: Vec<Option<f32>> = sizes.into_iter().map(|size| Some(size? / normal)).collect();
        for is_lower in [false, true].into_iter().take(1 + is_grand_staff as usize) {
            mark_runs(symbols, is_lower, &sizes);
            separate_rests(symbols, is_lower);
        }
    }
}

/// The size of the notes to be played. Less of each head is found on small or blurred pages. Cue
/// notes can be more than half of a page, but hardly three quarters.
fn normal_size(mut sizes: Vec<f32>) -> f32 {
    sizes.sort_by(f32::total_cmp);
    sizes.get(sizes.len() * 3 / 4).map_or(1.0, |size| size.clamp(SMALLEST_NORMAL, 1.0))
}

/// The area of each note's head as a share of a normal one.
fn sizes_of(symbols: &[Symbol], is_lower: bool, staff: &Staff, heads: &[&Head]) -> Vec<Option<f32>> {
    // Notes that start together, with their heights in steps above the lowest line.
    let across = in_order(symbols);
    let mut chords: Vec<(f32, Vec<(usize, Option<f32>)>)> = Vec::new();
    let mut lowest = None;
    let mut is_open = false;
    let mut joins = false;
    for (i, symbol) in symbols.iter().enumerate() {
        if symbol.rhythm == "chord" {
            joins = true;
            continue;
        }
        is_open &= std::mem::take(&mut joins);
        if symbol.is_lower() != is_lower {
            continue;
        }
        if symbol.is_clef() {
            lowest = step_of_lowest_line(&symbol.rhythm);
        }
        let (true, Some(x)) = (symbol.is_note(), across[i]) else {
            continue;
        };
        if !is_open {
            chords.push((x, Vec::new()));
            is_open = true;
        }
        let height = step_of(&symbol.pitch).zip(lowest).map(|(step, lowest)| (step - lowest) as f32);
        chords.last_mut().expect("has one").1.push((i, height));
    }

    // Heads above each other, with the same heights.
    let unit = staff.unit;
    let height_of = |head: &Head| (staff.lines_at(head.x)[LINES - 1] - head.y) / unit * 2.0;
    let mut sorted: Vec<&Head> = heads.to_vec();
    sorted.sort_by(|a, b| a.x.total_cmp(&b.x));
    let mut columns: Vec<Vec<&Head>> = Vec::new();
    for head in sorted {
        match columns.last_mut() {
            Some(column) if head.x - column[0].x < 0.7 * unit => column.push(head),
            _ => columns.push(vec![head]),
        }
    }

    let nearest = |column: &[&Head], height: f32| -> (usize, f32) {
        let distances = column.iter().map(|head| (height_of(head) - height).abs());
        distances.enumerate().min_by(|a, b| a.1.total_cmp(&b.1)).expect("columns have heads")
    };
    let pairs = match_in_order(chords.len(), columns.len(), 8.0, 4.0, |chord, column| {
        let (x, notes) = &chords[chord];
        let across = (x - columns[column][0].x).abs().min(12.0 * unit) / unit / 2.0;
        let known = || notes.iter().filter_map(|(_, height)| *height);
        let up = known().map(|height| nearest(&columns[column], height).1.min(4.0)).sum::<f32>();
        across + 0.75 * up / known().count().max(1) as f32
    });

    let mut sizes = vec![None; symbols.len()];
    for ((_, notes), column) in chords.iter().zip(pairs) {
        let Some(column) = column.map(|c| &columns[c]) else {
            continue;
        };
        let found: Vec<Option<(usize, f32)>> =
            notes.iter().map(|(_, height)| height.map(|height| nearest(column, height))).collect();
        for ((note, _), head) in notes.iter().zip(&found) {
            let Some((head, distance)) = *head else {
                continue;
            };
            // Heads of a chord can touch, and count as one.
            let is_several = column[head].height > SINGLE_HEIGHT * unit;
            let sharing = if is_several { found.iter().flatten().filter(|(other, _)| *other == head).count() } else { 1 };
            if distance > if sharing > 1 { 3.0 } else { 1.5 } {
                continue;
            }
            let kern = symbols[*note].value().kern;
            let normal = if kern <= 1 { WHOLE_AREA } else { NORMAL_AREA };
            let mut area = column[head].area;
            if kern <= 2 {
                // Some of a hollow head can be missing.
                area = area.max(OVAL * column[head].width * column[head].height);
            }
            sizes[*note] = Some(area / sharing as f32 / (unit * unit) / normal);
        }
    }
    sizes
}

/// Counted from C0.
fn step_of(pitch: &str) -> Option<i32> {
    let mut chars = pitch.chars();
    let step = "CDEFGAB".find(chars.next()?)? as i32;
    Some(step + 7 * chars.as_str().parse::<i32>().ok()?)
}

/// For a clef such as `clef_G2`. Pitches are read as if it had no 8 above or below.
fn step_of_lowest_line(clef: &str) -> Option<i32> {
    let mut name = clef.strip_prefix("clef_")?.chars();
    let sign = match name.next()? {
        'G' => step_of("G4"),
        'F' => step_of("F3"),
        'C' => step_of("C4"),
        _ => None,
    }?;
    Some(sign - 2 * (name.next()?.to_digit(10)? as i32 - 1))
}

/// Notes of one voice that start together.
struct Chord {
    notes: Vec<usize>,
    /// How much more likely each of its heads is that of a cue note, where one was found.
    says: Vec<f32>,
    measure: usize,
}

/// Finds the most likely runs of cue notes.
fn mark_runs(symbols: &mut [Symbol], is_lower: bool, sizes: &[Option<f32>]) {
    let own = |symbol: &Symbol| symbol.is_note() && symbol.is_lower() == is_lower;
    let mut lengths: Vec<Length> = symbols.split_inclusive(Symbol::is_barline).map(measure_length).collect();
    let mut sorted = lengths.clone();
    sorted.sort();
    let typical = sorted.get(sorted.len() / 2).copied().unwrap_or_default();
    // Grace notes are always small, so they follow the others, unless they are just what their
    // measure lacks.
    let has_rest: Vec<bool> =
        symbols.split_inclusive(Symbol::is_barline).map(|m| lone_rest(m, is_lower).is_some()).collect();
    let is_missing = missing_notes(symbols, is_lower, &lengths, typical);
    let mut chords: Vec<Chord> = Vec::new();
    let mut measures = vec![0; symbols.len()];
    let mut measure = 0;
    // The first of the chords that start together.
    let mut first = 0;
    for (i, symbol) in symbols.iter().enumerate() {
        measures[i] = measure;
        measure += symbol.is_barline() as usize;
        if symbol.rhythm != "chord" && i.checked_sub(1).is_none_or(|before| symbols[before].rhythm != "chord") {
            first = chords.len();
        }
        if own(symbol) && (!symbol.is_grace() || is_missing[i]) {
            let size = sizes[i].filter(|size| *size > SMALLEST);
            let most = if symbol.value().kern <= 2 { MOST_IF_HOLLOW } else { MOST };
            let says = size.map(|size| ((UNDECIDED.ln() - size.ln()) / SPREAD).clamp(-MOST, most));
            let same = chords[first..].iter_mut().find(|c| {
                let other = &symbols[c.notes[0]];
                other.position == symbol.position && other.is_grace() == symbol.is_grace()
            });
            match same {
                Some(chord) => {
                    chord.notes.push(i);
                    chord.says.extend(says);
                }
                None => chords.push(Chord { notes: vec![i], says: says.into_iter().collect(), measure: measures[i] }),
            }
        }
    }

    // The best score so far if a chord is to be played, and if it is one of cue notes.
    let mut best = [0.0, -SWITCH_AT_BARLINE];
    let mut before = Vec::new();
    for (n, chord) in chords.iter().enumerate() {
        // Another instrument often needs another clef.
        let between = |last: &Chord| last.notes[0]..chord.notes[0];
        let is_new = n.checked_sub(1).is_none_or(|last| {
            symbols[between(&chords[last])].iter().any(|s| s.is_barline() || s.is_clef())
        });
        let switch = if is_new { SWITCH_AT_BARLINE } else { SWITCH };
        let from = [best[1] - switch > best[0], best[1] >= best[0] - switch];
        before.push(from);
        let reach = |kind: usize| {
            if from[kind] == (kind == 1) { best[kind] } else { best[1 - kind] - switch }
        };
        let heads = chord.says.iter().sum::<f32>().clamp(-MOST, MOST);
        let says = heads + if has_rest[chord.measure] { REST } else { 0.0 };
        best = [reach(0) - says, reach(1) + says];
    }
    let mut is_cue = best[1] - SWITCH_AT_BARLINE > best[0];
    for (chord, before) in chords.iter().zip(before).rev() {
        for &i in &chord.notes {
            if is_cue && symbols[i].is_grace() {
                symbols[i].rhythm = symbols[i].rhythm.replace('G', "");
                lengths[chord.measure] += symbols[i].length();
            }
            symbols[i].is_cue = is_cue;
        }
        is_cue = before[is_cue as usize];
    }

    // A grace note stands before a note, so one without is a cue note that was read wrong, as is
    // one between cue notes of the same size. Where cue notes end, it is one if its measure is too
    // short without it.
    for i in 0..symbols.len() {
        if !own(&symbols[i]) || !symbols[i].is_grace() {
            continue;
        }
        let near = || {
            let here = chords.iter().filter(|chord| chord.measure == measures[i]);
            here.flat_map(|chord| chord.notes.iter().copied()).filter(|&n| n != i && !symbols[n].is_grace())
        };
        let mut around: Vec<f32> = near().filter(|n| symbols[*n].is_cue).filter_map(|n| sizes[n]).collect();
        around.sort_by(f32::total_cmp);
        if around.get(around.len() / 2).zip(sizes[i]).is_some_and(|(cue, size)| size < GRACE_IN_CUE * cue) {
            continue;
        }
        let cue = |n: Option<usize>| n.map(|n| symbols[n].is_cue);
        let plain = Symbol { rhythm: symbols[i].rhythm.replace('G', ""), is_cue: true, ..symbols[i].clone() };
        let length = &mut lengths[measures[i]];
        let fits = match (cue(near().rfind(|n| *n < i)), cue(near().find(|n| *n > i))) {
            (Some(a), Some(b)) if a != b => *length + plain.length() <= typical,
            (a, b) => a.or(b) != Some(false),
        };
        if fits {
            *length += plain.length();
            symbols[i] = plain;
        }
    }
}

/// The grace notes that would give a measure which is too short its length if they were notes of
/// their own: all of them, or some that follow each other.
fn missing_notes(symbols: &[Symbol], is_lower: bool, lengths: &[Length], typical: Length) -> Vec<bool> {
    let mut result = vec![false; symbols.len()];
    let mut start = 0;
    for (measure, &length) in symbols.split_inclusive(Symbol::is_barline).zip(lengths) {
        let mut runs: Vec<Vec<usize>> = Vec::new();
        let mut goes_on = false;
        for (i, symbol) in measure.iter().enumerate().filter(|(_, s)| s.is_timed()) {
            let is_grace = symbol.is_grace() && symbol.is_lower() == is_lower;
            match runs.last_mut() {
                Some(run) if is_grace && goes_on => run.push(start + i),
                _ if is_grace => runs.push(vec![start + i]),
                _ => {}
            }
            goes_on = is_grace;
        }
        let plain = |i: &usize| Symbol::new(symbols[*i].rhythm.replace('G', "")).length();
        let fits = |run: &Vec<usize>| length + run.iter().map(plain).sum::<Length>() == typical;
        let all = vec![runs.concat()];
        for &i in all.iter().chain(&runs).find(|run| !run.is_empty() && fits(run)).into_iter().flatten() {
            result[i] = true;
        }
        start += measure.len();
    }
    result
}

/// From the notes and rests that start one after another.
fn measure_length(symbols: &[Symbol]) -> Length {
    let chords = group_into_chords(symbols);
    let shortest = |chord: &Vec<Symbol>| {
        chord.iter().map(Symbol::length).filter(|l| *l > Length::from(0)).min().unwrap_or_default()
    };
    chords.iter().map(shortest).sum()
}

/// The only whole rest of a staff in a measure that also has notes there.
fn lone_rest(measure: &[Symbol], is_lower: bool) -> Option<usize> {
    let own = |s: &Symbol| s.is_timed() && s.is_lower() == is_lower;
    let is_whole = |s: &Symbol| matches!(s.rhythm.as_str(), "rest_0" | "rest_1");
    let mut rests = (0..measure.len()).filter(|&i| own(&measure[i]) && is_whole(&measure[i]));
    let rest = rests.next().filter(|_| rests.next().is_none())?;
    measure.iter().any(|s| own(s) && s.is_note()).then_some(rest)
}

/// In a measure with nothing but cue notes, the rest that fills it is a voice of its own.
fn separate_rests(symbols: &mut [Symbol], is_lower: bool) {
    let (first, second) = if is_lower { ("lower", "lower2") } else { ("upper", "upper2") };
    for measure in symbols.split_inclusive_mut(Symbol::is_barline) {
        let own = |s: &Symbol| s.is_timed() && s.is_lower() == is_lower;
        let Some(rest) = lone_rest(measure, is_lower) else {
            continue;
        };
        if measure.iter().all(|s| !own(s) || !s.is_note() || s.is_cue) {
            measure.iter_mut().filter(|s| own(s)).for_each(|s| s.position = first.to_string());
            measure[rest].position = second.to_string();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Marks the symbols given as `rhythm` or `rhythm:size`, and returns the rhythms with a `c`
    /// before those of cue notes.
    fn marked(line: &str) -> String {
        let (mut symbols, mut sizes) = (Vec::new(), Vec::new());
        for word in line.split(' ') {
            let (rhythm, size) = word.split_once(':').unwrap_or((word, ""));
            symbols.push(Symbol::from_parts([rhythm, "B4", "_", "_", "_", "upper"]));
            sizes.push(size.parse().ok());
        }
        mark_runs(&mut symbols, false, &sizes);
        let names = symbols.iter().map(|s| format!("{}{}", if s.is_cue { "c" } else { "" }, s.rhythm));
        names.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn small_notes_in_a_row_are_cue_notes() {
        assert_eq!(
            marked("note_2:1.0 note_2:0.95 barline note_4:0.6 note_4:0.55 note_2:0.65 barline note_1:1.0"),
            "note_2 note_2 barline cnote_4 cnote_4 cnote_2 barline note_1"
        );
        // Up to a change of clef, with a chord in which one head is unclear
        assert_eq!(
            marked("note_4:0.6 chord note_4:0.6 chord note_4:0.73 clef_F4 note_4:1.0 note_2:1.1 barline"),
            "cnote_4 chord cnote_4 chord cnote_4 clef_F4 note_4 note_2 barline"
        );
    }

    #[test]
    fn a_damaged_head_is_no_cue_note() {
        let line = "note_4:1.0 note_4:0.5 note_2:1.0 barline note_1:0.5 barline note_4:0.2 note_2.:1.0";
        assert!(!marked(line).contains("cnote"), "{}", marked(line));
    }

    #[test]
    fn a_rest_for_the_whole_measure_speaks_for_cue_notes() {
        assert_eq!(marked("note_1:0.6 chord rest_1 barline"), "cnote_1 chord rest_1 barline");
        assert_eq!(marked("note_1:1.0 chord rest_1 barline"), "note_1 chord rest_1 barline");
    }

    #[test]
    fn cue_notes_read_as_grace_notes_get_their_length() {
        let bar = "note_2:1.0 note_2:1.0 barline";
        let line = format!("{bar} note_4:0.6 note_8G:0.6 note_8:0.6 note_2:0.6 barline {bar}");
        assert!(marked(&line).contains("cnote_4 cnote_8 cnote_8 cnote_2"));
        // A real one is smaller still, and others are left alone.
        let line = format!("{bar} note_4:0.6 note_8G:0.36 note_4:0.6 note_2:0.6 barline note_8G:0.55 note_2:1.0 note_2:1.0");
        assert_eq!(marked(&line).matches("note_8G").count(), 2);
    }

    #[test]
    fn blurred_pages_have_smaller_heads() {
        assert_eq!(normal_size(vec![0.8, 0.85, 0.9, 0.92]), 0.92);
        assert_eq!(normal_size(vec![0.5; 9]), SMALLEST_NORMAL);
        assert_eq!(normal_size(Vec::new()), 1.0);
    }
}
