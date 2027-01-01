//! Tells what the text on a page is for, and gives lyrics, tempo marks and other words to the notes
//! that they belong to.

use crate::image::Image;
use crate::marks::Mark;
use crate::parts::Line;
use crate::segments::Head;
use crate::staves::Staff;
use crate::symbol::{Syllable, Symbol, WedgeEnd, Words};
use crate::text::{TextLine, INK};
use crate::wedges::Wedge;

/// Text that is less certain is mostly notes and clefs that look like letters.
const LEAST_CERTAINTY: f32 = 0.85;
/// The heights of text and the distances here are in distances between staff lines.
const FARTHEST_LYRICS: f32 = 11.0;
const FARTHEST_WORDS: f32 = 9.0;
const FARTHEST_OTHER_WORDS: f32 = 5.0;
/// How far a syllable may be from its note.
const FARTHEST_NOTE: f32 = 5.0;
/// This share of the words must be under notes, or it is an ordinary sentence.
const UNDER_NOTES: f32 = 0.6;
/// Fewer words than this can be close together by chance.
const SENTENCE: usize = 5;

/// What stands above the music of the first page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heading {
    pub title: Option<String>,
    pub composer: Option<String>,
    pub lyricist: Option<String>,
}

/// A line of the score, with its staves on the page.
struct Place<'a> {
    staves: Vec<&'a Staff>,
    system: usize,
    line: usize,
}

/// A piece of text between two spaces, or between hyphens.
#[derive(Clone, Debug, PartialEq)]
struct Piece {
    text: String,
    left: f32,
    right: f32,
    /// A hyphen follows it.
    goes_on: bool,
}

/// Texts at the same height.
pub struct Row<'a> {
    pub texts: Vec<&'a TextLine>,
}

impl Row<'_> {
    fn middle(&self) -> f32 {
        self.texts.iter().map(|t| center_y(t)).sum::<f32>() / self.texts.len() as f32
    }

    fn height(&self) -> f32 {
        self.texts.iter().map(|t| t.height).sum::<f32>() / self.texts.len() as f32
    }
}

pub fn center_y(text: &TextLine) -> f32 {
    text.y_at((text.left + text.right) / 2.0)
}

/// Adds the wedges to the notes above or below them.
pub fn add_wedges(wedges: &[Wedge], staves: &[Staff], systems: &[Vec<Vec<usize>>], page: &mut [Vec<Line>]) {
    for wedge in wedges {
        let across = (wedge.left + wedge.right) / 2.0;
        let distance = |&(.., staff): &(usize, usize, usize, usize)| {
            let lines = staves[staff].lines_at(across);
            (lines[0] - wedge.middle).max(wedge.middle - lines[4]) / staves[staff].unit
        };
        let all = systems.iter().enumerate().flat_map(|(system, lines)| {
            lines.iter().enumerate().flat_map(move |(line, numbers)| {
                numbers.iter().enumerate().map(move |(i, &staff)| (system, line, i, staff))
            })
        });
        let nearest = all.min_by(|a, b| distance(a).total_cmp(&distance(b)));
        let Some((system, line, i, staff)) = nearest.filter(|s| distance(s) < FARTHEST_WORDS) else {
            continue;
        };
        let unit = staves[staff].unit;
        // Between the staves of a piano it is for both.
        let is_between = i > 0 && wedge.middle < staves[staff].lines_at(across)[0];
        let is_lower = i > 0 && !is_between;
        let symbols = &mut page[system][line].symbols;
        let across = in_order(symbols);
        let timed: Vec<(usize, f32)> = (0..symbols.len())
            .filter(|&i| symbols[i].is_timed() && !symbols[i].is_grace() && symbols[i].is_lower() == is_lower)
            .filter_map(|i| Some((i, across[i]?)))
            .collect();
        let first = timed.iter().find(|(_, x)| *x > wedge.left - 1.5 * unit);
        let last = timed.iter().rev().find(|(_, x)| *x < wedge.right + 0.5 * unit);
        if let (Some(&(first, from)), Some(&(last, to))) = (first, last) {
            if from <= to {
                let kind = if wedge.is_crescendo { WedgeEnd::Crescendo } else { WedgeEnd::Diminuendo };
                symbols[first].wedges.push(kind);
                symbols[last].wedges.push(WedgeEnd::Stop);
            }
        }
    }
}

/// Gives each rehearsal mark to the measure whose start it is closest to, in the top line of its system.
/// `firsts` are the top staves of the systems.
pub fn add_marks(marks: &[Mark], staves: &[Staff], firsts: &[usize], page: &mut [Vec<Line>]) {
    for mark in marks {
        let symbols = &mut page[mark.system][0].symbols;
        let across = in_order(symbols);
        let barlines = (0..symbols.len()).filter(|&i| symbols[i].is_barline());
        let starts = barlines.filter_map(|i| Some((i, across[i]?)));
        let starts = std::iter::once((0, staves[firsts[mark.system]].left)).chain(starts);
        let first_after = |start: usize| {
            let is_first = |i: &usize| {
                (symbols[*i].is_timed() || symbols[*i].rhythm == "measureRest") && !symbols[*i].is_grace()
            };
            (start..symbols.len()).find(is_first)
        };
        // How far the start is outside of the mark, then from its middle.
        let distance = |x: f32| {
            let middle = (mark.left + mark.right) / 2.0;
            ((mark.left - x).max(x - mark.right).max(0.0), (x - middle).abs())
        };
        let nearest = starts
            .filter_map(|(start, x)| Some((first_after(start)?, distance(x))))
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        if let Some((i, _)) = nearest {
            symbols[i].mark.get_or_insert_with(|| mark.text.clone());
        }
    }
}

