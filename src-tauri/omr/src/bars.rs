//! Corrects how many measures the lines have with the numbers that are printed at their starts, so
//! that one that was missed doesn't shift all that follow. This matters most for the parts of
//! several players, which are read on their own but are played together.

use crate::parts::{count_measures, ends_with_barline, measure_rests, Line, Section};
use crate::staves::Staff;
use crate::symbol::{Length, Symbol};
use crate::text::TextLine;
use crate::words::center_y;

/// Text that is less certain isn't a number.
const LEAST_CERTAINTY: f32 = 0.85;
/// How far above the staff the numbers are at most, in distances between lines.
const FARTHEST: f32 = 6.0;
/// What it costs to leave out a number, and at most if the measures before it were miscounted. A
/// number that was misread doesn't fit on either side, so it is cheaper to leave it out.
const LEFT_OUT: usize = 5;
const MISCOUNTED: usize = 4;
/// Fewer numbers than this may be something else, such as those of hymns.
const LEAST_NUMBERS: usize = 3;

/// The numbers at the starts of the systems of a page, whose top staves are `firsts`.
pub fn find_numbers(texts: &[TextLine], staves: &[Staff], firsts: &[usize]) -> Vec<Option<usize>> {
    let number_at = |first: &usize| {
        let staff = &staves[*first];
        let at_start = |text: &&TextLine| {
            let up = (staff.lines_at(staff.left)[0] - center_y(text)) / staff.unit;
            // Beside the clef it has to be left of the staff.
            let is_there = text.left < staff.left + staff.unit && up > 0.5 || text.left < staff.left - staff.unit;
            text.certainty >= LEAST_CERTAINTY && is_there && (-3.0..FARTHEST).contains(&up)
        };
        texts.iter().filter(at_start).find_map(|text| number_in(&text.text()))
    };
    firsts.iter().map(number_at).collect()
}

/// The number that a text starts with. A rehearsal letter can follow, as in "173 N".
fn number_in(text: &str) -> Option<usize> {
    let text = text.trim_start_matches(|c: char| !c.is_alphanumeric());
    let digits = text.trim_start_matches(|c: char| c.is_ascii_digit());
    let rest = digits.trim_matches(|c: char| !c.is_alphanumeric());
    let number = text[..text.len() - digits.len()].parse().ok()?;
    (rest.chars().count() <= 1 && rest.chars().all(char::is_alphabetic) && (1..2000).contains(&number)).then_some(number)
}

/// Gives all lines the measures that the numbers ask for.
pub fn align(sections: &mut [Section]) {
    for section in &mut *sections {
        close_lines(section);
    }
    // An upbeat is mostly not counted, so the first number then is that of no measure. All players
    // have it, so that the lines of all tell.
    let found = |upbeat: usize| -> Vec<(usize, Vec<(usize, usize)>)> {
        sections.iter().map(|section| fitting(&section.numbers, &counts(section), upbeat)).collect()
    };
    let (without, with) = (found(0), found(1));
    let cost = |found: &[(usize, Vec<_>)]| found.iter().map(|(cost, _)| cost).sum::<usize>();
    let chosen = if cost(&with) < cost(&without) { with } else { without };
    for (section, (_, starts)) in sections.iter_mut().zip(chosen) {
        // The start of the music isn't one of the numbers.
        if starts.iter().filter(|(system, _)| *system > 0).count() < LEAST_NUMBERS {
            continue;
        }
        for pair in starts.windows(2) {
            let ((from, first), (to, last)) = (pair[0], pair[1]);
            fit(section, from..to, last - first);
        }
    }
}

/// A new measure starts where there is a number.
fn close_lines(section: &mut Section) {
    let mut systems: Vec<&mut Vec<Line>> = section.pages.iter_mut().flatten().collect();
    for next in 1..systems.len() {
        if section.numbers.get(next).copied().flatten().is_some() {
            for line in systems[next - 1].iter_mut().filter(|line| !ends_with_barline(&line.symbols)) {
                line.symbols.push(Symbol::new("barline"));
            }
        }
    }
}

fn count(system: &[Line]) -> usize {
    system.iter().map(|line| count_measures(&line.symbols)).max().unwrap_or(0)
}

fn counts(section: &Section) -> Vec<(usize, bool)> {
    let has_rest = |system: &Vec<Line>| system.iter().any(|line| !rests(&line.symbols).is_empty());
    section.pages.iter().flatten().map(|system| (count(system), has_rest(system))).collect()
}

