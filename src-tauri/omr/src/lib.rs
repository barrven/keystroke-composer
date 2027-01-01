//! Reads sheet music from PDF files: optical music recognition, "OMR".
//!
//! A network marks the staff lines of a page ([`segments`]), which gives the staves ([`staves`]) and
//! systems ([`systems`]). Another one reads each staff symbol by symbol ([`reading`]). The symbols are
//! joined with the [`text`] and [`wedges`] around the staves ([`words`]) and into parts ([`parts`]),
//! which are named after their [`instruments`],
//! and written as MusicXML ([`notation`]).
//!
//! The networks and much of the code come from homr, see `LICENSE.md`. This crate is licensed under
//! the AGPL, unlike the rest of the app, which only passes it a file and gets MusicXML back.

pub mod bars;
mod cues;
pub mod image;
pub mod instruments;
pub mod marks;
pub mod models;
pub mod notation;
pub mod numbers;
pub mod pages;
pub mod parts;
pub mod reading;
pub mod second_look;
pub mod segments;
pub mod signs;
pub mod staves;
pub mod strips;
pub mod symbol;
pub mod systems;
pub mod text;
pub mod triplets;
pub mod wedges;
pub mod words;
mod workers;

use rten::RunOptions;

use image::Image;
use models::Models;
use staves::Staff;
use symbol::Symbol;

/// Why a file could not be read.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    NotAPdf,
    /// The file needs a password.
    Protected,
    NoMusic,
    Canceled,
    /// The models are missing or broken.
    Model(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotAPdf => f.write_str("This is not a valid PDF file."),
            Error::Protected => f.write_str("This PDF file is protected with a password."),
            Error::NoMusic => f.write_str("No staves were found in this PDF file."),
            Error::Canceled => f.write_str("Canceled."),
            Error::Model(what) => write!(f, "The music recognition does not work: {what}"),
        }
    }
}

impl std::error::Error for Error {}

/// How far reading a file is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Progress {
    /// Counted from 1.
    pub page: usize,
    pub pages: usize,
    /// Of the whole file, from 0 to 1.
    pub done: f32,
}

/// Reads a PDF file and returns MusicXML. `progress` is called often, and stops the reading if it
/// returns `false`.
pub fn read_pdf(
    bytes: Vec<u8>,
    models: &Models,
    mut progress: impl FnMut(Progress) -> bool,
) -> Result<String, Error> {
    let document = pages::Document::open(bytes)?;
    let count = document.page_count();
    let mut sections: Vec<parts::Section> = Vec::new();
    let mut heading = words::Heading::default();
    for index in 0..count {
        let Some(drawn) = document.draw(index) else {
            continue;
        };
        let title = heading.title.as_deref().filter(|_| !sections.is_empty());
        let page = read_page(&drawn, models, sections.is_empty(), title, |share| {
            let done = (index as f32 + share) / count as f32;
            progress(Progress { page: index + 1, pages: count, done })
        })?;
        if sections.is_empty() {
            heading = page.heading;
        }
        match sections.last_mut() {
            Some(last) if !(page.is_start && last.ends_before(&page.lines, page.part.as_ref())) => {
                last.pages.push(page.lines);
                last.numbers.extend(page.numbers);
            }
            _ => sections.push(parts::Section { label: page.part, pages: vec![page.lines], numbers: page.numbers }),
        }
    }
    bars::align(&mut sections);
    let parts = parts::join_sections(&sections);
    if parts.is_empty() {
        return Err(Error::NoMusic);
    }
    Ok(notation::to_musicxml(&parts, &heading))
}

/// How much of the time for a page has passed when the staves are found, and when they are read.
const SEGMENTED: f32 = 0.4;
const READ: f32 = 0.8;

struct Page {
    lines: parts::Page,
    /// The number printed at the start of each system.
    numbers: Vec<Option<usize>>,
    heading: words::Heading,
    /// It has the title of the score.
    is_start: bool,
    /// What it is for, if it is the first one of a single part.
    part: Option<instruments::Label>,
}