/// Adds the text to the symbols of a page. `systems` has the numbers of the staves in each line.
pub fn add_words(
    drawn: &Image,
    heads: &[Head],
    texts: &[TextLine],
    staves: &[Staff],
    systems: &[Vec<Vec<usize>>],
    page: &mut [Vec<Line>],
    is_first: bool,
) -> Heading {
    let places: Vec<Place> = systems
        .iter()
        .enumerate()
        .flat_map(|(system, lines)| {
            lines.iter().enumerate().map(move |(line, numbers)| Place {
                staves: numbers.iter().map(|&i| &staves[i]).collect(),
                system,
                line,
            })
        })
        .collect();
    let all: Vec<(usize, usize)> =
        (0..places.len()).flat_map(|p| (0..places[p].staves.len()).map(move |s| (p, s))).collect();
    let staff = |(place, staff): (usize, usize)| places[place].staves[staff];

    let heads: Vec<Vec<f32>> = all.iter().map(|&s| heads_of(staff(s), staves, heads)).collect();

    let mut gaps: Vec<Vec<&TextLine>> = vec![Vec::new(); all.len() + 1];
    for text in texts.iter().filter(|t| t.certainty >= LEAST_CERTAINTY) {
        let (x, y) = ((text.left + text.right) / 2.0, center_y(text));
        let is_in = |s: &Staff| {
            let lines = s.lines_at(x);
            y > lines[0] - 0.5 * s.unit && y < lines[4] + 0.5 * s.unit
        };
        // Names of instruments are left of the staves.
        let is_beside = |s: &Staff| text.right < s.left + s.unit;
        if !all.iter().any(|&s| is_in(staff(s))) && !all.iter().all(|&s| is_beside(staff(s))) {
            gaps[all.iter().filter(|&&s| staff(s).middle_at(x) < y).count()].push(text);
        }
    }

    let mut heading = Heading::default();
    if let Some(&first) = all.first().filter(|_| is_first) {
        let used;
        (heading, used) = heading_of(&gaps[0], staff(first));
        gaps[0].retain(|t| !used.iter().any(|u| std::ptr::eq(*u, *t)));
    }
    // Where a voice has a staff of its own, nobody sings from the piano's.
    let can_be_sung = |gap: usize| {
        let place = &places[all[gap - 1].0];
        let is_single = |p: &Place| p.system == place.system && p.staves.len() == 1;
        place.staves.len() == 1 || !places.iter().any(is_single)
    };
    // Lyrics come first: what is left at the same heights belongs to them too.
    let mut rows: Vec<(usize, Row, bool)> = Vec::new();
    for (gap, texts) in gaps.into_iter().enumerate() {
        for row in rows_of(texts) {
            let mut is_sung = false;
            if gap > 0 && can_be_sung(gap) {
                let above = all[gap - 1];
                let before = rows.last().filter(|(g, ..)| *g == gap);
                let distance = row.middle() - staff(above).lines_at(row.texts[0].left)[4];
                let follows = before.is_some_and(|(_, r, is_sung)| {
                    *is_sung && row.middle() - r.middle() < 1.5 * r.height().max(row.height())
                });
                if follows || distance < FARTHEST_LYRICS * staff(above).unit {
                    let place = &places[above.0];
                    let notes = notes_of(&page[place.system][place.line].symbols, above.1 > 0, &heads[gap - 1], staff(above).unit);
                    is_sung = looks_sung(&row, &notes, staff(above).unit) && !is_title(&row, staff(above));
                }
            }
            rows.push((gap, row, is_sung));
        }
    }
    accept_short_lyrics(&mut rows, |gap| staff(all[gap - 1]), can_be_sung);

    for gap in 0..=all.len() {
        let mut verse = 0;
        for (_, row, is_sung) in rows.iter().filter(|(g, ..)| *g == gap) {
            if *is_sung {
                let above = all[gap - 1];
                let place = &places[above.0];
                verse += 1;
                let symbols = &mut page[place.system][place.line].symbols;
                add_lyrics(drawn, row, verse, symbols, above.1 > 0, &heads[gap - 1], staff(above).unit);
                continue;
            }
            for text in &row.texts {
                let distance = |s: (usize, usize)| {
                    let lines = staff(s).lines_at((text.left + text.right) / 2.0);
                    (lines[0] - center_y(text)).max(center_y(text) - lines[4]) / staff(s).unit
                };
                let above = gap.checked_sub(1).map(|i| all[i]);
                let below = all.get(gap).copied();
                let nearest = above.into_iter().chain(below).min_by(|a, b| distance(*a).total_cmp(&distance(*b)));
                let Some(nearest) = nearest.filter(|s| distance(*s) < FARTHEST_WORDS) else {
                    continue;
                };
                let place = &places[nearest.0];
                let symbols = &mut page[place.system][place.line].symbols;
                add_text(text, Some(nearest) == below, symbols, nearest.1 > 0, staff(nearest), distance(nearest));
            }
        }
    }
    heading
}

/// Puts texts at the same height together, from top to bottom, each row from left to right.
pub fn rows_of(mut texts: Vec<&TextLine>) -> Vec<Row<'_>> {
    texts.sort_by(|a, b| center_y(a).total_cmp(&center_y(b)));
    let mut rows: Vec<Row> = Vec::new();
    for text in texts {
        let fits = rows.iter_mut().rev().take(2).find(|row| {
            // The nearest text tells most, because lines can lean.
            let x = (text.left + text.right) / 2.0;
            let near = |t: &&&TextLine| ((t.left + t.right) / 2.0 - x).abs();
            let nearest = row.texts.iter().min_by(|a, b| near(a).total_cmp(&near(b)));
            nearest.is_some_and(|t| {
                let (from, to) = (x.clamp(t.left, t.right), ((t.left + t.right) / 2.0).clamp(text.left, text.right));
                let is_same_size = t.height.max(text.height) < 1.6 * t.height.min(text.height);
                is_same_size && (t.y_at(from) - text.y_at(to)).abs() < 0.35 * t.height.min(text.height)
            })
        });
        match fits {
            Some(row) => row.texts.push(text),
            None => rows.push(Row { texts: vec![text] }),
        }
    }
    for row in &mut rows {
        row.texts.sort_by(|a, b| a.left.total_cmp(&b.left));
    }
    rows.sort_by(|a, b| a.middle().total_cmp(&b.middle()));
    rows
}