/// Chooses the numbers that fit each other and the measures best, and returns how badly they do.
/// The chosen ones are given as the system and how many measures are before it. `read` has the
/// measures in each system, and whether there is a rest that may be for more of them.
fn fitting(numbers: &[Option<usize>], read: &[(usize, bool)], upbeat: usize) -> (usize, Vec<(usize, usize)>) {
    let mut known = vec![(0, 0)];
    let numbered = numbers.iter().enumerate().skip(1);
    known.extend(numbered.filter_map(|(system, number)| Some((system, (*number)? - 1 + upbeat))));
    // The lowest cost up to each number, and which one is chosen before it.
    let mut best: Vec<(usize, Option<usize>)> = vec![(0, None)];
    for to in 1..known.len() {
        let mut cheapest = (LEFT_OUT * to, None);
        for from in 0..to {
            let ((a, first), (b, last)) = (known[from], known[to]);
            let measures: usize = read[a..b].iter().map(|(count, _)| count).sum();
            let can_grow = read[a..b].iter().any(|(_, has_rest)| *has_rest);
            if last <= first {
                continue;
            }
            let wanted = last - first;
            let is_likely = if wanted < measures {
                measures - wanted <= 2 + measures / 4
            } else {
                can_grow || wanted - measures <= 4 + measures / 2
            };
            if is_likely {
                let cost = best[from].0 + (to - from - 1) * LEFT_OUT + wanted.abs_diff(measures).min(MISCOUNTED);
                if cost < cheapest.0 {
                    cheapest = (cost, Some(from));
                }
            }
        }
        best.push(cheapest);
    }
    let end = known.len() - 1;
    let total = |i: usize| best[i].0 + (end - i) * LEFT_OUT;
    let mut next = (0..known.len()).min_by_key(|&i| total(i));
    let cost = next.map_or(0, total);
    let mut chosen = Vec::new();
    while let Some(i) = next {
        chosen.push(known[i]);
        next = best[i].1;
    }
    chosen.reverse();
    (cost, chosen)
}

/// Adds or takes away measures in these systems, so that they have as many as wanted.
fn fit(section: &mut Section, range: std::ops::Range<usize>, wanted: usize) {
    let mut systems: Vec<&mut Vec<Line>> =
        section.pages.iter_mut().flatten().skip(range.start).take(range.len()).collect();
    let read: usize = systems.iter().map(|system| count(system)).sum();
    if wanted > read {
        // Most likely the number of a rest was misread.
        let doubt = |system: &Vec<Line>| {
            let found = system.iter().flat_map(|line| rests(&line.symbols));
            found.map(|(_, doubt)| doubt).max().unwrap_or(0)
        };
        let Some(system) = (0..systems.len()).max_by_key(|&i| doubt(systems[i])) else {
            return;
        };
        let target = count(systems[system]) + wanted - read;
        systems[system].iter_mut().for_each(|line| grow(line, target));
    }
    let mut surplus = read.saturating_sub(wanted);
    while surplus > 0 {
        let largest_rest = |system: &Vec<Line>| {
            let counts = system.iter().flat_map(|line| &line.symbols).filter_map(rest_count);
            counts.max().unwrap_or(1)
        };
        let Some(system) = (0..systems.len()).max_by_key(|&i| (largest_rest(systems[i]), count(systems[i]))) else {
            return;
        };
        let target = count(systems[system]).saturating_sub(1);
        for line in systems[system].iter_mut() {
            while count_measures(&line.symbols) > target && shrink(&mut line.symbols) {}
        }
        if count(systems[system]) > target {
            return;
        }
        surplus -= 1;
    }
}

/// How many measures a multi-measure rest is for.
fn rest_count(symbol: &Symbol) -> Option<usize> {
    let digits = symbol.rhythm.trim_matches(|c: char| !c.is_ascii_digit());
    symbol.is_multirest().then(|| digits.parse().unwrap_or(1))
}

/// The rests that are alone in their measure, and how likely each is for other than the measures
/// that were read.
fn rests(symbols: &[Symbol]) -> Vec<(usize, usize)> {
    let mut result = Vec::new();
    for measure in measures(symbols) {
        let is_rest = |i: &usize| symbols[*i].is_timed() || symbols[*i].rhythm == "measureRest";
        let timed: Vec<usize> = measure.filter(is_rest).collect();
        if let [only] = timed[..] {
            let doubt = match symbols[only].rhythm.as_str() {
                // The bar of such a rest looks like these.
                "rest_2" | "rest_0" => 4,
                _ if symbols[only].is_multirest() => 3,
                "measureRest" | "rest_1" => 2,
                rhythm if rhythm.starts_with("rest") => 1,
                _ => continue,
            };
            result.push((only, doubt));
        }
    }
    result
}

/// From where to where each measure goes, without its barline.
fn measures(symbols: &[Symbol]) -> Vec<std::ops::Range<usize>> {
    let mut start = 0;
    let mut result = Vec::new();
    for (i, symbol) in symbols.iter().enumerate() {
        if symbol.is_barline() {
            result.push(start..i);
            start = i + 1;
        }
    }
    result.push(start..symbols.len());
    result
}

