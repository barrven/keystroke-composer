//! The 128 General MIDI instrument names, in program order.

use serde::Serialize;

/// Instruments per family, in program order.
const FAMILY_SIZE: usize = 8;

const FAMILIES: [&str; 16] = [
    "Piano", "Chromatic percussion", "Organ", "Guitar", "Bass", "Strings", "Ensemble", "Brass",
    "Reed", "Pipe", "Synth lead", "Synth pad", "Synth effects", "World", "Percussive",
    "Sound effects",
];

#[rustfmt::skip]
const PROGRAMS: [&str; 128] = [
    "Grand piano", "Bright piano", "Electric grand piano", "Honky-tonk piano",
    "Electric piano 1", "Electric piano 2", "Harpsichord", "Clavinet",
    "Celesta", "Glockenspiel", "Music box", "Vibraphone",
    "Marimba", "Xylophone", "Tubular bells", "Dulcimer",
    "Drawbar organ", "Percussive organ", "Rock organ", "Church organ",
    "Reed organ", "Accordion", "Harmonica", "Bandoneon",
    "Nylon-string guitar", "Steel-string guitar", "Jazz guitar", "Clean electric guitar",
    "Palm-muted guitar", "Overdriven guitar", "Distortion guitar", "Guitar harmonics",
    "Acoustic bass", "Fingered bass", "Picked bass", "Fretless bass",
    "Slap bass 1", "Slap bass 2", "Synth bass 1", "Synth bass 2",
    "Violin", "Viola", "Cello", "Double bass",
    "Tremolo strings", "Pizzicato strings", "Harp", "Timpani",
    "String section", "Slow strings", "Synth strings 1", "Synth strings 2",
    "Choir aahs", "Choir oohs", "Synth voice", "Orchestra hit",
    "Trumpet", "Trombone", "Tuba", "Muted trumpet",
    "French horn", "Brass section", "Synth brass 1", "Synth brass 2",
    "Soprano sax", "Alto sax", "Tenor sax", "Baritone sax",
    "Oboe", "English horn", "Bassoon", "Clarinet",
    "Piccolo", "Flute", "Recorder", "Pan flute",
    "Blown bottle", "Shakuhachi", "Whistle", "Ocarina",
    "Square lead", "Sawtooth lead", "Calliope lead", "Chiff lead",
    "Charang lead", "Voice lead", "Fifths lead", "Bass and lead",
    "New age pad", "Warm pad", "Polysynth pad", "Choir pad",
    "Bowed glass pad", "Metallic pad", "Halo pad", "Sweep pad",
    "Ice rain", "Soundtrack", "Crystal", "Atmosphere",
    "Brightness", "Goblins", "Echo drops", "Star theme",
    "Sitar", "Banjo", "Shamisen", "Koto",
    "Kalimba", "Bagpipes", "Fiddle", "Shehnai",
    "Tinkle bell", "Agogo", "Steel drums", "Woodblock",
    "Taiko drum", "Melodic tom", "Synth drum", "Reverse cymbal",
    "Guitar fret noise", "Breath noise", "Seashore", "Bird tweet",
    "Telephone ring", "Helicopter", "Applause", "Gunshot",
];

/// Consecutive programs, starting from `first_program`.
#[derive(Debug, Clone, Serialize)]
pub struct InstrumentFamily {
    pub name: &'static str,
    pub first_program: usize,
    pub instruments: &'static [&'static str],
}

pub fn instrument_families() -> Vec<InstrumentFamily> {
    FAMILIES
        .iter()
        .zip(PROGRAMS.chunks(FAMILY_SIZE))
        .enumerate()
        .map(|(i, (name, instruments))| InstrumentFamily {
            name,
            first_program: i * FAMILY_SIZE,
            instruments,
        })
        .collect()
}