/// A note that can be sung, with all symbols that sound with it.
struct Sung {
    x: f32,
    symbol: usize,
    /// It is tied or slurred to the note before, which then has the syllable.
    is_held: bool,
}

/// Whether a notehead is on or near a staff, and not nearer to another one of `all`.
pub fn is_head_of(head: &Head, staff: &Staff, all: &[Staff]) -> bool {
    let distance = |staff: &Staff| {
        let lines = staff.lines_at(head.x);
        (lines[0] - head.y).max(head.y - lines[4]).max(0.0) / staff.unit
    };
    let here = distance(staff);
    head.x > staff.left && head.x < staff.right() && here < 6.0 && all.iter().all(|s| distance(s) >= here)
}

/// Where a staff has noteheads, from left to right. Those of a chord count once.
fn heads_of(staff: &Staff, all: &[Staff], heads: &[Head]) -> Vec<f32> {
    let own = heads.iter().filter(|head| is_head_of(head, staff, all));
    let mut across: Vec<f32> = own.map(|head| head.x).collect();
    across.sort_by(f32::total_cmp);
    across.dedup_by(|next, kept| *next - *kept < 0.8 * staff.unit);
    across
}

/// The notes of one staff from left to right, one for each time.
fn notes_of(symbols: &[Symbol], is_lower: bool, heads: &[f32], unit: f32) -> Vec<Sung> {
    let across = in_order(symbols);
    let mut result: Vec<Sung> = Vec::new();
    let mut is_slurred = false;
    let mut joins = false;
    let mut has_note = false;
    for (i, symbol) in symbols.iter().enumerate() {
        if symbol.rhythm == "chord" {
            joins = true;
            continue;
        }
        has_note &= std::mem::take(&mut joins);
        if !symbol.is_note() || symbol.is_grace() || symbol.is_lower() != is_lower {
            continue;
        }
        let Some(x) = across[i] else {
            continue;
        };
        let has = |name: &str| symbol.slur.split('_').any(|s| s == name);
        if !has_note {
            result.push(Sung { x, symbol: i, is_held: is_slurred });
            has_note = true;
        }
        is_slurred = (is_slurred && !has("slurStop")) || has("slurStart");
    }
    // The decoder only looks roughly at a note, so take the place of its head.
    let found = match_in_order(result.len(), heads.len(), 8.0, 4.0, |note, head| {
        (result[note].x - heads[head]).abs().min(12.0 * unit) / unit / 2.0
    });
    for (note, head) in result.iter_mut().zip(found) {
        note.x = head.map_or(note.x, |head| heads[head]);
    }
    result.sort_by(|a, b| a.x.total_cmp(&b.x));
    result
}

/// Where the symbols are across the page. The decoder sometimes looks elsewhere while it reads a
/// symbol. Those that are out of order get a place between the ones around them.
pub fn in_order(symbols: &[Symbol]) -> Vec<Option<f32>> {
    // The first symbol of every time, with where it is.
    let mut times: Vec<(usize, f32)> = Vec::new();
    let mut joins = false;
    for (i, symbol) in symbols.iter().enumerate() {
        let is_first = !std::mem::replace(&mut joins, symbol.rhythm == "chord") && !joins;
        if let (true, Some((x, _))) = (is_first, symbol.place) {
            times.push((i, x));
        }
    }
    // The most that are in order: how many up to each one, and which is before it.
    let mut longest: Vec<(usize, Option<usize>)> = Vec::new();
    for (i, &(_, x)) in times.iter().enumerate() {
        let before = (0..i).filter(|&j| times[j].1 < x).max_by_key(|&j| longest[j].0);
        longest.push((before.map_or(1, |j| longest[j].0 + 1), before));
    }
    let mut is_known = vec![false; times.len()];
    let mut next = (0..times.len()).max_by_key(|&i| longest[i].0);
    while let Some(i) = next {
        is_known[i] = true;
        next = longest[i].1;
    }
    let mut result = vec![None; symbols.len()];
    for (i, &(symbol, x)) in times.iter().enumerate() {
        let before = (0..=i).rev().find(|&j| is_known[j]);
        let after = (i..times.len()).find(|&j| is_known[j]);
        result[symbol] = Some(match (before, after) {
            (Some(a), Some(b)) if b > a => {
                let share = (i - a) as f32 / (b - a) as f32;
                times[a].1 + (times[b].1 - times[a].1) * share
            }
            _ => x,
        });
    }
    // The others sound with the first.
    let mut last = None;
    for (symbol, x) in symbols.iter().zip(&mut result) {
        if symbol.rhythm != "chord" {
            last = x.or(last);
            *x = last;
        }
    }
    result
}

/// The syllables of a row. Hyphens are marked at the syllable before.
fn pieces_of(row: &Row) -> Vec<Piece> {
    let mut pieces: Vec<Piece> = Vec::new();
    let mut hyphens: Vec<f32> = Vec::new();
    for text in &row.texts {
        let mut is_open = false;
        for (i, &(letter, x)) in text.letters.iter().enumerate() {
            let is_letter = |i: usize| text.letters.get(i).is_some_and(|l| l.0.is_alphabetic());
            // Old prints have hyphens so low that they look like this.
            let is_low_hyphen = letter == '_' && is_open && is_letter(i + 1);
            if letter.is_whitespace() || (letter == '_' && !is_low_hyphen) {
                is_open = false;
            } else if is_low_hyphen || matches!(letter, '-' | '–' | '—' | '~') {
                hyphens.push(x);
                is_open = false;
            } else if is_open {
                let last = pieces.last_mut().unwrap();
                last.text.push(letter);
                last.right = x;
            } else if letter.is_alphanumeric() || is_letter(i + 1) {
                pieces.push(Piece { text: letter.to_string(), left: x, right: x, goes_on: false });
                is_open = true;
            }
        }
    }
    // The texts of a row can overlap.
    pieces.sort_by(|a, b| a.left.total_cmp(&b.left));
    for x in hyphens {
        if let Some(before) = pieces.iter_mut().rev().find(|p| p.right < x) {
            before.goes_on |= before.text.ends_with(char::is_alphabetic);
        }
    }
    pieces
}

