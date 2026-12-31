//! Joins the lines of music that were read from top to bottom into the parts of the score.
//! Hidden staves are handled as in homr's `staff_parsing.py`.

use crate::symbol::{clean_up, group_into_chords, remove_repeated_signs, Symbol};
use crate::triplets::restore_unmarked_triplets;

/// One staff, or a grand staff, of a system.
pub struct Line {
    pub is_grand_staff: bool,
    pub symbols: Vec<Symbol>,
}

/// The lines of each system of a page.
pub type Page = Vec<Vec<Line>>;

/// The symbols of every part, through all pages.
pub fn join(pages: &[Page]) -> Vec<Vec<Symbol>> {
    let systems = || pages.iter().flatten();
    let layouts: Vec<Vec<bool>> =
        systems().map(|system| system.iter().map(|line| line.is_grand_staff).collect()).collect();
    let Some(layout) = full_layout(&layouts) else {
        return Vec::new();
    };
    let slots: Vec<Vec<usize>> = layouts.iter().map(|l| slots_in(l, &layout)).collect();

    let mut result = Vec::new();
    for (part, &is_grand_staff) in layout.iter().enumerate() {
        let mut lines = systems().zip(&slots);
        let shown = |(system, slots): (&'_ Vec<Line>, &Vec<usize>)| {
            slots.iter().position(|slot| *slot == part).map(|i| system[i].symbols.clone())
        };
        let clefs = lines.clone().find_map(shown).map(|symbols| leading_clefs(&symbols)).unwrap_or_default();
        let mut symbols: Vec<Symbol> = Vec::new();
        for page in pages {
            let mut on_page: Vec<Symbol> = Vec::new();
            for line in lines.by_ref().take(page.len()) {
                let measures = line.0.iter().map(|line| count_measures(&line.symbols)).max().unwrap_or(0);
                let ends = line.0.iter().filter(|line| ends_with_barline(&line.symbols)).count();
                let mut read = shown(line)
                    .unwrap_or_else(|| rests_like(&line.0[0].symbols, is_grand_staff, &clefs));
                if 2 * ends > line.0.len() && !ends_with_barline(&read) {
                    read.push(Symbol::new("barline"));
                }
                // If a barline was missed in this line, the next one still starts together.
                for _ in count_measures(&read)..measures {
                    read.extend(measure_rests(is_grand_staff));
                    read.push(Symbol::new("barline"));
                }
                on_page.extend(read);
                on_page.push(Symbol::new("newline"));
            }
            let mut on_page = clean_up(&on_page);
            restore_unmarked_triplets(&mut on_page);
            symbols.extend(on_page);
        }
        result.push(remove_repeated_signs(&symbols));
    }
    result
}

/// The layout of a system that shows all parts: whether each of them is a grand staff.
fn full_layout(layouts: &[Vec<bool>]) -> Option<Vec<bool>> {
    let count = |layout: &Vec<bool>| layouts.iter().filter(|l| *l == layout).count();
    layouts.iter().filter(|l| !l.is_empty()).max_by_key(|l| (l.len(), count(l))).cloned()
}

/// Which parts the lines of a system are, if it hides some of them: the first ones of the same
/// kind, or else with as few of another kind as possible.
fn slots_in(system: &[bool], layout: &[bool]) -> Vec<usize> {
    // The fewest differences for the lines from one on in the parts from one on.
    let (lines, parts) = (system.len(), layout.len());
    let mut costs = vec![vec![usize::MAX / 2; parts + 1]; lines + 1];
    costs[lines].fill(0);
    for line in (0..lines).rev() {
        for part in (0..parts).rev() {
            let here = costs[line + 1][part + 1] + (system[line] != layout[part]) as usize;
            costs[line][part] = here.min(costs[line][part + 1]);
        }
    }
    let mut result = Vec::new();
    let mut part = 0;
    while result.len() < lines && part < parts {
        let line = result.len();
        if costs[line][part] < costs[line][part + 1] || costs[line][part + 1] >= usize::MAX / 2 {
            result.push(part);
        } else {
            let here = costs[line + 1][part + 1] + (system[line] != layout[part]) as usize;
            if here == costs[line][part] {
                result.push(part);
            }
        }
        part += 1;
    }
    result
}

