//! What the user has set for the whole app, kept in a file of its own and not in any score.

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::bar_numbers;
use crate::document::write_replacing;
use crate::mixer::{with_instrument, DRUM_CHANNEL};
use crate::model::{ClefType, MidiPatch, Score, Staff, StaffItem, StaffJoin, Voice};

const MIN_TEMPO: u16 = 10;
const MAX_TEMPO: u16 = 400;
const MAX_AUTOSAVE_SECONDS: u32 = 60 * 60;

/// Settings that an older or newer version left out get their usual values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Whether notes sound as they are entered or change pitch.
    pub entry_sounds: bool,
    /// Percent of the full level, on top of the volume of each staff.
    pub volume: u8,
    /// Whether pressing Alt by itself enters a note.
    pub alt_enters_note: bool,
    /// How often unsaved work is copied, or 0 for never.
    pub autosave_seconds: u32,
    /// How many bars apart the numbers over the music are, or 0 for none. Chosen in the View menu.
    pub bar_number_interval: u16,
    pub new_score: NewScore,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            entry_sounds: true,
            volume: 100,
            alt_enters_note: true,
            autosave_seconds: 60,
            bar_number_interval: 0,
            new_score: NewScore::default(),
        }
    }
}

impl Settings {
    /// A missing or damaged file gives the usual settings.
    pub fn load(path: &Path) -> Self {
        let text = fs::read_to_string(path).unwrap_or_default();
        serde_json::from_str::<Self>(&text).unwrap_or_default().checked()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        path.parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| write_replacing(path, text.as_bytes()))
            .map_err(|e| format!("Could not save the settings: {e}"))
    }

    /// With every number inside its limits.
    pub fn checked(mut self) -> Self {
        self.volume = self.volume.min(100);
        self.autosave_seconds = self.autosave_seconds.min(MAX_AUTOSAVE_SECONDS);
        self.bar_number_interval = self.bar_number_interval.min(bar_numbers::MAX_INTERVAL);
        self.new_score.tempo = self.new_score.tempo.clamp(MIN_TEMPO, MAX_TEMPO);
        self.new_score.composer = self.new_score.composer.trim().to_string();
        self
    }
}

/// What File > New starts with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NewScore {
    pub staves: StartingStaves,
    /// Quarter notes per minute.
    pub tempo: u16,
    pub composer: String,
}