/// Takes the number of the verse from its first line.
fn without_number(mut pieces: Vec<Piece>) -> (Option<usize>, Vec<Piece>) {
    let digits = |p: &Piece| p.text.trim_end_matches(['.', ')', ',']).parse::<usize>().ok().filter(|n| (1..20).contains(n));
    let number = pieces.first().and_then(digits);
    if number.is_some() {
        pieces.remove(0);
    } else if let Some(first) = pieces.first_mut() {
        // "1.A", without the space
        if let Some((number, rest)) = first.text.split_once('.') {
            if let (Ok(number @ 1..20), false) = (number.parse(), rest.is_empty()) {
                first.text = rest.to_string();
                return (Some(number), pieces);
            }
        }
    }
    (number, pieces)
}

/// Gives each syllable a note of its own, in order, or none.
fn match_notes(pieces: &[Piece], notes: &[Sung], unit: f32) -> Vec<Option<usize>> {
    match_in_order(pieces.len(), notes.len(), FARTHEST_NOTE, 0.0, |piece, note| {
        let (piece, note) = (&pieces[piece], &notes[note]);
        // Long syllables that are held often start at the note, others are centered below it.
        let from_center = ((piece.left + piece.right) / 2.0 - note.x).abs();
        let from_start = (piece.left - note.x).abs() + 0.5 * unit;
        from_center.min(from_start) / unit + if note.is_held { 1.0 } else { 0.0 }
    })
}

/// Pairs things from two lists that are in the same order, with the lowest cost in total. Leaving
/// one out has a cost too.
pub fn match_in_order(
    rows: usize,
    columns: usize,
    without_column: f32,
    without_row: f32,
    cost: impl Fn(usize, usize) -> f32,
) -> Vec<Option<usize>> {
    let mut best = vec![vec![0f32; columns + 1]; rows + 1];
    let mut pairs = vec![vec![false; columns]; rows];
    for c in (0..columns).rev() {
        best[rows][c] = best[rows][c + 1] + without_row;
    }
    for r in (0..rows).rev() {
        best[r][columns] = best[r + 1][columns] + without_column;
        for c in (0..columns).rev() {
            let pair = best[r + 1][c + 1] + cost(r, c);
            let apart = (best[r][c + 1] + without_row).min(best[r + 1][c] + without_column);
            best[r][c] = pair.min(apart);
            pairs[r][c] = pair <= apart;
        }
    }
    let (mut r, mut c) = (0, 0);
    let mut result = vec![None; rows];
    while r < rows && c < columns {
        if pairs[r][c] {
            result[r] = Some(c);
            (r, c) = (r + 1, c + 1);
        } else if best[r][c] == best[r][c + 1] + without_row {
            c += 1;
        } else {
            r += 1;
        }
    }
    result
}

/// Whether a text is an ordinary one, such as an address below the music. Its words are as close to
/// each other as they can be, whereas words that are sung are as far apart as their notes.
fn is_sentence(text: &TextLine) -> bool {
    let pieces = pieces_of(&Row { texts: vec![text] });
    let is_number = |p: &Piece| {
        let digits = p.text.trim_matches(|c: char| !c.is_alphanumeric());
        digits.len() >= 3 && digits.chars().all(|c| c.is_ascii_digit())
    };
    if pieces.iter().any(is_number) {
        return true;
    }
    pieces.len() >= SENTENCE && are_close(&pieces, text.height)
}

/// Whether words follow each other like in a sentence.
fn are_close(pieces: &[Piece], height: f32) -> bool {
    let gaps = pieces.windows(2).map(|pair| (pair[1].left - pair[0].right) / height);
    let (least, most) = gaps.fold((f32::MAX, 0.0f32), |(least, most), gap| (least.min(gap), most.max(gap)));
    !pieces.iter().any(|p| p.goes_on) && most < 1.0 && most - least < 0.4
}

/// The name of the next piece on the page: a few words alone in the middle, below the staff.
fn is_title(row: &Row, staff: &Staff) -> bool {
    let [text] = row.texts[..] else {
        return false;
    };
    let pieces = pieces_of(row);
    let off = (text.left + text.right - staff.left - staff.right()) / 2.0;
    pieces.len() > 1 && off.abs() < 0.05 * (staff.right() - staff.left) && are_close(&pieces, text.height)
}

/// The first part of a "cres - cen - do" that is spread out below the notes.
fn is_crescendo(word: &str) -> bool {
    matches!(word.trim_matches(|c: char| !c.is_alphabetic()), "cres" | "cresc" | "decres" | "dimi")
}

/// Whether a row is lyrics: several words, most of them right below a note each.
fn looks_sung(row: &Row, notes: &[Sung], unit: f32) -> bool {
    let (_, pieces) = without_number(pieces_of(row));
    let words: Vec<Piece> = pieces.into_iter().filter(|p| !is_instruction(&p.text)).collect();
    let with_letters = words.iter().filter(|p| p.text.contains(char::is_alphabetic)).count();
    let others = words.iter().filter(|p| is_pedal(&p.text) || is_chord(&p.text)).count();
    if row.texts.iter().any(|t| is_notice(&t.text())) || others * 3 > words.len() {
        return false;
    }
    if pieces_of(row).iter().any(|p| is_crescendo(&p.text)) || row.texts.iter().any(|t| is_sentence(t)) {
        return false;
    }
    if with_letters < 3 || with_letters * 3 < words.len() * 2 {
        return false;
    }
    let found = match_notes(&words, notes, unit);
    let close = found.iter().zip(&words).filter(|(note, piece)| {
        note.is_some_and(|n| {
            let x = notes[n].x;
            x > piece.left - 2.0 * unit && x < piece.right + 2.0 * unit
        })
    });
    close.count() as f32 >= UNDER_NOTES * words.len() as f32
}

