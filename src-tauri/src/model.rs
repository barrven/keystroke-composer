use serde::{Deserialize, Serialize};

use crate::arrange::{HeadingMove, StaffLayout};
use crate::endings::EndingPasses;
use crate::jumps::FlowMark;
use crate::lyrics::Lyric;
use crate::texts::StaffText;
use crate::tuplets::Tuplet;

/// Canonical score document (stream-based NoteWorthy-style AST).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Score {
    pub metadata: ScoreMetadata,
    pub staves: Vec<Staff>,
    pub tempo_map: TempoMap,
}

impl Default for Score {
    fn default() -> Self {
        Self::new_starter()
    }
}

impl Score {
    /// Creates a clean starter score with a Treble staff and a Bass staff.
    pub fn new_starter() -> Self {
        Self {
            metadata: ScoreMetadata {
                title: "Untitled Score".to_string(),
                composer: String::new(),
                lyricist: String::new(),
                comments: String::new(),
                copyright: String::new(),
                margin_top: 56.0,
                margin_left: 48.0,
                margin_right: 48.0,
                margin_bottom: 48.0,
                heading_moves: Vec::new(),
            },
            staves: vec![
                Staff {
                    name: "Treble".to_string(),
                    instrument: MidiPatch::default(),
                    transposition: 0,
                    voice: Voice::Top,
                    joined: StaffJoin::Apart,
                    layout: StaffLayout::default(),
                    items: vec![
                        StaffItem::Clef(ClefType::Treble),
                        StaffItem::KeySignature(0),
                        StaffItem::TimeSignature {
                            numerator: 4,
                            denominator: 4,
                        },
                    ],
                },
                Staff {
                    name: "Bass".to_string(),
                    instrument: MidiPatch {
                        program: 0,
                        channel: 1,
                        ..MidiPatch::default()
                    },
                    transposition: 0,
                    voice: Voice::Top,
                    joined: StaffJoin::Apart,
                    layout: StaffLayout::default(),
                    items: vec![
                        StaffItem::Clef(ClefType::Bass),
                        StaffItem::KeySignature(0),
                        StaffItem::TimeSignature {
                            numerator: 4,
                            denominator: 4,
                        },
                    ],
                },
            ],
            tempo_map: TempoMap::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScoreMetadata {
    pub title: String,
    pub composer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub lyricist: String,
    /// Notes about the score, which are not printed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comments: String,
    pub copyright: String,
    pub margin_top: f32,
    pub margin_left: f32,
    pub margin_right: f32,
    pub margin_bottom: f32,
    /// How far the title and the like were moved on the page. See `arrange.rs`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub heading_moves: Vec<HeadingMove>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TempoMap {
    pub base_bpm: u16,
    pub changes: Vec<TempoChange>,
}

impl Default for TempoMap {
    fn default() -> Self {
        Self {
            base_bpm: 120,
            changes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TempoChange {
    pub staff_index: usize,
    pub item_index: usize,
    pub bpm: u16,
}

/// A tempo written in the score.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedTempo", into = "SavedTempo")]
pub struct TempoMark {
    /// Quarter notes per minute
    pub bpm: u16,
    /// A description such as "Andante", or empty.
    pub words: String,
}

/// Without words, a tempo is saved as just its number, as it was before there were any.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum SavedTempo {
    Bpm(u16),
    Described { bpm: u16, words: String },
}

impl From<SavedTempo> for TempoMark {
    fn from(saved: SavedTempo) -> Self {
        match saved {
            SavedTempo::Bpm(bpm) => Self { bpm, words: String::new() },
            SavedTempo::Described { bpm, words } => Self { bpm, words },
        }
    }
}

impl From<TempoMark> for SavedTempo {
    fn from(mark: TempoMark) -> Self {
        match mark {
            TempoMark { bpm, words } if words.is_empty() => SavedTempo::Bpm(bpm),
            TempoMark { bpm, words } => SavedTempo::Described { bpm, words },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MidiPatch {
    pub bank: u16,
    pub program: u8,
    pub channel: u8,
    pub volume: u8,
    pub pan: u8,
}

impl Default for MidiPatch {
    fn default() -> Self {
        Self {
            bank: 0,
            program: 0, // Acoustic Grand Piano
            channel: 0,
            volume: 100,
            pan: 64,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Staff {
    pub name: String,
    pub instrument: MidiPatch,
    pub transposition: i8,
    /// Anything but `Top` shares the lines of the staff before it. See `voices.rs`.
    #[serde(default, skip_serializing_if = "Voice::is_top")]
    pub voice: Voice,
    /// How this staff is joined to the one drawn above it. See `staff_groups.rs`.
    #[serde(default, skip_serializing_if = "StaffJoin::is_apart")]
    pub joined: StaffJoin,
    /// What was moved by hand on the page. See `arrange.rs`.
    #[serde(default, skip_serializing_if = "StaffLayout::is_empty")]
    pub layout: StaffLayout,
    pub items: Vec<StaffItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StaffJoin {
    /// Not at all.
    #[default]
    Apart,
    Brace,
    Bracket,
    /// A bracket, with barlines that stop between the staves to leave room for words.
    Choir,
}

impl StaffJoin {
    fn is_apart(&self) -> bool {
        *self == StaffJoin::Apart
    }

    pub fn shares_barlines(self) -> bool {
        matches!(self, StaffJoin::Brace | StaffJoin::Bracket)
    }
}

/// One of the voices on a staff, in the order they are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize)]
pub enum Voice {
    /// The first voice, and the only one on most staves.
    #[default]
    Top,
    Middle,
    Bottom,
}

impl Voice {
    fn is_top(&self) -> bool {
        *self == Voice::Top
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data")]
pub enum StaffItem {
    Clef(ClefType),
    KeySignature(i8), // -7 (Cb) to +7 (C#)
    TimeSignature { numerator: u8, denominator: u8 },
    Barline(BarlineType),
    Note(NoteEvent),
    Chord(Vec<NoteEvent>),
    Rest(Duration),
    /// Time that a voice leaves to the others, without a printed rest.
    Space(Duration),
    Dynamic(DynamicMarking),
    Tempo(TempoMark),
    /// Free text above or below the staff; see `texts.rs`.
    Text(StaffText),
    /// Start of a 1st, 2nd, ... ending; see `endings.rs` for where it stops.
    Ending(EndingPasses),
    /// On the note, rest or barline before it; see `fermatas.rs`.
    Fermata,
    /// Printing starts a new line after the barline before it; see `line_breaks.rs`.
    LineBreak,
    /// Letter, number or name in a box at the start of a bar; see `rehearsal.rs`.
    Rehearsal(String),
    /// Segno, coda, Fine, D.C. or D.S.; see `jumps.rs`.
    Flow(FlowMark),
}

impl StaffItem {
    /// A tempo mark without words.
    pub fn tempo(bpm: u16) -> Self {
        StaffItem::Tempo(TempoMark { bpm, words: String::new() })
    }

    /// Noteheads of a note or chord; empty for every other item.
    pub fn notes(&self) -> &[NoteEvent] {
        match self {
            StaffItem::Note(note) => std::slice::from_ref(note),
            StaffItem::Chord(notes) => notes,
            _ => &[],
        }
    }

    /// Number of flags or beams this item carries (0 when it cannot be beamed).
    pub fn beam_count(&self) -> u8 {
        self.notes()
            .first()
            .map(|n| n.duration.base.flag_count())
            .unwrap_or(0)
    }

    /// Grace notes take no time of their own, whatever their written length. All notes of a
    /// chord share the flag.
    pub fn is_grace(&self) -> bool {
        self.notes().first().is_some_and(|n| n.grace)
    }

    pub fn is_cue(&self) -> bool {
        self.notes().first().is_some_and(|n| n.cue)
    }

    pub(crate) fn set_cue(&mut self, cue: bool) {
        match self {
            StaffItem::Note(note) => note.cue = cue,
            StaffItem::Chord(notes) => notes.iter_mut().for_each(|n| n.cue = cue),
            _ => {}
        }
    }

    /// The number of bars, for a rest that stands for several.
    pub(crate) fn multi_rest(&self) -> Option<u16> {
        match self {
            StaffItem::Rest(d) | StaffItem::Space(d) if d.bars > 1 => Some(d.bars),
            _ => None,
        }
    }

    /// Syllables under this note or chord.
    pub fn lyrics(&self) -> &[Lyric] {
        let mut notes = self.notes().iter().map(|n| n.lyrics.as_slice());
        notes.find(|lyrics| !lyrics.is_empty()).unwrap_or(&[])
    }

    pub fn is_beamable(&self) -> bool {
        self.beam_count() > 0
    }

    pub fn beam_mode(&self) -> BeamMode {
        self.notes().first().map(|n| n.beam).unwrap_or_default()
    }

    pub fn set_beam_mode(&mut self, mode: BeamMode) {
        match self {
            StaffItem::Note(note) => note.beam = mode,
            StaffItem::Chord(notes) => notes.iter_mut().for_each(|n| n.beam = mode),
            _ => {}
        }
    }

    pub fn stem_mode(&self) -> StemMode {
        self.notes().first().map(|n| n.stem).unwrap_or_default()
    }

    pub fn set_stem_mode(&mut self, mode: StemMode) {
        match self {
            StaffItem::Note(note) => note.stem = mode,
            StaffItem::Chord(notes) => notes.iter_mut().for_each(|n| n.stem = mode),
            _ => {}
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClefType {
    Treble,
    Bass,
    Alto,
    Tenor,
    Percussion,
}

impl ClefType {
    /// Diatonic step (C0 = 0) of the center staff line (`Pos = 0`).
    /// Matches NWC coordinate system from spec Section 6.1 / 6.3.
    pub fn center_diatonic_step(self) -> i32 {
        match self {
            ClefType::Treble | ClefType::Percussion => 4 * 7 + 6, // B4
            ClefType::Bass => 3 * 7 + 1,                          // D3
            ClefType::Alto => 4 * 7 + 0,                          // C4
            ClefType::Tenor => 3 * 7 + 5,                         // A3
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ClefType::Treble => "Treble",
            ClefType::Bass => "Bass",
            ClefType::Alto => "Alto",
            ClefType::Tenor => "Tenor",
            ClefType::Percussion => "Perc",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BarlineType {
    Single,
    Double,
    RepeatStart,
    RepeatEnd,
    Final,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DurationBase {
    Whole,
    Half,
    Quarter,
    Eighth,
    Sixteenth,
    ThirtySecond,
    SixtyFourth,
}

impl DurationBase {
    pub fn label(self) -> &'static str {
        match self {
            DurationBase::Whole => "Whole",
            DurationBase::Half => "Half",
            DurationBase::Quarter => "Quarter",
            DurationBase::Eighth => "8th",
            DurationBase::Sixteenth => "16th",
            DurationBase::ThirtySecond => "32nd",
            DurationBase::SixtyFourth => "64th",
        }
    }

    pub fn flag_count(self) -> u8 {
        match self {
            DurationBase::Eighth => 1,
            DurationBase::Sixteenth => 2,
            DurationBase::ThirtySecond => 3,
            DurationBase::SixtyFourth => 4,
            _ => 0,
        }
    }

    /// Relative beat length in quarter-note units (1.0 = quarter).
    pub fn quarter_units(self) -> f32 {
        match self {
            DurationBase::Whole => 4.0,
            DurationBase::Half => 2.0,
            DurationBase::Quarter => 1.0,
            DurationBase::Eighth => 0.5,
            DurationBase::Sixteenth => 0.25,
            DurationBase::ThirtySecond => 0.125,
            DurationBase::SixtyFourth => 0.0625,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedDuration", into = "SavedDuration")]
pub struct Duration {
    pub base: DurationBase,
    pub dots: u8,       // 0, 1 (dotted), 2 (double-dotted)
    pub tuplet: Option<Tuplet>,
    /// The time signature of the bar that a whole rest stands for. Kept up to date by
    /// `bar_rests.rs`; `None` where the written length is right.
    pub fills_bar: Option<(u8, u8)>,
    /// How many bars a rest stands for. Always 1 in a score; only copies made for drawing have
    /// more. See `multi_rests.rs`.
    pub bars: u16,
}

/// Triplets are saved as they were before there were other tuplets.
#[derive(Serialize, Deserialize)]
struct SavedDuration {
    base: DurationBase,
    dots: u8,
    triplet: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tuplet: Option<Tuplet>,
}

impl From<SavedDuration> for Duration {
    fn from(SavedDuration { base, dots, triplet, tuplet }: SavedDuration) -> Self {
        let other = tuplet.and_then(|t| Tuplet::new(t.actual.into(), t.normal.into()));
        let tuplet = if triplet { Some(Tuplet::TRIPLET) } else { other };
        Self { base, dots, tuplet, fills_bar: None, bars: 1 }
    }
}

impl From<Duration> for SavedDuration {
    fn from(Duration { base, dots, tuplet, .. }: Duration) -> Self {
        let triplet = tuplet == Some(Tuplet::TRIPLET);
        Self { base, dots, triplet, tuplet: tuplet.filter(|_| !triplet) }
    }
}

impl Default for Duration {
    fn default() -> Self {
        Self {
            base: DurationBase::Quarter,
            dots: 0,
            tuplet: None,
            fills_bar: None,
            bars: 1,
        }
    }
}

impl Duration {
    /// Length of the bar that a whole rest stands for, given the length of a whole note.
    pub fn bar_length(self, whole: u32) -> Option<u32> {
        let (numerator, denominator) = self.fills_bar?;
        Some(u32::from(self.bars) * u32::from(numerator) * (whole / u32::from(denominator)).max(1))
    }

    pub fn quarter_units(self) -> f32 {
        if let Some((numerator, denominator)) = self.fills_bar {
            return f32::from(self.bars) * 4.0 * f32::from(numerator) / f32::from(denominator);
        }
        let mut units = self.base.quarter_units();
        let dot_factor = match self.dots {
            0 => 1.0,
            1 => 1.5,
            _ => 1.75,
        };
        units *= dot_factor;
        if let Some(Tuplet { actual, normal }) = self.tuplet {
            units *= f32::from(normal) / f32::from(actual);
        }
        units * f32::from(self.bars)
    }

    /// Length in ticks, given those of a quarter note.
    pub fn ticks(self, quarter: u32) -> u32 {
        if let Some(bar) = self.bar_length(4 * quarter) {
            return bar;
        }
        let base = match self.base {
            DurationBase::Whole => quarter * 4,
            DurationBase::Half => quarter * 2,
            DurationBase::Quarter => quarter,
            DurationBase::Eighth => quarter / 2,
            DurationBase::Sixteenth => quarter / 4,
            DurationBase::ThirtySecond => quarter / 8,
            DurationBase::SixtyFourth => quarter / 16,
        };
        let dotted = match self.dots {
            0 => base,
            1 => base * 3 / 2,
            _ => base * 7 / 4,
        };
        let one = match self.tuplet {
            Some(Tuplet { actual, normal }) => dotted * u32::from(normal) / u32::from(actual),
            None => dotted,
        };
        one * u32::from(self.bars)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Accidental {
    DoubleFlat,
    Flat,
    Natural,
    Sharp,
    DoubleSharp,
}

impl Accidental {
    pub fn semitones(self) -> i8 {
        match self {
            Accidental::DoubleFlat => -2,
            Accidental::Flat => -1,
            Accidental::Natural => 0,
            Accidental::Sharp => 1,
            Accidental::DoubleSharp => 2,
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Accidental::DoubleFlat => "𝄫",
            Accidental::Flat => "♭",
            Accidental::Natural => "♮",
            Accidental::Sharp => "♯",
            Accidental::DoubleSharp => "𝄪",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Articulations {
    pub staccato: bool,
    pub accent: bool,
    pub tenuto: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct NoteEvent {
    /// Diatonic steps from center line of active clef (0 = center line, +1 = space above).
    pub pos: i32,
    pub duration: Duration,
    pub accidental: Option<Accidental>,
    pub tie: bool,
    pub slur: bool,
    pub articulations: Articulations,
    /// Manual beaming choice. All notes of a chord share one value.
    #[serde(default, skip_serializing_if = "BeamMode::is_auto")]
    pub beam: BeamMode,
    /// Manual stem direction, also shared by a chord. `Auto` follows the pitch and the voices.
    #[serde(default, skip_serializing_if = "StemMode::is_auto")]
    pub stem: StemMode,
    /// A small note played just before the next one. See `StaffItem::is_grace`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub grace: bool,
    /// A small note that shows what another instrument plays. It takes its time but is not played.
    /// All notes of a chord share the flag.
    #[serde(default, skip_serializing_if = "is_false")]
    pub cue: bool,
    /// Syllables sung on this note, one per verse and in their order. A chord keeps them on one
    /// of its notes; see `StaffItem::lyrics`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lyrics: Vec<Lyric>,
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum StemMode {
    #[default]
    Auto,
    Up,
    Down,
}

impl StemMode {
    fn is_auto(&self) -> bool {
        *self == StemMode::Auto
    }

    pub fn from_up(up: bool) -> Self {
        if up { StemMode::Up } else { StemMode::Down }
    }

    /// Whether it points up, if set.
    pub fn up(self) -> Option<bool> {
        match self {
            StemMode::Auto => None,
            StemMode::Up => Some(true),
            StemMode::Down => Some(false),
        }
    }
}

/// How a note (eighth or shorter) connects to the note before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BeamMode {
    /// Beamed to follow the time signature.
    #[default]
    Auto,
    /// Always beamed to the previous note.
    Join,
    /// Always starts a new beam.
    Break,
    /// Never beamed; keeps its own flag.
    Flag,
}

impl BeamMode {
    fn is_auto(&self) -> bool {
        *self == BeamMode::Auto
    }

    pub fn next(self) -> Self {
        match self {
            BeamMode::Auto => BeamMode::Join,
            BeamMode::Join => BeamMode::Break,
            BeamMode::Break => BeamMode::Flag,
            BeamMode::Flag => BeamMode::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynamicMarking {
    Ppp,
    Pp,
    P,
    Mp,
    Mf,
    F,
    Ff,
    Fff,
    CrescendoStart,
    CrescendoEnd,
    DiminuendoStart,
    DiminuendoEnd,
}

/// Converts a clef + diatonic `pos` into a readable pitch name such as `"B4"` or `"D3"`.
pub fn pitch_name(clef: ClefType, pos: i32, accidental: Option<Accidental>) -> String {
    const NAMES: [&str; 7] = ["C", "D", "E", "F", "G", "A", "B"];
    let abs_step = clef.center_diatonic_step() + pos;
    let octave = abs_step.div_euclid(7);
    let step_idx = abs_step.rem_euclid(7) as usize;
    let acc = match accidental {
        Some(Accidental::Sharp) => "#",
        Some(Accidental::Flat) => "b",
        Some(Accidental::DoubleSharp) => "x",
        Some(Accidental::DoubleFlat) => "bb",
        Some(Accidental::Natural) | None => "",
    };
    format!("{}{}{}", NAMES[step_idx], acc, octave)
}

/// Returns the key signature accidental map for C..B (`-1` flat, `0` natural, `+1` sharp).
pub fn key_signature_accidentals(fifths: i8) -> [i8; 7] {
    // Step indices in C=0, D=1, E=2, F=3, G=4, A=5, B=6
    const SHARP_ORDER: [usize; 7] = [3, 0, 4, 1, 5, 2, 6]; // F C G D A E B
    const FLAT_ORDER: [usize; 7] = [6, 2, 5, 1, 4, 0, 3]; // B E A D G C F
    let mut acc = [0i8; 7];
    let count = fifths.unsigned_abs().min(7) as usize;
    if fifths > 0 {
        for &idx in &SHARP_ORDER[..count] {
            acc[idx] = 1;
        }
    } else if fifths < 0 {
        for &idx in &FLAT_ORDER[..count] {
            acc[idx] = -1;
        }
    }
    acc
}

/// Resolves the active clef at `item_index` within `staff`.
pub fn active_clef_at(staff: &Staff, item_index: usize) -> ClefType {
    let mut clef = ClefType::Treble;
    let end = item_index.min(staff.items.len());
    for item in &staff.items[..end] {
        if let StaffItem::Clef(c) = *item {
            clef = c;
        }
    }
    clef
}

/// Resolves the MIDI note number (0..=127) for a diatonic `pos` under a clef and accidentals.
pub fn resolve_midi(
    clef: ClefType,
    pos: i32,
    key_fifths: i8,
    explicit: Option<Accidental>,
) -> u8 {
    let abs_step = clef.center_diatonic_step() + pos;
    let step_idx = abs_step.rem_euclid(7) as usize;
    let acc = explicit
        .map(Accidental::semitones)
        .unwrap_or_else(|| key_signature_accidentals(key_fifths)[step_idx]);
    midi_for_step(abs_step, acc).clamp(0, 127) as u8
}

/// MIDI number of an absolute diatonic step (C0 = 0) altered by `alter` semitones. Unclamped.
pub fn midi_for_step(abs_step: i32, alter: i8) -> i32 {
    const SEMITONES: [i32; 7] = [0, 2, 4, 5, 7, 9, 11];
    let octave = abs_step.div_euclid(7);
    (octave + 1) * 12 + SEMITONES[abs_step.rem_euclid(7) as usize] + alter as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clef_center_lines_match_spec() {
        assert_eq!(pitch_name(ClefType::Treble, 0, None), "B4");
        assert_eq!(pitch_name(ClefType::Bass, 0, None), "D3");
        assert_eq!(pitch_name(ClefType::Alto, 0, None), "C4");
        assert_eq!(pitch_name(ClefType::Tenor, 0, None), "A3");
    }

    #[test]
    fn resolve_midi_matches_reference_pitches() {
        assert_eq!(resolve_midi(ClefType::Treble, 0, 0, None), 71); // B4
        assert_eq!(resolve_midi(ClefType::Bass, 0, 0, None), 50); // D3
        assert_eq!(resolve_midi(ClefType::Alto, 0, 0, None), 60); // C4
        assert_eq!(resolve_midi(ClefType::Tenor, 0, 0, None), 57); // A3
        // Bb major key signature (2 flats: Bb, Eb) makes B4 -> Bb4 (70)
        assert_eq!(resolve_midi(ClefType::Treble, 0, -2, None), 70);
        // Explicit natural overrides key signature
        assert_eq!(
            resolve_midi(ClefType::Treble, 0, -2, Some(Accidental::Natural)),
            71
        );
    }

    #[test]
    fn duration_units_account_for_dots_and_triplets() {
        let q = Duration::default();
        assert!((q.quarter_units() - 1.0).abs() < 1e-6);

        let dq = Duration {
            dots: 1,
            ..Default::default()
        };
        assert!((dq.quarter_units() - 1.5).abs() < 1e-6);

        let tq = Duration {
            tuplet: Some(Tuplet::TRIPLET),
            ..Default::default()
        };
        assert!((tq.quarter_units() - (2.0 / 3.0)).abs() < 1e-6);
    }
}
