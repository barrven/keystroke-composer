//! Reads sheet music from PDF files: optical music recognition, "OMR".
//!
//! A network marks the staff lines of a page ([`segments`]), which gives the staves ([`staves`]) and
//! systems ([`systems`]). Another one reads each staff symbol by symbol ([`reading`]). The symbols are
//! joined into parts ([`parts`]) and written as MusicXML ([`notation`]).
//!
//! The networks and much of the code come from homr, see `LICENSE.md`. This crate is licensed under
//! the AGPL, unlike the rest of the app, which only passes it a file and gets MusicXML back.

pub mod image;
pub mod models;
pub mod notation;
pub mod numbers;
pub mod pages;
pub mod parts;
pub mod reading;
pub mod segments;
pub mod staves;
pub mod strips;
pub mod symbol;
pub mod systems;
pub mod triplets;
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
    let mut read = Vec::new();
    for index in 0..count {
        let Some(drawn) = document.draw(index) else {
            continue;
        };
        let page = read_page(&drawn.equalized(), models, |share| {
            let done = (index as f32 + share) / count as f32;
            progress(Progress { page: index + 1, pages: count, done })
        })?;
        read.push(page);
    }
    let parts = parts::join(&read);
    if parts.is_empty() {
        return Err(Error::NoMusic);
    }
    Ok(notation::to_musicxml(&parts, None))
}

/// How much of the time for a page goes into finding the staves.
const SEGMENTING: f32 = 0.5;

fn read_page(
    page: &Image,
    models: &Models,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<parts::Page, Error> {
    let mut goes_on = true;
    let mut report = |share: f32| {
        goes_on = goes_on && progress(share);
        if goes_on { Ok(()) } else { Err(Error::Canceled) }
    };
    report(0.0)?;
    let classes = segments::segment(page, &models.segmentation, |share| report(share * SEGMENTING))?;
    let found = staves::find_staves(&classes);
    let systems = systems::find_systems(page, &classes, &found, &models.staff_relations)?;
    let slots: Vec<&Vec<usize>> = systems.iter().flatten().collect();
    let lines = workers::in_parallel(
        slots.len(),
        |slot, options| {
            let staves: Vec<&Staff> = slots[slot].iter().map(|&i| &found[i]).collect();
            let symbols = read_line(page, &classes, &staves, &found, models, options)?;
            Ok(parts::Line { is_grand_staff: staves.len() > 1, symbols })
        },
        |done| report(SEGMENTING + (1.0 - SEGMENTING) * done as f32 / slots.len() as f32),
    )?;
    let mut lines = lines.into_iter();
    Ok(systems.iter().map(|system| lines.by_ref().take(system.len()).collect()).collect())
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
    let mut symbols = reading::read_symbols(&strip.image, models, options)?;
    if staves.len() == 1 {
        symbols = symbol::only_upper_staff(&symbols);
    }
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