/// Short rows, such as a last "me.", are lyrics if they are where the page's other lyrics are.
fn accept_short_lyrics<'a>(
    rows: &mut [(usize, Row, bool)],
    staff: impl Fn(usize) -> &'a Staff,
    can_be_sung: impl Fn(usize) -> bool,
) {
    let distance = |gap: usize, row: &Row| {
        (row.middle() - staff(gap).lines_at(row.texts[0].left)[4]) / staff(gap).unit
    };
    let known: Vec<(f32, f32)> =
        rows.iter().filter(|r| r.2).map(|(gap, row, _)| (distance(*gap, row), row.height())).collect();
    for i in 0..rows.len() {
        let (gap, row, false) = &rows[i] else {
            continue;
        };
        if *gap == 0 || !can_be_sung(*gap) {
            continue;
        }
        let at = distance(*gap, row);
        let is_like_others = known.iter().filter(|(d, h)| (d - at).abs() < 1.5 && (h / row.height() - 1.0).abs() < 0.25);
        let pieces = pieces_of(row);
        let is_word = |word: &str| {
            word.contains(char::is_alphabetic) && !is_instruction(word) && !is_pedal(word) && !is_chord(word)
        };
        let is_text = !pieces.is_empty()
            && !is_title(row, staff(*gap))
            && pieces.iter().all(|p| is_word(&p.text))
            && !row.texts.iter().any(|t| is_notice(&t.text()));
        // It must also not be the only one of its kind.
        if is_text && is_like_others.count() * 3 >= known.len().max(1) {
            rows[i].2 = true;
        }
    }
}

fn add_lyrics(
    drawn: &Image,
    row: &Row,
    verse: usize,
    symbols: &mut [Symbol],
    is_lower: bool,
    heads: &[f32],
    unit: f32,
) {
    let notes = notes_of(symbols, is_lower, heads, unit);
    let (_, mut pieces) = without_number(pieces_of(row));
    tidy(drawn, row, &mut pieces);
    let found = match_notes(&pieces, &notes, unit);
    let mut continues = false;
    for (piece, note) in pieces.iter().zip(found) {
        if let Some(note) = note {
            symbols[notes[note].symbol].lyrics.push(Syllable {
                verse,
                text: piece.text.clone(),
                continues,
                goes_on: piece.goes_on,
            });
        }
        continues = piece.goes_on;
    }
}

/// Finds hyphens that stand alone, and takes away dots that are the start of a line below held notes.
fn tidy(drawn: &Image, row: &Row, pieces: &mut [Piece]) {
    for i in 1..pieces.len() {
        let (before, next) = pieces.split_at_mut(i);
        let (piece, next) = (&mut before[i - 1], &next[0]);
        let is_lower = next.text.starts_with(char::is_lowercase);
        if is_lower && !piece.goes_on && piece.text.ends_with(char::is_alphabetic) {
            piece.goes_on = has_hyphen(drawn, row, piece.right, next.left);
        } else if is_lower && piece.text.ends_with('.') {
            piece.text.pop();
        }
    }
}

/// Whether there is a short dash at the middle of the line, and nothing else, between two syllables.
fn has_hyphen(drawn: &Image, row: &Row, from: f32, to: f32) -> bool {
    let nearest = row.texts.iter().min_by(|a, b| (a.right - from).abs().total_cmp(&(b.right - from).abs()));
    let Some(line) = nearest else {
        return false;
    };
    let height = line.height;
    let (from, to) = (from + 0.3 * height, to - 0.3 * height);
    let y = line.y_at(from.clamp(line.left, line.right));
    let ink = |x: f32, from: f32, to: f32| {
        let rows = ((to - from) * height) as usize;
        (0..=rows).filter(|i| drawn.sample(x, y + from * height + *i as f32, 255.0) < INK).count() as f32
    };
    let mut widths: Vec<usize> = vec![0];
    let mut x = from;
    while x <= to {
        let middle = ink(x, -0.15, 0.25);
        if middle > 0.0 && middle < 0.2 * height && ink(x, -0.35, -0.15) == 0.0 && ink(x, 0.25, 0.4) == 0.0 {
            *widths.last_mut().unwrap() += 1;
        } else {
            widths.push(0);
        }
        x += 1.0;
    }
    let dashes = widths.iter().filter(|w| (0.12..0.6).contains(&(**w as f32 / height)));
    dashes.count() > 0 && widths.iter().all(|w| (*w as f32) < 0.6 * height)
}

/// Words that tell how to play, in lower case and without a dot at the end.
const INSTRUCTIONS: &str = "a accel accelerando ad adagio agitato al alla allarg allargando allegretto \
allegro amoroso andante andantino animato appassionato arco assai atempo brio cantabile chorus \
coda colla con cresc crescendo d.c d.s da decresc dim dimin diminuendo dolce e espress espressivo \
espr f fermata ff fff fine fp giocoso grandioso grave grazioso larghetto largo legato leggiero \
lento l.h lunga ma maestoso marc marcato meno moderato molto morendo mosso moto mp mf non ossia \
ottava p parlando ped pesante piu più pizz pizzicato poco pp ppp presto primo quasi rall \
rallentando refrain rit ritard ritardando ritenuto rubato r.h scherzando sec segno segue semplice \
sempre senza sf sfz simile smorz solo sostenuto sotto spiritoso stacc staccato stringendo subito \
tacet tempo ten tenuto tranquillo tremolo troppo tutti unis valse verse vibrato vivace vivo voce \
waltz";

fn is_instruction(word: &str) -> bool {
    let word = word.to_lowercase();
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    INSTRUCTIONS.split_whitespace().any(|known| known == word)
}

/// "Ped." in ornate letters.
fn is_pedal(word: &str) -> bool {
    let word = word.trim_matches(|c: char| !c.is_alphabetic()).to_lowercase();
    word.len() == 3 && word.ends_with("ed") && "ptrl".contains(&word[..1])
}

/// The name of a chord, such as "Bb7" or "Cmi", also if its flat was read as another letter.
fn is_chord(word: &str) -> bool {
    let word = word.trim_matches(|c: char| "()., ".contains(c));
    let Some(rest) = word.strip_prefix(|c: char| ('A'..='G').contains(&c)) else {
        return false;
    };
    let rest = rest.trim_start_matches(['b', '♭', '#', '♯', 'y']).trim_end_matches(|c: char| c.is_ascii_digit() || "+-°".contains(c));
    ["", "m", "mi", "min", "ma", "maj", "M", "dim", "aug", "sus", "add"].contains(&rest) && word != "By"
}