/// `title` is that of the pages before.
fn read_page(
    drawn: &Image,
    models: &Models,
    is_first: bool,
    title: Option<&str>,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Page, Error> {
    let page = &drawn.equalized();
    let mut goes_on = true;
    let mut report = |share: f32| {
        goes_on = goes_on && progress(share);
        if goes_on { Ok(()) } else { Err(Error::Canceled) }
    };
    report(0.0)?;
    let classes = segments::segment(page, &models.segmentation, |share| report(share * SEGMENTED))?;
    let found = staves::find_staves(page, &classes);
    let systems = systems::find_systems(page, &classes, &found, &models.staff_relations)?;
    let slots: Vec<&Vec<usize>> = systems.iter().flatten().collect();
    let lines = workers::in_parallel(
        slots.len(),
        |slot, options| {
            let staves: Vec<&Staff> = slots[slot].iter().map(|&i| &found[i]).collect();
            let symbols = read_line(page, &classes, &staves, &found, models, options)?;
            Ok(parts::Line { is_grand_staff: staves.len() > 1, symbols, label: None })
        },
        |done| report(SEGMENTED + (READ - SEGMENTED) * done as f32 / slots.len() as f32),
    )?;
    let mut lines = lines.into_iter();
    let mut result: parts::Page =
        systems.iter().map(|system| lines.by_ref().take(system.len()).collect()).collect();
    let texts = if found.is_empty() {
        Vec::new()
    } else {
        text::read_text(drawn, &models.text_places, &models.text, |share| {
            report(READ + (1.0 - READ) * share)
        })?
    };
    let unit = found.iter().map(|staff| staff.unit).sum::<f32>() / found.len().max(1) as f32;
    let heads = segments::find_heads(&classes, unit);
    let firsts: Vec<usize> = systems.iter().map(|system| system[0][0]).collect();
    let numbers = bars::find_numbers(&texts, &found, &firsts);
    cues::mark_cues(&mut result, &systems, &found, &heads);
    let marks = marks::find_marks(drawn, &found, &firsts, &texts, &models.text)?;
    let texts = marks::without_marks(texts, &marks, unit);
    words::add_marks(&marks, &found, &firsts, &mut result);
    let again = || words::title_above(&texts, &found[*firsts.first()?]);
    let is_start = is_first || title.zip(again()).is_some_and(|(a, b)| words::is_same_title(a, &b));
    let (texts, part) = instruments::take_names(texts, &found, &systems, &mut result, is_start);
    let heading = words::add_words(drawn, &heads, &texts, &found, &systems, &mut result, is_start);
    words::add_wedges(&wedges::find_wedges(drawn, &found), &found, &systems, &mut result);
    report(1.0)?;
    Ok(Page { lines: result, numbers, heading, is_start, part })
}

fn read_line(
    page: &Image,
    classes: &Image,
    staves: &[&Staff],
    all: &[Staff],
    models: &Models,
    options: &RunOptions,
) -> Result<Vec<Symbol>, Error> {
    let strip = strips::Strip::cut(page, staves, all);
    let signs = staves.iter().map(|staff| strip.find_signs(page, staff, &models.signs, options));
    let signs = signs.collect::<Result<Vec<_>, Error>>()?;
    let guide = second_look::Guide::new(signs.clone(), strip.unit());
    let mut symbols = reading::read_symbols(&strip.image, guide, models, options)?;
    if staves.len() == 1 {
        symbols = symbol::only_upper_staff(&symbols);
    }
    second_look::correct_accidentals(&mut symbols, &signs, strip.unit());
    let (top, bottom) = strip.staves[0];
    let lines = numbers::Lines { top, unit: (bottom - top) / 4.0 };
    let barlines: Vec<f32> =
        staves::find_barlines(classes, staves[0]).into_iter().map(|x| strip.from_page(x)).collect();
    let is_grand_staff = staves.len() > 1;
    numbers::add_numbers(&strip.image, &mut symbols, lines, &barlines, is_grand_staff, &models.numbers)?;
    for symbol in &mut symbols {
        symbol.place = symbol.place.map(|(x, y)| strip.to_page(x, y));
    }
    Ok(symbols)
}