fn count_measures(symbols: &[Symbol]) -> usize {
    let mut has_notes = false;
    let mut count = 0;
    for symbol in symbols {
        if symbol.is_barline() {
            count += std::mem::take(&mut has_notes) as usize;
        } else if symbol.is_multirest() {
            let digits = symbol.rhythm.trim_matches(|c: char| !c.is_ascii_digit());
            count += digits.parse::<usize>().unwrap_or(1).saturating_sub(1);
            has_notes = true;
        } else {
            has_notes |= symbol.is_timed() || symbol.rhythm == "measureRest";
        }
    }
    count
}

fn ends_with_barline(symbols: &[Symbol]) -> bool {
    let last = symbols.iter().rev().find(|s| {
        s.is_timed() || s.rhythm == "measureRest" || s.is_barline()
    });
    last.is_none_or(Symbol::is_barline)
}

fn measure_rests(is_grand_staff: bool) -> Vec<Symbol> {
    let mut result = vec![Symbol::new("measureRest").at("upper")];
    if is_grand_staff {
        result.push(Symbol::new("chord"));
        result.push(Symbol::new("measureRest").at("lower"));
    }
    result
}

fn leading_clefs(symbols: &[Symbol]) -> Vec<Symbol> {
    let mut result: Vec<Symbol> = Vec::new();
    let before_notes = symbols.iter().take_while(|s| !s.is_timed() && !s.is_barline());
    for clef in before_notes.filter(|s| s.is_clef()) {
        if !result.is_empty() {
            result.push(Symbol::new("chord"));
        }
        result.push(clef.clone());
    }
    result
}

/// Rests for a part that is hidden in a system: one for each measure that another part has there,
/// with the same barlines, key and time signature.
fn rests_like(symbols: &[Symbol], is_grand_staff: bool, clefs: &[Symbol]) -> Vec<Symbol> {
    let mut result = clefs.to_vec();
    let mut in_measure = false;
    for chord in group_into_chords(symbols) {
        for symbol in chord {
            let rhythm = symbol.rhythm.as_str();
            if rhythm.starts_with("keySignature") || rhythm.starts_with("timeSignature") {
                result.push(Symbol::new(rhythm));
            } else if symbol.is_multirest() {
                result.push(symbol.clone());
                in_measure = true;
            } else if (symbol.is_timed() || rhythm == "measureRest") && !in_measure {
                result.extend(measure_rests(is_grand_staff));
                in_measure = true;
            } else if symbol.is_barline() {
                result.push(Symbol::new(rhythm));
                in_measure = false;
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_parts_are_found_by_their_kind() {
        let (single, grand) = (false, true);
        assert_eq!(slots_in(&[grand], &[single, grand]), [1]);
        assert_eq!(slots_in(&[single], &[single, grand]), [0]);
        assert_eq!(slots_in(&[single, grand], &[single, single, grand]), [0, 2]);
        assert_eq!(slots_in(&[single, single], &[single, grand]), [0, 1]);
        assert_eq!(slots_in(&[single, single], &[single, single]), [0, 1]);
    }

    #[test]
    fn a_hidden_part_gets_rests() {
        let line = |is_grand_staff, rhythms: &str| Line {
            is_grand_staff,
            symbols: rhythms.split(' ').map(|r| Symbol::new(r).at("upper")).collect(),
        };
        let both = || {
            vec![
                line(false, "clef_G2 note_4 barline note_4 barline"),
                line(true, "clef_G2 note_4 barline note_4 barline"),
            ]
        };
        let only_piano = vec![line(true, "clef_G2 rest_4 barline")];
        let parts = join(&[vec![only_piano, both()]]);
        assert_eq!(parts.len(), 2);
        let rhythms: Vec<&str> = parts[0].iter().map(|s| s.rhythm.as_str()).collect();
        assert_eq!(
            rhythms.join(" "),
            "clef_G2 measureRest barline newline note_4 barline note_4 barline newline"
        );
    }
}