/// About the edition, not the music.
fn is_notice(text: &str) -> bool {
    let text = text.to_lowercase();
    let known = [
        "copyright", "©", "reserved", "secured", "publish", "arr.", "arranged", "printed in", "made in",
        "congress", "librarian",
    ];
    known.iter().any(|w| text.contains(w))
}

/// The decoder reads these itself.
fn is_dynamics(word: &str) -> bool {
    !word.is_empty() && word.len() <= 6 && word.chars().all(|c| "pmfsz.-,".contains(c))
}

/// "poco f" is often read as one word.
fn without_dynamics(word: &str) -> &str {
    let start = word.trim_end_matches(['p', 'm', 'f']);
    if start.len() >= 4 && !is_instruction(word) && is_instruction(start) { start } else { word }
}

/// Adds a tempo mark or other words to the note where they start.
fn add_text(
    text: &TextLine,
    is_above: bool,
    symbols: &mut [Symbol],
    is_lower: bool,
    staff: &Staff,
    distance: f32,
) {
    let content = text.text();
    let content = content.trim();
    let tempo = tempo_of(content);
    let kept: Vec<&str> = match &tempo {
        Some((words, _)) => words.split_whitespace().collect(),
        None => content.split_whitespace().filter(|w| !is_dynamics(w) && !is_pedal(w) && !is_chord(w)).map(without_dynamics).collect(),
    };
    let kept = kept.join(" ");
    let kept = kept.trim_matches(|c: char| !c.is_alphanumeric() && !"()[].!?\"'’”“".contains(c)).to_string();
    let letters = kept.chars().filter(|c| c.is_alphabetic()).count();
    let has_word = letters > 1 && kept.split_whitespace().any(is_instruction);
    let is_name = text.right < staff.left + staff.unit;
    // Page numbers and titles at the edge of the page are farther away.
    let is_far = distance > FARTHEST_OTHER_WORDS && !has_word && tempo.is_none();
    // Accents over some notes in a row look like letters.
    let is_accents = kept.len() > 1 && (kept.chars().all(|c| c == 'A') || kept.chars().all(|c| "Vv".contains(c)));
    if is_name || is_accents || is_notice(&kept) || is_far || (tempo.is_none() && letters < 3 && !has_word) {
        return;
    }
    let start = text.left + staff.unit;
    let across = in_order(symbols);
    let distance = |i: &usize| across[*i].map_or(f32::MAX, |x| (x - start).abs());
    let nearest = (0..symbols.len())
        .filter(|&i| {
            let s = &symbols[i];
            (s.is_timed() || s.rhythm == "measureRest") && !s.is_grace() && s.is_lower() == is_lower
        })
        .min_by(|a, b| distance(a).total_cmp(&distance(b)));
    if let Some(i) = nearest {
        symbols[i].words.push(Words { text: kept, is_above, tempo: tempo.map(|(_, beats)| beats) });
    }
}

/// Finds a mark such as "Andante (♩ = 72)". Returns the words before it and the beats per minute.
/// The note is read as a letter, often `J` or `d`, so only its dot is certain.
fn tempo_of(text: &str) -> Option<(String, u16)> {
    let (before, after) = text.split_once('=')?;
    let after = after.trim_start_matches(|c: char| !c.is_ascii_digit());
    let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
    let beats = digits.parse().ok().filter(|b| (20..=400).contains(b))?;
    let before = before.trim_end();
    let words = before.rfind([' ', '(', '[']).map_or("", |i| &before[..i]);
    // The note itself has at most a few characters.
    let is_note = before.len() - words.len() <= 5;
    let is_dotted = is_note && before.ends_with('.');
    let words = if is_note { words } else { before };
    let beats = if is_dotted { beats * 3 / 2 } else { beats };
    Some((words.trim_matches(|c: char| c.is_whitespace() || "()[]".contains(c)).to_string(), beats))
}

/// Whether two titles are the same, apart from a few letters that were misread.
pub fn is_same_title(one: &str, two: &str) -> bool {
    let letters = |title: &str| -> Vec<char> {
        title.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
    };
    let (one, two) = (letters(one), letters(two));
    let pairs = match_in_order(one.len(), two.len(), 1.0, 1.0, |a, b| if one[a] == two[b] { 0.0 } else { 3.0 });
    let same = pairs.iter().enumerate().filter(|(a, b)| b.is_some_and(|b| one[*a] == two[b])).count();
    same * 10 >= 8 * one.len().max(two.len())
}

/// The title above the first staff of a page.
pub fn title_above(texts: &[TextLine], first: &Staff) -> Option<String> {
    let certain: Vec<&TextLine> = texts.iter().filter(|t| t.certainty >= LEAST_CERTAINTY).collect();
    heading_of(&certain, first).0.title
}

