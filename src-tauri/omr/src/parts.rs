//! Joins the lines of music that were read from top to bottom into the parts of the score.
//! Hidden staves are handled as in homr's `staff_parsing.py`.

use crate::instruments::Label;
use crate::symbol::{clean_up, group_into_chords, remove_repeated_signs, Symbol};
use crate::triplets::restore_unmarked_triplets;

/// One staff, or a grand staff, of a system.
pub struct Line {
    pub is_grand_staff: bool,
    pub symbols: Vec<Symbol>,
    /// The name beside it.
    pub label: Option<Label>,
}

/// One part, through all pages.
pub struct Part {
    pub symbols: Vec<Symbol>,
    pub label: Option<Label>,
}

/// The lines of each system of a page.
pub type Page = Vec<Vec<Line>>;

/// Pages that belong together: the score, or the part of one player in a file with several.
#[derive(Default)]
pub struct Section {
    /// What is above its first page, if it is a single part.
    pub label: Option<Label>,
    pub pages: Vec<Page>,
    /// The number printed at the start of each system.
    pub numbers: Vec<Option<usize>>,
}

impl Section {
    /// Whether a page that has the title again starts another section, as it is for someone else.
    pub fn ends_before(&self, page: &Page, label: Option<&Label>) -> bool {
        let is_score = |page: &Page| page.iter().any(|system| system.len() > 1);
        let is_other = label.zip(self.label.as_ref()).is_some_and(|(new, old)| new.name != old.name);
        is_other || self.pages.iter().any(is_score) != is_score(page)
    }
}

/// The parts of all sections, which are played at the same time.
pub fn join_sections(sections: &[Section]) -> Vec<Part> {
    let mut result: Vec<Part> = Vec::new();
    for section in sections {
        let mut parts = join(&section.pages);
        if let [only] = &mut parts[..] {
            only.label = only.label.take().or_else(|| section.label.clone());
        }
        result.extend(parts);
    }
    // A bar that was missed in one of them must not make it shorter than the others.
    if sections.len() > 1 {
        let longest = result.iter().map(|part| count_measures(&part.symbols)).max().unwrap_or(0);
        for part in &mut result {
            let is_grand_staff = part.symbols.iter().any(Symbol::is_lower);
            if !ends_with_barline(&part.symbols) {
                part.symbols.push(Symbol::new("barline"));
            }
            for _ in count_measures(&part.symbols)..longest {
                part.symbols.extend(measure_rests(is_grand_staff));
                part.symbols.push(Symbol::new("barline"));
            }
        }
    }
    result
}

/// The parts of the score.
fn join(pages: &[Page]) -> Vec<Part> {
    let systems = || pages.iter().flatten();
    let layouts: Vec<Vec<bool>> =
        systems().map(|system| system.iter().map(|line| line.is_grand_staff).collect()).collect();
    let Some(layout) = full_layout(&layouts) else {
        return Vec::new();
    };
    // The names beside the lines of the systems that show all parts
    let names: Vec<Option<&Label>> = (0..layout.len())
        .map(|part| {
            let mut full = systems().zip(&layouts).filter(|(_, l)| **l == layout);
            full.find_map(|(system, _)| system[part].label.as_ref().filter(|label| label.is_known()))
        })
        .collect();
    let slots: Vec<Vec<usize>> = systems()
        .zip(&layouts)
        .map(|(system, kinds)| {
            slots_in(kinds.len(), layout.len(), |line, part| {
                let names = system[line].label.as_ref().zip(names[part]);
                (kinds[line] != layout[part]) as usize + names.map_or(0, |(a, b)| a.difference(b))
            })
        })
        .collect();

    let mut result = Vec::new();
    for (part, &is_grand_staff) in layout.iter().enumerate() {
        let mut lines = systems().zip(&slots);
        let shown = |(system, slots): (&'_ Vec<Line>, &Vec<usize>)| {
            slots.iter().position(|slot| *slot == part).map(|i| system[i].symbols.clone())
        };
        let labels = || {
            let lines = systems().zip(&slots);
            lines.filter_map(move |(system, slots)| {
                system[slots.iter().position(|slot| *slot == part)?].label.as_ref()
            })
        };
        let label = labels().find(|label| label.is_known()).or_else(|| labels().next()).cloned();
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
        result.push(Part { symbols: remove_repeated_signs(&symbols), label });
    }
    result
}

