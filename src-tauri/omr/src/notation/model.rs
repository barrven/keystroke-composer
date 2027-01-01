//! A score between the symbols and MusicXML. Ported from homr's `music_xml/model.py`.

use crate::instruments::{Opening, Sound};
use crate::symbol::{Syllable, TremoloSide, WedgeEnd, Words};

#[derive(Clone, Debug, Default)]
pub struct Note {
    /// 1 for the upper staff of the part, 2 for the lower one.
    pub staff: usize,
    pub voice: usize,
    /// Step, alteration and octave, `None` for a rest.
    pub pitch: Option<(char, i32, i32)>,
    pub is_hidden: bool,
    pub is_chord: bool,
    pub is_grace: bool,
    /// Small, and not to be played.
    pub is_cue: bool,
    pub is_measure_rest: bool,
    /// Start in the measure and length, in divisions.
    pub start: i64,
    pub duration: i64,
    /// Its value: 4 for a quarter, 0 for a breve, `None` if it only has a length.
    pub kern: Option<i64>,
    pub dots: usize,
    pub tuplet: Option<(i64, i64)>,
    /// Voice within the staff as the transformer saw it, such as `upper2`. Empty for rests that
    /// fill a measure.
    pub position: String,
    /// The main beam as the transformer saw it.
    pub beam_state: Option<BeamState>,
    /// The same for all notes of a beam.
    pub beam_group: Option<usize>,
    pub beams: Vec<&'static str>,
    pub tie_start: bool,
    pub tie_stop: bool,
    pub slur_start: bool,
    pub slur_stop: bool,
    pub marks: Vec<&'static str>,
    pub tremolo: Option<Tremolo>,
    pub lyrics: Vec<Syllable>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeamState {
    Begin,
    Continue,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tremolo {
    Single,
    Between(TremoloSide),
}

impl Note {
    pub fn end(&self) -> i64 {
        self.start + self.duration
    }

    pub fn is_rest(&self) -> bool {
        self.pitch.is_none()
    }

    pub fn is_second_voice(&self) -> bool {
        self.position.ends_with('2')
    }
}

#[derive(Clone, Debug)]
pub enum Sign {
    Clef { staff: usize, sign: char, line: char, octaves: i32 },
    Key(i32),
    Time(i64, i64),
    Dynamics { staff: usize, mark: String },
    Words { staff: usize, words: Words },
    /// A rehearsal letter or number.
    Mark { staff: usize, text: String },
    Wedge { staff: usize, end: WedgeEnd },
    OctaveShift { staff: usize, kind: &'static str },
}

impl Sign {
    /// `None` if it is for all staves.
    pub fn staff(&self) -> Option<usize> {
        match self {
            Sign::Clef { staff, .. }
            | Sign::Dynamics { staff, .. }
            | Sign::Words { staff, .. }
            | Sign::Mark { staff, .. }
            | Sign::Wedge { staff, .. }
            | Sign::OctaveShift { staff, .. } => Some(*staff),
            Sign::Key(_) | Sign::Time(..) => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Barline {
    pub style: Option<&'static str>,
    /// Type and number of a volta bracket that starts or ends here.
    pub ending: Option<(&'static str, usize)>,
    pub repeat: Option<&'static str>,
}

#[derive(Clone, Debug, Default)]
pub struct Measure {
    /// The notes of a chord follow each other.
    pub notes: Vec<Note>,
    /// With their time in divisions.
    pub signs: Vec<(i64, Sign)>,
    pub left: Barline,
    pub right: Barline,
    pub has_multirest: bool,
    /// Added for a multi-measure rest.
    pub is_filler: bool,
}

impl Measure {
    /// The notes, a chord as one slice.
    pub fn chords(&self) -> impl Iterator<Item = &[Note]> {
        self.notes.chunk_by(|_, next| next.is_chord)
    }

    pub fn chords_mut(&mut self) -> impl Iterator<Item = &mut [Note]> {
        self.notes.chunk_by_mut(|_, next| next.is_chord)
    }

    pub fn end(&self) -> i64 {
        self.notes.iter().map(Note::end).max().unwrap_or(0)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Part {
    pub name: String,
    /// `None` if the instrument isn't known.
    pub sound: Option<Sound>,
    pub has_two_staves: bool,
    pub measures: Vec<Measure>,
    /// Per quarter.
    pub divisions: i64,
}

impl Part {
    pub fn opening(&self) -> Opening {
        let signs = || self.measures.iter().take(1).flat_map(|m| &m.signs).filter(|(time, _)| *time == 0);
        let clef = signs().find_map(|(_, sign)| match sign {
            Sign::Clef { staff: 1, sign, octaves, .. } => Some((*sign, *octaves)),
            _ => None,
        });
        let fifths = signs().find_map(|(_, sign)| match sign {
            Sign::Key(fifths) => Some(*fifths),
            _ => None,
        });
        Opening { clef, fifths: fifths.unwrap_or(0) }
    }
}