/// The title is the largest text above the music, and those who wrote it are at its sides. Also
/// returns the texts that say so.
fn heading_of<'a>(texts: &[&'a TextLine], first: &Staff) -> (Heading, Vec<&'a TextLine>) {
    let top = first.top();
    let middle = (first.left + first.right()) / 2.0;
    let width = first.right() - first.left;
    let has_letters = |t: &&TextLine| t.text().chars().filter(|c| c.is_alphabetic()).count() >= 2;
    let is_centered = |t: &TextLine| ((t.left + t.right) / 2.0 - middle).abs() < 0.15 * width;
    let texts: Vec<&TextLine> = texts
        .iter()
        .copied()
        .filter(has_letters)
        .filter(|t| center_y(t) < top - 2.0 * first.unit)
        .collect();
    let title = texts
        .iter()
        .copied()
        .filter(|t| center_y(t) < top - 5.0 * first.unit && t.height > 3.0 * first.unit)
        .max_by(|a, b| a.height.total_cmp(&b.height));
    let Some(title) = title else {
        return (Heading::default(), Vec::new());
    };
    // Its words can be far apart.
    let mut used: Vec<&TextLine> = texts
        .iter()
        .copied()
        .filter(|t| t.height > 0.8 * title.height && (center_y(t) - center_y(title)).abs() < 0.4 * title.height)
        .collect();
    used.sort_by(|a, b| a.left.total_cmp(&b.left));
    if !is_centered(&TextLine { left: used[0].left, right: used[used.len() - 1].right, ..title.clone() }) {
        return (Heading::default(), Vec::new());
    }
    let title_text: Vec<String> = used.iter().map(|t| t.text().trim().to_string()).collect();
    // Subtitles and dedications are not kept.
    let is_mark = |t: &TextLine| t.text().contains('=') || t.text().split_whitespace().any(|w| w.len() > 3 && is_instruction(w));
    used.extend(texts.iter().copied().filter(|t| {
        is_centered(t) && !is_mark(t) && center_y(t) < top - 5.0 * first.unit
    }));
    let mut person = |is_left: bool| {
        let at_side = |t: &&TextLine| {
            let is_there = if is_left { t.right < middle } else { t.left > middle };
            is_there && !is_centered(t) && center_y(t) > center_y(title) - title.height
        };
        let credits = texts.iter().copied().filter(at_side).filter(|t| is_credit(&t.text(), is_left));
        // The name can be on the line below "Words by".
        let below = |credit: &TextLine| {
            let under = texts.iter().copied().filter(|t| {
                let down = center_y(t) - center_y(credit);
                t.left < credit.right && credit.left < t.right && down > 0.3 * t.height && down < 2.0 * t.height
            });
            under.min_by(|a, b| center_y(a).total_cmp(&center_y(b)))
        };
        let mut named = credits.filter_map(|t| match person_of(&t.text()) {
            Some(name) => Some((t, t, name)),
            None => below(t).and_then(|next| person_of(&next.text()).map(|name| (t, next, name))),
        });
        let (credit, next, name) = named.next()?;
        used.extend([credit, next]);
        Some(name)
    };
    let (lyricist, composer) = (person(true), person(false));
    (Heading { title: Some(title_text.join(" ")), composer, lyricist }, used)
}

/// Instruments and tempo marks can also be at the sides.
fn is_credit(text: &str, is_left: bool) -> bool {
    let lower = text.to_lowercase();
    let says = ["words", "lyric", "text", "music", "by ", "by:", "composed"].iter().any(|w| lower.contains(w));
    let is_arranger = lower.starts_with("arr");
    let is_mark = text.contains('=') || text.split_whitespace().any(|w| w.len() > 3 && is_instruction(w));
    let says = says && !is_arranger;
    says || (!is_left && !is_arranger && !is_mark && text.contains(' '))
}