/// The layout of a system that shows all parts: whether each of them is a grand staff.
fn full_layout(layouts: &[Vec<bool>]) -> Option<Vec<bool>> {
    let count = |layout: &Vec<bool>| layouts.iter().filter(|l| *l == layout).count();
    layouts.iter().filter(|l| !l.is_empty()).max_by_key(|l| (l.len(), count(l))).cloned()
}

/// Which parts the lines of a system are, if it hides some of them: the first ones that fit, or
/// else those that differ least. `difference` takes a line and a part.
fn slots_in(lines: usize, parts: usize, difference: impl Fn(usize, usize) -> usize) -> Vec<usize> {
    // The fewest differences for the lines from one on in the parts from one on.
    let mut costs = vec![vec![usize::MAX / 2; parts + 1]; lines + 1];
    costs[lines].fill(0);
    for line in (0..lines).rev() {
        for part in (0..parts).rev() {
            let here = costs[line + 1][part + 1] + difference(line, part);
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
            let here = costs[line + 1][part + 1] + difference(line, part);
            if here == costs[line][part] {
                result.push(part);
            }
        }
        part += 1;
    }
    result
}

pub fn count_measures(symbols: &[Symbol]) -> usize {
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

pub fn ends_with_barline(symbols: &[Symbol]) -> bool {
    let last = symbols.iter().rev().find(|s| {
        s.is_timed() || s.rhythm == "measureRest" || s.is_barline()
    });
    last.is_none_or(Symbol::is_barline)
}

pub fn measure_rests(is_grand_staff: bool) -> Vec<Symbol> {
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
        let slots_in = |system: &[bool], layout: &[bool]| {
            slots_in(system.len(), layout.len(), |line, part| (system[line] != layout[part]) as usize)
        };
        assert_eq!(slots_in(&[grand], &[single, grand]), [1]);
        assert_eq!(slots_in(&[single], &[single, grand]), [0]);
        assert_eq!(slots_in(&[single, grand], &[single, single, grand]), [0, 2]);
        assert_eq!(slots_in(&[single, single], &[single, grand]), [0, 1]);
        assert_eq!(slots_in(&[single, single], &[single, single]), [0, 1]);
    }

    #[test]
    fn players_in_one_file_get_staves_of_their_own() {
        let line = |rhythms: &str| Line {
            is_grand_staff: false,
            symbols: rhythms.split(' ').map(|r| Symbol::new(r).at("upper")).collect(),
            label: None,
        };
        let section = |rhythms: &str| Section { label: None, pages: vec![vec![vec![line(rhythms)]]], numbers: vec![None] };
        let sections = [section("clef_G2 note_4 barline note_4 barline"), section("clef_G2 note_4 barline")];
        let bars = |part: &Part| count_measures(&part.symbols);
        assert_eq!(join_sections(&sections).iter().map(bars).collect::<Vec<_>>(), [2, 2]);

        let page = |lines: usize| vec![(0..lines).map(|_| line("note_4 barline")).collect()];
        assert!(!sections[0].ends_before(&page(1), None), "the title only stands there again");
        assert!(sections[0].ends_before(&page(2), None), "the full score follows");
    }

    #[test]
    fn names_tell_which_parts_are_hidden() {
        let line = |name: &str| Line {
            is_grand_staff: false,
            symbols: ["clef_G2", "note_4", "barline"].map(|r| Symbol::new(r).at("upper")).to_vec(),
            label: Some(Label::of(name.to_string())),
        };
        let all = vec![line("Flute"), line("Oboe"), line("Violin")];
        let parts = join(&[vec![all, vec![line("Fl."), line("Vln.")]]]);
        let notes = |part: &Part| part.symbols.iter().filter(|s| s.rhythm == "note_4").count();
        assert_eq!(parts.iter().map(notes).collect::<Vec<_>>(), [2, 1, 2]);
        assert_eq!(parts[2].label.as_ref().unwrap().name, "Violin");
    }

    #[test]
    fn a_hidden_part_gets_rests() {
        let line = |is_grand_staff, rhythms: &str| Line {
            is_grand_staff,
            symbols: rhythms.split(' ').map(|r| Symbol::new(r).at("upper")).collect(),
            label: None,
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
        let rhythms: Vec<&str> = parts[0].symbols.iter().map(|s| s.rhythm.as_str()).collect();
        assert_eq!(
            rhythms.join(" "),
            "clef_G2 measureRest barline newline note_4 barline note_4 barline newline"
        );
    }
}