/// Makes a line have more measures: in the rest that was most likely misread, or else at the end.
fn grow(line: &mut Line, target: usize) {
    let missing = target.saturating_sub(count_measures(&line.symbols));
    if missing == 0 {
        return;
    }
    let found = rests(&line.symbols).into_iter().rev().max_by_key(|(_, doubt)| *doubt);
    if let Some((rest, _)) = found.filter(|_| !line.is_grand_staff) {
        let symbol = &mut line.symbols[rest];
        let count = rest_count(symbol).unwrap_or(1) + missing;
        symbol.rhythm = format!("rest_{count}m");
        return;
    }
    for _ in 0..missing {
        line.symbols.extend(measure_rests(line.is_grand_staff));
        line.symbols.push(Symbol::new("barline"));
    }
}

/// Takes one measure away: from a rest for several, or by joining the two shortest ones. Returns
/// whether that was possible.
fn shrink(symbols: &mut Vec<Symbol>) -> bool {
    let longest = (0..symbols.len()).filter(|&i| rest_count(&symbols[i]).is_some_and(|count| count > 1));
    if let Some(rest) = longest.max_by_key(|&i| rest_count(&symbols[i])) {
        let count = rest_count(&symbols[rest]).unwrap_or(1) - 1;
        symbols[rest].rhythm = if count == 1 { "measureRest".to_string() } else { format!("rest_{count}m") };
        return true;
    }
    let length = |measure: &std::ops::Range<usize>| -> Length {
        let full = Length::from(1);
        let mut joins = false;
        let mut sum = Length::from(0);
        for symbol in &symbols[measure.clone()] {
            if symbol.rhythm == "chord" {
                joins = true;
            } else if !std::mem::take(&mut joins) {
                sum += if symbol.rhythm == "measureRest" { full } else { symbol.length() };
            }
        }
        sum
    };
    let measures = measures(symbols);
    let has_time = |measure: &std::ops::Range<usize>| length(measure) > Length::from(0);
    let plain = measures.windows(2).filter(|pair| {
        symbols[pair[0].end].rhythm == "barline" && has_time(&pair[0]) && has_time(&pair[1])
    });
    let Some(shortest) = plain.min_by_key(|pair| length(&pair[0]) + length(&pair[1])) else {
        return false;
    };
    let barline = shortest[0].end;
    symbols.remove(barline);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(rhythms: &str) -> Vec<Line> {
        let symbols = rhythms.split(' ').map(|r| Symbol::new(r).at("upper")).collect();
        vec![Line { is_grand_staff: false, symbols, label: None }]
    }

    fn section(numbers: &[usize], lines: &[&str]) -> Section {
        Section {
            label: None,
            pages: vec![lines.iter().map(|l| line(l)).collect()],
            numbers: numbers.iter().map(|&n| (n > 0).then_some(n)).collect(),
        }
    }

    fn read(section: &Section) -> Vec<usize> {
        section.pages.iter().flatten().map(|system| count(system)).collect()
    }

    const TWO: &str = "note_1 barline note_1 barline";

    #[test]
    fn lines_get_the_measures_that_the_numbers_ask_for() {
        let split = "note_1 barline note_2 barline note_2 barline";
        let mut sections =
            [section(&[0, 3, 23, 25, 27, 30], &[TWO, "note_1 barline rest_2 barline", TWO, split, TWO, TWO])];
        align(&mut sections);
        assert_eq!(read(&sections[0]), [2, 20, 2, 2, 3, 2]);
        let systems: Vec<&Line> = sections[0].pages[0].iter().flatten().collect();
        assert_eq!(systems[1].symbols[2].rhythm, "rest_19m");
        let joined: Vec<&str> = systems[3].symbols.iter().map(|s| s.rhythm.as_str()).collect();
        assert_eq!(joined, ["note_1", "barline", "note_2", "note_2", "barline"]);
    }

    #[test]
    fn misread_numbers_are_left_out() {
        let mut sections = [section(&[0, 3, 51, 7, 9, 1, 13], &[TWO; 7])];
        align(&mut sections);
        assert_eq!(read(&sections[0]), [2; 7]);
        // Pieces that start over, and numbers of hymns
        let mut sections = [section(&[41, 3, 5, 42, 3, 5, 43, 3, 5], &[TWO; 9])];
        align(&mut sections);
        assert_eq!(read(&sections[0]), [2; 9]);
    }

    #[test]
    fn upbeats_are_not_counted() {
        let upbeat = "note_4 barline note_1 barline note_1 barline";
        let mut sections = [section(&[0, 3, 5, 7, 9], &[upbeat, TWO, TWO, TWO, TWO])];
        align(&mut sections);
        assert_eq!(read(&sections[0]), [3, 2, 2, 2, 2]);
    }

    #[test]
    fn numbers_can_have_letters_after_them() {
        assert_eq!(["13", "173N", "!51", "145 L"].map(number_in), [13, 173, 51, 145].map(Some));
        assert_eq!(["A", "2nd Cornet", "3/4", "0"].map(number_in), [None; 4]);
    }
}