/// The name in "Words by John Newton".
fn person_of(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    // Lower case can have other lengths in other alphabets, but these are all Latin letters.
    let start = ["by:", "by ", "words:", "text:", "lyrics:", "music:"]
        .iter()
        .filter_map(|w| lower.find(w).map(|i| i + w.len()))
        .max()
        .filter(|&i| lower.len() == text.len() && text.is_char_boundary(i));
    let name = text[start.unwrap_or(0)..].trim();
    let is_role = lower.trim_end_matches(['.', ':', ' ']).ends_with(" by");
    (!is_role && name.chars().filter(|c| c.is_alphabetic()).count() >= 3).then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, left: f32, middle: f32, height: f32) -> TextLine {
        let step = height * 0.4;
        let letters: Vec<(char, f32)> =
            text.chars().enumerate().map(|(i, c)| (c, left + (i as f32 + 0.5) * step)).collect();
        let right = left + letters.len() as f32 * step;
        TextLine { letters, left, right, middle, slope: 0.0, height, certainty: 1.0 }
    }

    /// A staff 1000 pixels wide, its lines 10 apart.
    fn staff(top: f32) -> Staff {
        let lines = std::array::from_fn(|i| top + 10.0 * i as f32);
        Staff { left: 100.0, columns: vec![lines; 1000 / crate::staves::COLUMN + 1], unit: 10.0 }
    }

    fn note(x: f32) -> Symbol {
        Symbol { place: Some((x, 0.0)), ..Symbol::from_parts(["note_4", "C5", "_", "_", "_", "upper"]) }
    }

    /// Adds texts to a page with one staff and a note at each place.
    fn page_with(texts: &[TextLine], notes: &[f32]) -> (Heading, Vec<Symbol>) {
        let symbols = notes.iter().map(|&x| note(x)).collect();
        let mut page = vec![vec![Line { is_grand_staff: false, symbols, label: None }]];
        let heads: Vec<Head> = notes.iter().map(|&x| Head { x, y: 320.0, area: 100.0, width: 12.0, height: 10.0 }).collect();
        let empty = Image::new(1300, 600, 255);
        let heading = add_words(&empty, &heads, texts, &[staff(300.0)], &[vec![vec![0]]], &mut page, true);
        (heading, page.remove(0).remove(0).symbols)
    }

    #[test]
    fn syllables_go_to_their_notes() {
        let texts = [
            line("1. A - maz-ing", 185.0, 400.0, 25.0),
            line("grace!", 480.0, 400.0, 25.0),
            line("sound", 700.0, 400.0, 25.0),
            line("'Twas", 180.0, 425.0, 25.0),
            line("grace", 260.0, 426.0, 25.0),
            line("that", 480.0, 425.0, 25.0),
        ];
        let (_, symbols) = page_with(&texts, &[220.0, 270.0, 310.0, 510.0, 600.0, 730.0]);
        let sung = |verse: usize| -> Vec<(usize, &str, bool)> {
            let all = symbols.iter().enumerate().flat_map(|(i, s)| s.lyrics.iter().map(move |l| (i, l)));
            all.filter(|(_, l)| l.verse == verse).map(|(i, l)| (i, l.text.as_str(), l.goes_on)).collect()
        };
        let first =
            [(0, "A", true), (1, "maz", true), (2, "ing", false), (3, "grace!", false), (5, "sound", false)];
        assert_eq!(sung(1), first);
        assert_eq!(sung(2), [(0, "'Twas", false), (1, "grace", false), (3, "that", false)]);
    }

    #[test]
    fn other_words_are_not_lyrics() {
        let texts = [
            line("Andante (J = 72)", 190.0, 270.0, 25.0),
            line("poco rit.", 690.0, 370.0, 25.0),
            line("Ped. *Ped. Ped. *Ped.", 180.0, 400.0, 25.0),
            line("Copyright 1921 by Somebody and Company", 200.0, 420.0, 25.0),
        ];
        let (_, symbols) = page_with(&texts, &[220.0, 270.0, 310.0, 510.0, 600.0, 710.0]);
        assert!(symbols.iter().all(|s| s.lyrics.is_empty()));
        let words = |text: &str, is_above, tempo| Words { text: text.to_string(), is_above, tempo };
        assert_eq!(symbols[0].words, [words("Andante", true, Some(72))]);
        assert_eq!(symbols[5].words, [words("poco rit.", false, None)]);
        assert_eq!(symbols.iter().map(|s| s.words.len()).sum::<usize>(), 2);
    }

    #[test]
    fn sentences_are_not_lyrics() {
        let notes: Vec<f32> = (0..20).map(|i| 150.0 + 40.0 * i as f32).collect();
        for text in ["440 West Nyack Road, New York 10994", "Visit us to see our other music"] {
            let (_, symbols) = page_with(&[line(text, 200.0, 370.0, 25.0)], &notes);
            assert!(symbols.iter().all(|s| s.lyrics.is_empty()), "{text}");
            let words: Vec<&str> = symbols.iter().flat_map(|s| &s.words).map(|w| w.text.as_str()).collect();
            assert_eq!(words, [text]);
        }
    }

    #[test]
    fn titles_further_down_are_not_lyrics() {
        let notes: Vec<f32> = (0..20).map(|i| 150.0 + 40.0 * i as f32).collect();
        // In the middle of the staff, the composer in smaller letters beside it
        let texts = [line("Joy to the World", 520.0, 400.0, 25.0), line("G. F. Handel", 900.0, 400.0, 15.0)];
        let (_, symbols) = page_with(&texts, &notes);
        assert!(symbols.iter().all(|s| s.lyrics.is_empty()));
    }

    #[test]
    fn marks_go_to_the_closest_start_of_a_measure() {
        let barline = |x: f32| Symbol { place: Some((x, 0.0)), ..Symbol::new("barline") };
        let symbols = vec![note(200.0), note(300.0), barline(400.0), note(450.0), note(550.0), barline(650.0), note(700.0)];
        let mut page = vec![vec![Line { is_grand_staff: false, symbols, label: None }]];
        let mark = |text: &str, x: f32| Mark { text: text.into(), left: x - 20.0, right: x + 20.0, middle: 260.0, system: 0 };
        add_marks(&[mark("A", 120.0), mark("B", 375.0), mark("C", 675.0)], &[staff(300.0)], &[0], &mut page);
        let marks: Vec<Option<&str>> = page[0][0].symbols.iter().map(|s| s.mark.as_deref()).collect();
        assert_eq!(marks, [Some("A"), None, None, Some("B"), None, None, Some("C")]);
    }

    #[test]
    fn the_heading_names_the_work() {
        let texts = [
            line("Amazing Grace", 420.0, 60.0, 70.0),
            line("Words: John Newton", 100.0, 150.0, 30.0),
            line("Music by A. Composer", 860.0, 150.0, 30.0),
        ];
        let (heading, symbols) = page_with(&texts, &[220.0]);
        let named = |name: &str| Some(name.to_string());
        assert_eq!(heading.title, named("Amazing Grace"));
        assert_eq!(heading.lyricist, named("John Newton"));
        assert_eq!(heading.composer, named("A. Composer"));
        assert!(symbols[0].words.is_empty());
    }

    #[test]
    fn titles_can_be_misread() {
        assert!(is_same_title("8. Variations on 'Laudate'", "8 Variatlons on Laudate"));
        assert!(!is_same_title("Amazing Grace", "Joy to the World"));
    }

    #[test]
    fn tempo_marks() {
        assert_eq!(tempo_of("J = 100"), Some((String::new(), 100)));
        assert_eq!(tempo_of("Allegro assai (d. = ca. 80)"), Some(("Allegro assai".into(), 120)));
        assert_eq!(tempo_of("Allegro"), None);
    }

    #[test]
    fn chords_and_pedal_marks() {
        assert!(["C", "Bb", "Bby", "F#m", "Cmi", "G7", "Gdim", "Ebmaj7"].iter().all(|w| is_chord(w)));
        assert!(!["And", "By", "Dear", "Gay", "God"].iter().any(|w| is_chord(w)));
        assert!(["Ped.", "*Ted.", "Red"].iter().all(|w| is_pedal(w)));
        assert!(!["sped", "need", "wed"].iter().any(|w| is_pedal(w)));
    }

    #[test]
    fn places_out_of_order_are_corrected() {
        let symbols = [100.0, 200.0, 900.0, 400.0, 500.0].map(note);
        let places: Vec<f32> = in_order(&symbols).into_iter().flatten().collect();
        assert_eq!(places, [100.0, 200.0, 300.0, 400.0, 500.0]);
    }

    #[test]
    fn wedges_go_from_note_to_note() {
        let symbols = [200.0, 300.0, 400.0, 500.0].map(note).to_vec();
        let mut page = vec![vec![Line { is_grand_staff: false, symbols, label: None }]];
        let wedge = Wedge { left: 290.0, right: 420.0, middle: 370.0, is_crescendo: true };
        add_wedges(&[wedge], &[staff(300.0)], &[vec![vec![0]]], &mut page);
        let ends: Vec<Vec<WedgeEnd>> = page[0][0].symbols.iter().map(|s| s.wedges.clone()).collect();
        assert_eq!(ends, [vec![], vec![WedgeEnd::Crescendo], vec![WedgeEnd::Stop], vec![]]);
    }
}
