//! MusicXML (`.musicxml` / `.xml` text and `.mxl` zip) reading and writing.
//!
//! MusicXML is the app's default save format, so anything the `Score` AST can hold must survive
//! a save and reopen. Most of it maps onto standard elements that other programs understand. The
//! few things MusicXML has no element for are kept in `<?keystroke-composer ...?>` processing
//! instructions and one `<miscellaneous-field>`, which other programs skip:
//!
//! - `open`: the staff's last measure has no closing barline.
//! - `pad`: the whole measure only evens out measure counts between parts.
//! - `filler`: the next rest only fills a bar that is empty in the editor.
//! - `beam-join`, `beam-break`, `beam-flag`: a note's manual beaming. The `<beam>` elements hold
//!   the result for other programs, but not whether it was chosen by hand.
//! - `slur`: this note is slurred to the next. In a chord each note has its own flag, while the
//!   `<slur>` elements describe one slur for the whole chord.
//! - `after-jump`: this ending is also the one to play after a D.C. or D.S.
//! - `middle-voice`, `bottom-voice`: what follows, up to the next of these, is that voice of the
//!   staff. The first voice comes before them, with the clefs, signatures and barlines for all.
//! - `after-voices`: the rest of the measure is for the whole staff again.
//! - `repeat-start`: the voice passes a repeat sign that the first voice wrote.
//! - `crescendo-end`, `diminuendo-end`: which hairpin a `<wedge type="stop">` ends.
//! - `fermata`: one that isn't right after a note, rest or closing barline.

mod export;
mod import;
mod mxl;

use std::collections::HashMap;

use crate::arrange::{HeadingMove, StaffLayout};
use crate::model::{key_signature_accidentals, Accidental, BeamMode, DynamicMarking, Score, StemMode, Voice};

pub use export::export_musicxml;
pub(crate) use import::import_converted;
pub use import::import_musicxml;
pub use mxl::{pack_mxl, unpack_mxl};

const APP_NAME: &str = "Keystroke Composer";
/// Processing-instruction target and `<miscellaneous-field>` name.
pub(crate) const APP_TAG: &str = "keystroke-composer";

/// A score read from MusicXML, plus short phrases naming what the AST could not hold.
#[derive(Debug, Clone, PartialEq)]
pub struct MusicXmlImport {
    pub score: Score,
    pub unsupported: Vec<String>,
}

const BEAM_INSTRUCTIONS: [(BeamMode, &str); 3] = [
    (BeamMode::Join, "beam-join"),
    (BeamMode::Break, "beam-break"),
    (BeamMode::Flag, "beam-flag"),
];

/// An ending that NoteWorthy also plays after a D.C. or D.S.
const AFTER_JUMP_INSTRUCTION: &str = "after-jump";
const FERMATA_INSTRUCTION: &str = "fermata";
pub(crate) const LINE_BREAK_INSTRUCTION: &str = "line-break";
/// On words that would be read as a D.C. or the like, but are only text.
pub(crate) const TEXT_INSTRUCTION: &str = "text";
pub(crate) const SPACE_INSTRUCTION: &str = "space";
const STEM_INSTRUCTIONS: [(StemMode, &str); 2] =
    [(StemMode::Up, "stem-up"), (StemMode::Down, "stem-down")];
/// Name of the `<miscellaneous-field>` with the comments on the score.
const COMMENTS_FIELD: &str = "comments";
const SLUR_INSTRUCTION: &str = "slur";
const VOICE_INSTRUCTIONS: [(Voice, &str); 2] =
    [(Voice::Middle, "middle-voice"), (Voice::Bottom, "bottom-voice")];
const AFTER_VOICES_INSTRUCTION: &str = "after-voices";
const REPEAT_START_INSTRUCTION: &str = "repeat-start";
const HAIRPIN_END_INSTRUCTIONS: [(DynamicMarking, &str); 2] = [
    (DynamicMarking::CrescendoEnd, "crescendo-end"),
    (DynamicMarking::DiminuendoEnd, "diminuendo-end"),
];

/// App-only data that has no MusicXML counterpart, stored as JSON.
#[derive(serde::Serialize, serde::Deserialize)]
struct AppExtras {
    /// Top, left, right, bottom, in canvas units.
    margins: [f32; 4],
    tempo_changes: Vec<crate::model::TempoChange>,
    /// What was moved by hand on the page, if anything was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    layout: Option<SavedLayout>,
}

/// Goes by the indices of staves and items, which a file of ours keeps.
#[derive(serde::Serialize, serde::Deserialize)]
struct SavedLayout {
    headings: Vec<HeadingMove>,
    staves: Vec<StaffLayout>,
}

/// Tracks which accidentals are in force, so a written note maps to a sounding pitch and back.
/// An accidental lasts until the barline; a tie carries its pitch into the next note.
#[derive(Default)]
struct AccidentalState {
    fifths: i8,
    bar: HashMap<i32, i8>,
    tied: HashMap<i32, i8>,
    next_tied: HashMap<i32, i8>,
}

impl AccidentalState {
    fn start_bar(&mut self) {
        self.bar.clear();
    }

    fn is_tied_into(&self, step: i32) -> bool {
        self.tied.contains_key(&step)
    }

    /// Alteration in semitones that a note without a printed accidental has here.
    fn implied(&self, step: i32) -> i8 {
        self.tied
            .get(&step)
            .or_else(|| self.bar.get(&step))
            .copied()
            .unwrap_or_else(|| {
                key_signature_accidentals(self.fifths)[step.rem_euclid(7) as usize]
            })
    }

    /// Records a written note and returns its alteration in semitones.
    fn write(&mut self, step: i32, explicit: Option<Accidental>, tie: bool) -> i8 {
        let alter = match explicit {
            Some(acc) => {
                self.bar.insert(step, acc.semitones());
                acc.semitones()
            }
            None => self.implied(step),
        };
        if tie {
            self.next_tied.insert(step, alter);
        }
        alter
    }

    /// Call after each complete note, chord or rest. A tie reaches past grace notes.
    fn finish_event(&mut self, grace: bool) {
        if grace {
            self.tied.extend(self.next_tied.drain());
        } else {
            self.tied = std::mem::take(&mut self.next_tied);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