impl Default for NewScore {
    fn default() -> Self {
        Self { staves: StartingStaves::default(), tempo: 120, composer: String::new() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StartingStaves {
    #[default]
    TrebleAndBass,
    Treble,
    Bass,
    Piano,
    VoiceAndPiano,
    Choir,
    StringQuartet,
}

type StaffPlan = (&'static str, ClefType, u8, StaffJoin);

impl StartingStaves {
    /// Name, clef, General MIDI program, and how each staff is joined to the one above.
    fn plan(self) -> &'static [StaffPlan] {
        use ClefType::{Alto, Bass, Treble};
        use StaffJoin::{Apart, Brace, Bracket, Choir};
        const PIANO: u8 = 0;
        const VIOLIN: u8 = 40;
        const VIOLA: u8 = 41;
        const CELLO: u8 = 42;
        const VOICES: u8 = 52;
        match self {
            Self::TrebleAndBass => &[("Treble", Treble, PIANO, Apart), ("Bass", Bass, PIANO, Apart)],
            Self::Treble => &[("Treble", Treble, PIANO, Apart)],
            Self::Bass => &[("Bass", Bass, PIANO, Apart)],
            Self::Piano => &[("Piano", Treble, PIANO, Apart), ("Piano", Bass, PIANO, Brace)],
            Self::VoiceAndPiano => &[
                ("Voice", Treble, VOICES, Apart),
                ("Piano", Treble, PIANO, Apart),
                ("Piano", Bass, PIANO, Brace),
            ],
            Self::Choir => &[
                ("Soprano", Treble, VOICES, Apart),
                ("Alto", Treble, VOICES, Choir),
                ("Tenor", Treble, VOICES, Choir),
                ("Bass", Bass, VOICES, Choir),
            ],
            Self::StringQuartet => &[
                ("Violin 1", Treble, VIOLIN, Apart),
                ("Violin 2", Treble, VIOLIN, Bracket),
                ("Viola", Alto, VIOLA, Bracket),
                ("Cello", Bass, CELLO, Bracket),
            ],
        }
    }
}

impl NewScore {
    pub fn score(&self) -> Score {
        let mut score = Score::new_starter();
        score.metadata.composer.clone_from(&self.composer);
        score.tempo_map.base_bpm = self.tempo;
        let channels = (0..16).filter(|c| *c != DRUM_CHANNEL);
        score.staves = self
            .staves
            .plan()
            .iter()
            .zip(channels)
            .enumerate()
            .map(|(index, (&(name, clef, program, joined), channel))| Staff {
                name: name.to_string(),
                instrument: with_instrument(
                    &MidiPatch { channel, ..MidiPatch::default() },
                    index,
                    program,
                    false,
                ),
                // Tenors sing an octave below their treble clef.
                transposition: if name == "Tenor" { -12 } else { 0 },
                voice: Voice::Top,
                joined,
                layout: Default::default(),
                items: vec![
                    StaffItem::Clef(clef),
                    StaffItem::KeySignature(0),
                    StaffItem::TimeSignature { numerator: 4, denominator: 4 },
                ],
            })
            .collect();
        score
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::{EditorCommand, EditorState};
    use crate::musicxml::{export_musicxml, import_musicxml};

    const ALL: [StartingStaves; 7] = [
        StartingStaves::TrebleAndBass,
        StartingStaves::Treble,
        StartingStaves::Bass,
        StartingStaves::Piano,
        StartingStaves::VoiceAndPiano,
        StartingStaves::Choir,
        StartingStaves::StringQuartet,
    ];

    #[test]
    fn the_usual_new_score_is_the_starter_score() {
        assert_eq!(NewScore::default().score(), Score::new_starter());
    }

    #[test]
    fn every_new_score_can_be_saved_and_reopened() {
        for staves in ALL {
            let score = NewScore { staves, tempo: 90, composer: "Me".into() }.score();
            let reopened = import_musicxml(export_musicxml(&score).as_bytes()).unwrap();
            assert_eq!(reopened.score, score, "{staves:?}");
        }
    }

    #[test]
    fn new_uses_the_settings_and_is_not_an_unsaved_change() {
        let mut ed = EditorState::new();
        ed.new_score = NewScore {
            staves: StartingStaves::StringQuartet,
            tempo: 72,
            composer: "Me".into(),
        };
        ed.apply(EditorCommand::NewScore);
        assert_eq!(ed.score.staves.len(), 4);
        assert_eq!(ed.status().tempo_bpm, 72);
        assert_eq!(ed.score.metadata.composer, "Me");
        assert!(!ed.dirty);
        ed.apply(EditorCommand::InsertNote);
        assert_eq!(ed.score.staves[0].items.len(), 4);
    }

    #[test]
    fn settings_survive_a_restart_and_a_damaged_file() {
        let dir = std::env::temp_dir().join(format!("kc-settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        assert_eq!(Settings::load(&path), Settings::default());
        let changed = Settings { volume: 30, bar_number_interval: 5, alt_enters_note: false, ..Settings::default() };
        changed.save(&path).unwrap();
        assert_eq!(Settings::load(&path), changed);
        fs::write(&path, r#"{"volume": 200, "new_score": {"tempo": 5}}"#).unwrap();
        let partial = Settings::load(&path);
        assert_eq!((partial.volume, partial.new_score.tempo), (100, MIN_TEMPO));
        assert!(partial.entry_sounds);
        fs::write(&path, "{").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        fs::remove_dir_all(dir).unwrap();
    }
}
