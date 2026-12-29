use std::collections::{BTreeMap, VecDeque};

use crate::editor::Cursor;
use crate::endings::EndingPasses;
use crate::fermatas::{extra_sixteenths, fermata_on};
use crate::jumps::remove_known;
use crate::lyrics::{continues, split_verse, Lyric, MAX_VERSES};
use crate::model::{
    Accidental, BarlineType, BeamMode, ClefType, Duration, DurationBase, DynamicMarking, NoteEvent, Score,
    Staff, StaffItem, StaffJoin, Voice,
};
use crate::playback::length;
use crate::staff_groups;
use crate::voices;

use super::records::Record;
use super::{NwcImport, FLOW_STYLES};

/// Farthest notehead from the center line that is accepted; anything beyond is a damaged value.
const MAX_POS: i32 = 60;

/// What an import had to drop or change, in the order it is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Loss {
    Lyrics,
    LyricsAbove,
    TwoRhythms,
    RestWithNote,
    MixedOctaveClefs,
    OctaveClefs,
    MixedKey,
    RepeatCounts,
    BarlineStyles,
    FullBarRests,
    FermataLengths,
    Breaths,
    Articulations,
    DynamicVolumes,
    TempoUnits,
    PedalMarks,
    MidiControllers,
    InstrumentChanges,
    MutedStaves,
    MutedNotes,
    HiddenStaves,
    LayeredStaves,
    LayeredInstruments,
    MixedGroups,
    HiddenText,
    HiddenItems,
    Noteheads,
    StaffLines,
    SymbolText,
    PluginObjects,
    StemsAndBeams,
    Spacing,
    Credits,
    Unknown,
}

impl Loss {
    fn label(self) -> &'static str {
        match self {
            Loss::Lyrics => "lyrics that have no note to go under",
            Loss::LyricsAbove => "lyrics above the staff, now below",
            Loss::TwoRhythms => "chords with two rhythms, now the shorter one",
            Loss::RestWithNote => "rests written together with a note",
            Loss::MixedOctaveClefs => "octave clefs mixed with normal ones, now an octave off",
            Loss::OctaveClefs => "the 8 on octave clefs, though the pitch is kept",
            Loss::MixedKey => "non-standard key signatures",
            Loss::RepeatCounts => "sections repeated more than twice",
            Loss::BarlineStyles => "special barlines, now single or double",
            Loss::FullBarRests => "whole-bar rests, now written at their exact length",
            Loss::FermataLengths => "fermatas with a set length, now held by the length of their note",
            Loss::Breaths => "breath marks",
            Loss::Articulations => "articulations other than staccato, accent and tenuto",
            Loss::DynamicVolumes => "custom volumes on dynamics",
            Loss::TempoUnits => "tempos not counted in quarter notes, now converted",
            Loss::PedalMarks => "pedal marks",
            Loss::MidiControllers => "MIDI controller changes",
            Loss::InstrumentChanges => "instrument changes within a staff",
            Loss::MutedStaves => "muted staves, no longer muted",
            Loss::MutedNotes => "muted notes, no longer muted",
            Loss::HiddenStaves => "hidden staves, now visible",
            Loss::MixedGroups => "different ways of joining staves within one group",
            Loss::LayeredStaves => "layered staves that can't share one here, now separate",
            Loss::LayeredInstruments => "layered staves with another instrument, now the first one's",
            Loss::HiddenText => "hidden text",
            Loss::HiddenItems => "hidden notes and signs, now visible",
            Loss::Noteheads => "special noteheads",
            Loss::StaffLines => "staves without five lines",
            Loss::SymbolText => "symbol-font text",
            Loss::PluginObjects => "NoteWorthy plug-in objects",
            Loss::StemsAndBeams => "manual stem directions and beams, now automatic",
            Loss::Spacing => "line breaks and spacing",
            Loss::Credits => "lyricist and comments",
            Loss::Unknown => "items that could not be read",
        }
    }

    /// Whether the number of occurrences tells the user anything.
    fn counted(self) -> bool {
        !matches!(
            self,
            Loss::LyricsAbove
                | Loss::OctaveClefs
                | Loss::StemsAndBeams
                | Loss::Spacing
                | Loss::Credits
        )
    }
}

#[derive(Default)]
struct Losses(BTreeMap<Loss, usize>);

impl Losses {
    fn add(&mut self, loss: Loss) {
        *self.0.entry(loss).or_default() += 1;
    }

    fn add_if(&mut self, condition: bool, loss: Loss) {
        if condition {
            self.add(loss);
        }
    }

    fn phrases(&self) -> Vec<String> {
        self.0
            .iter()
            .map(|(loss, count)| match loss.counted() {
                true => format!("{} ({count})", loss.label()),
                false => loss.label().to_string(),
            })
            .collect()
    }
}

pub fn to_score(records: &[Record]) -> Result<NwcImport, String> {
    let mut losses = Losses::default();
    let mut score = Score::new_starter();
    score.staves.clear();
    let mut staves: Vec<LayeredStaff> = Vec::new();
    let mut current: Option<StaffBuilder> = None;

    for record in records {
        match record.kind.as_str() {
            "SongInfo" => {
                let field = |key| record.get(key).unwrap_or("").trim();
                score.metadata.composer = field("Author").to_string();
                if !field("Title").is_empty() {
                    score.metadata.title = field("Title").to_string();
                }
                score.metadata.copyright = [field("Copyright1"), field("Copyright2")]
                    .into_iter()
                    .filter(|line| !line.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                let extra = !field("Lyricist").is_empty() || !field("Comments").is_empty();
                losses.add_if(extra, Loss::Credits);
            }
            "Editor" | "PgSetup" | "PgMargins" | "Font" => {}
            "AddStaff" => {
                if let Some(done) = current.take() {
                    staves.push(done.finish(&mut losses));
                }
                current = Some(StaffBuilder::new(record));
            }
            _ => current
                // Clipboard text has no staff header
                .get_or_insert_with(|| StaffBuilder::new(record))
                .add(record, &mut losses),
        }
    }
    if let Some(done) = current {
        staves.push(done.finish(&mut losses));
    }
    score.staves = join_layers(staves, &mut losses);
    voices::sync(&mut score, &mut Cursor::default());
    if score.staves.is_empty() {
        return Err("This NoteWorthy file has no staves.".to_string());
    }

    score.tempo_map.base_bpm = opening_tempo(&score.staves).unwrap_or(score.tempo_map.base_bpm);
    Ok(NwcImport {
        score,
        unsupported: losses.phrases(),
    })
}

/// A staff, and what NoteWorthy says about drawing it on the lines of the next one.
struct LayeredStaff {
    staff: Staff,
    with_next: bool,
    /// Brace or bracket that goes on to the next staff.
    joined_to_next: StaffJoin,
    /// How many more of its stems are forced up than down.
    stems_up: i32,
}

/// Turns layered staves into voices of one staff, as long as that keeps their pitches right.
fn join_layers(staves: Vec<LayeredStaff>, losses: &mut Losses) -> Vec<Staff> {
    // The key signature that each note is under
    let keys = |items: &[StaffItem]| -> Vec<i8> {
        let mut key = 0;
        let mut keys = Vec::new();
        for item in items {
            match item {
                StaffItem::KeySignature(fifths) => key = *fifths,
                _ if !item.notes().is_empty() => keys.push(key),
                _ => {}
            }
        }
        keys
    };
    let mut groups: Vec<Vec<LayeredStaff>> = Vec::new();
    for staff in staves {
        match groups.last_mut() {
            Some(group) if group.last().is_some_and(|above| above.with_next) => {
                let first = &group[0].staff;
                let mut items = staff.staff.items.clone();
                voices::sync_signs(&first.items, &mut items, None);
                let fits = group.len() < 3
                    && first.transposition == staff.staff.transposition
                    && keys(&items) == keys(&staff.staff.items);
                if fits {
                    group.push(staff);
                } else {
                    losses.add(Loss::LayeredStaves);
                    groups.push(vec![staff]);
                }
            }
            _ => groups.push(vec![staff]),
        }
    }

    let mut joined = Vec::new();
    let mut joins = vec![StaffJoin::Apart];
    for mut group in groups {
        let to_next = group.iter().map(|s| s.joined_to_next).find(|j| *j != StaffJoin::Apart);
        joins.push(to_next.unwrap_or_default());
        let first = Staff { items: Vec::new(), ..group[0].staff.clone() };
        for layer in &group[1..] {
            let sound = |s: &Staff| (s.instrument.bank, s.instrument.program);
            losses.add_if(sound(&layer.staff) != sound(&first), Loss::LayeredInstruments);
        }
        // Stems of the first voice point up, whichever staff that was.
        if let [a, b] = &mut group[..] {
            if a.stems_up < 0 && b.stems_up > 0 {
                std::mem::swap(a, b);
            }
        }
        // NoteWorthy needs these on every staff.
        let (top, others) = group.split_at_mut(1);
        others.iter_mut().for_each(|o| remove_known(&mut o.staff.items, &top[0].staff));
        let count = group.len();
        for (i, layer) in group.into_iter().enumerate() {
            let voice = match i {
                0 => Voice::Top,
                _ if i + 1 == count => Voice::Bottom,
                _ => Voice::Middle,
            };
            joined.push(Staff { voice, items: layer.staff.items, ..first.clone() });
        }
    }
    joins.pop(); // there is nothing below the last staff
    losses.add_if(staff_groups::even_out(&mut joins), Loss::MixedGroups);
    staff_groups::set_joins(&mut joined, &joins);
    joined
}

/// The first tempo mark standing before any note or rest of its staff.
fn opening_tempo(staves: &[Staff]) -> Option<u16> {
    staves.iter().find_map(|staff| {
        staff
            .items
            .iter()
            .take_while(|item| !is_timed(item))
            .find_map(|item| match item {
                StaffItem::Tempo(bpm) => Some(*bpm),
                _ => None,
            })
    })
}

fn is_timed(item: &StaffItem) -> bool {
    matches!(
        item,
        StaffItem::Note(_) | StaffItem::Chord(_) | StaffItem::Rest(_)
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Hairpin {
    Crescendo,
    Diminuendo,
}

struct StaffBuilder {
    staff: Staff,
    with_next: bool,
    joined_to_next: StaffJoin,
    stems_up: i32,
    ending_bar: Option<BarlineType>,
    /// Octave shift (-1, 0, 1) of the current clef and of every clef that had notes under it.
    octave: i8,
    octaves_used: Vec<i8>,
    hairpin: Option<Hairpin>,
    /// A fermata for the next note, rest or barline, with its length in 16th notes if it has one.
    fermata: Option<Option<u64>>,
    /// Bar length in 32nd notes, once a time signature is known.
    bar_length: Option<u32>,
    bar_start: usize,
    /// Syllables still to be given out, by verse.
    lyrics: Vec<VecDeque<Option<Lyric>>>,
    underscore_is_space: bool,
    lyrics_above: bool,
}

impl StaffBuilder {
    fn new(record: &Record) -> Self {
        let label = |key| record.get(key).map(str::trim).filter(|v| !v.is_empty());
        let name = label("Name").or(label("Label")).unwrap_or("Staff");
        Self {
            staff: Staff {
                name: name.to_string(),
                instrument: Default::default(),
                transposition: 0,
                voice: Voice::Top,
                joined: StaffJoin::Apart,
                items: Vec::new(),
            },
            with_next: false,
            joined_to_next: StaffJoin::Apart,
            stems_up: 0,
            ending_bar: Some(BarlineType::Final),
            octave: 0,
            octaves_used: Vec::new(),
            hairpin: None,
            fermata: None,
            bar_length: None,
            bar_start: 0,
            lyrics: Vec::new(),
            underscore_is_space: true,
            lyrics_above: false,
        }
    }

    fn add(&mut self, record: &Record, losses: &mut Losses) {
        let kind = record.kind.as_str();
        let hidden = record.get("Visibility") == Some("Never");
        match kind {
            "StaffProperties" => return self.properties(record, losses),
            "StaffInstrument" => return self.instrument(record),
            "Lyrics" => {
                self.underscore_is_space = record.get("UnderscoreAsSpace") != Some("N");
                self.lyrics_above = record.get("Placement") == Some("Top");
                return;
            }
            _ if kind.starts_with("Lyric") => return self.verse(record, losses),
            "Spacer" | "Boundary" | "RestMultiBar" => return losses.add(Loss::Spacing),
            "SustainPedal" => return losses.add(Loss::PedalMarks),
            "MPC" => return losses.add(Loss::MidiControllers),
            "Instrument" => return losses.add(Loss::InstrumentChanges),
            "Ending" => return self.ending(record),
            "User" => return losses.add(Loss::PluginObjects),
            "Text" | "PerformanceStyle" | "TempoVariance" | "DynamicVariance" if hidden => {
                return losses.add(Loss::HiddenText)
            }
            _ => {}
        }
        let known = match kind {
            "Clef" => self.clef(record),
            "Key" => self.key(record, losses),
            "TimeSig" => self.time_signature(record),
            "Bar" => self.bar(record, losses),
            "Note" | "Chord" | "RestChord" => self.notes(record, losses),
            "Rest" => self.rest(record, losses),
            "Tempo" => self.tempo(record, losses),
            "Dynamic" => self.dynamic(record, losses),
            "Text" => self.text_object(record, losses),
            "PerformanceStyle" => record.get("Style").map(|style| self.text(style)),
            "TempoVariance" => self.tempo_variance(record, losses),
            "DynamicVariance" => self.dynamic_variance(record),
            "Flow" => self.flow(record),
            _ => None,
        };
        match known {
            Some(()) => losses.add_if(hidden, Loss::HiddenItems),
            None => losses.add(Loss::Unknown),
        }
    }

    fn push(&mut self, item: StaffItem) {
        self.staff.items.push(item);
    }

    fn text(&mut self, text: &str) {
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !line.is_empty() {
            self.push(StaffItem::Text(line));
        }
    }

    fn properties(&mut self, record: &Record, losses: &mut Losses) {
        if let Some(style) = record.get("EndingBar") {
            self.ending_bar = match style {
                "Master Repeat Close" => Some(BarlineType::RepeatEnd),
                "Single" => Some(BarlineType::Single),
                "Double" => Some(BarlineType::Double),
                "Open (hidden)" => None,
                _ => Some(BarlineType::Final),
            };
        }
        let midi = |key| record.number::<i32>(key).map(|v| v.clamp(0, 127) as u8);
        let instrument = &mut self.staff.instrument;
        instrument.volume = midi("Volume").unwrap_or(instrument.volume);
        instrument.pan = midi("StereoPan").unwrap_or(instrument.pan);
        if let Some(channel) = record.number::<u8>("Channel") {
            instrument.channel = channel.clamp(1, 16) - 1;
        }
        losses.add_if(record.get("Muted") == Some("Y"), Loss::MutedStaves);
        losses.add_if(record.get("Visible") == Some("N"), Loss::HiddenStaves);
        self.with_next |=
            record.get("Layer") == Some("Y") || record.has("WithNextStaff", "Layer");
        let with_next = |flag| record.has("WithNextStaff", flag);
        if with_next("Brace") {
            self.joined_to_next = StaffJoin::Brace;
        } else if with_next("Bracket") {
            let through = with_next("ConnectBars");
            self.joined_to_next = if through { StaffJoin::Bracket } else { StaffJoin::Choir };
        }
        let lines = record.number::<u8>("Lines").unwrap_or(5);
        losses.add_if(lines != 5, Loss::StaffLines);
    }

    fn instrument(&mut self, record: &Record) {
        let instrument = &mut self.staff.instrument;
        if let Some(patch) = record.number::<u8>("Patch") {
            instrument.program = patch.min(127);
        }
        let mut bank = record.list("Bank").filter_map(|b| b.parse::<u16>().ok());
        if let (Some(high), Some(low)) = (bank.next(), bank.next()) {
            instrument.bank = (high.min(127) << 7) | low.min(127);
        }
        if let Some(semitones) = record.number::<i32>("Trans") {
            self.staff.transposition = semitones.clamp(-60, 60) as i8;
        }
    }

    fn clef(&mut self, record: &Record) -> Option<()> {
        let clef = match record.get("Type")? {
            "Treble" => ClefType::Treble,
            "Bass" => ClefType::Bass,
            "Alto" => ClefType::Alto,
            "Tenor" => ClefType::Tenor,
            "Percussion" => ClefType::Percussion,
            _ => return None,
        };
        self.octave = match record.get("OctaveShift") {
            Some("Octave Up") => 1,
            Some("Octave Down") => -1,
            _ => 0,
        };
        self.push(StaffItem::Clef(clef));
        Some(())
    }

    fn key(&mut self, record: &Record, losses: &mut Losses) -> Option<()> {
        let flats = record.list("Signature").filter(|n| n.ends_with('b')).count();
        let sharps = record.list("Signature").filter(|n| n.ends_with('#')).count();
        let fifths = sharps.min(7) as i8 - flats.min(7) as i8;
        // A standard signature takes its letters from the start of the circle of fifths.
        let order = if flats > 0 { "BEADGCF" } else { "FCGDAEB" };
        let standard = (sharps == 0 || flats == 0)
            && record
                .list("Signature")
                .filter(|name| name.len() == 2)
                .all(|name| order[..sharps.max(flats).min(7)].contains(&name[..1]));
        losses.add_if(!standard, Loss::MixedKey);
        self.push(StaffItem::KeySignature(fifths));
        Some(())
    }

    fn time_signature(&mut self, record: &Record) -> Option<()> {
        let (numerator, denominator) = match record.get("Signature")? {
            "Common" => (4, 4),
            "AllaBreve" => (2, 2),
            other => {
                let (n, d) = other.split_once('/')?;
                (n.trim().parse().ok()?, d.trim().parse().ok()?)
            }
        };
        if numerator == 0 || !matches!(denominator, 1 | 2 | 4 | 8 | 16 | 32) {
            return None;
        }
        self.bar_length = Some(u32::from(numerator) * 32 / u32::from(denominator));
        self.push(StaffItem::TimeSignature {
            numerator,
            denominator,
        });
        Some(())
    }

    fn bar(&mut self, record: &Record, losses: &mut Losses) -> Option<()> {
        self.fill_full_bar_rest(losses);
        let style = record.get("Style").unwrap_or("Single");
        let (barline, exact) = match style {
            "Single" => (BarlineType::Single, true),
            "Double" => (BarlineType::Double, true),
            "SectionClose" => (BarlineType::Final, true),
            "LocalRepeatOpen" | "MasterRepeatOpen" => (BarlineType::RepeatStart, true),
            "LocalRepeatClose" | "MasterRepeatClose" => (BarlineType::RepeatEnd, true),
            "SectionOpen" | "BrokenDouble" => (BarlineType::Double, false),
            _ => (BarlineType::Single, false),
        };
        losses.add_if(!exact, Loss::BarlineStyles);
        let repeats = record.number::<u8>("Repeat").unwrap_or(2);
        losses.add_if(repeats > 2, Loss::RepeatCounts);
        self.push(StaffItem::Barline(barline));
        self.hold_last(losses);
        self.bar_start = self.staff.items.len();
        Some(())
    }

    /// NoteWorthy uses a whole rest for a silent bar of any length. The score model has no such
    /// meaning, so spell the rest out; otherwise this staff would drift from the others.
    fn fill_full_bar_rest(&mut self, losses: &mut Losses) {
        const WHOLE: u32 = 32;
        const SPELLINGS: [(u32, DurationBase, u8); 11] = [
            (48, DurationBase::Whole, 1),
            (32, DurationBase::Whole, 0),
            (24, DurationBase::Half, 1),
            (16, DurationBase::Half, 0),
            (12, DurationBase::Quarter, 1),
            (8, DurationBase::Quarter, 0),
            (6, DurationBase::Eighth, 1),
            (4, DurationBase::Eighth, 0),
            (3, DurationBase::Sixteenth, 1),
            (2, DurationBase::Sixteenth, 0),
            (1, DurationBase::ThirtySecond, 0),
        ];
        let Some(mut left) = self.bar_length.filter(|&length| length != WHOLE) else {
            return;
        };
        let bar = &self.staff.items[self.bar_start..];
        let mut timed = (0..bar.len()).filter(|&i| is_timed(&bar[i]) && !bar[i].is_grace());
        let (Some(index), None) = (timed.next(), timed.next()) else {
            return;
        };
        let whole = Duration {
            base: DurationBase::Whole,
            dots: 0,
            triplet: false,
        };
        if bar[index] != StaffItem::Rest(whole) {
            return;
        }
        let mut rests = Vec::new();
        while left > 0 {
            // A dotted whole rest only when it fills the bar, so 8/4 becomes two whole rests.
            let fits = |&&(length, _, _): &&(u32, DurationBase, u8)| {
                length == left || (length < left && length != 48)
            };
            let Some(&(length, base, dots)) = SPELLINGS.iter().find(fits) else {
                break;
            };
            rests.push(StaffItem::Rest(Duration {
                base,
                dots,
                triplet: false,
            }));
            left -= length;
        }
        let at = self.bar_start + index;
        self.staff.items.splice(at..=at, rests);
        losses.add(Loss::FullBarRests);
    }

    /// `Note` and `Chord`, plus `RestChord` (a rest and notes starting together).
    fn notes(&mut self, record: &Record, losses: &mut Losses) -> Option<()> {
        let has_rest = record.kind == "RestChord";
        // `Dur` belongs to `Pos`, `Dur2` to `Pos2`. In a RestChord `Dur` is the rest.
        let mut length = parse_duration(record, "Dur")?;
        if let Some(second) = parse_duration(record, "Dur2") {
            let two_rhythms = !has_rest && second != length;
            losses.add_if(two_rhythms, Loss::TwoRhythms);
            // The next item starts when the shorter voice is done.
            if second.quarter_units() < length.quarter_units() {
                length = second;
            }
        }
        let grace = record.has("Dur", "Grace");
        let mut notes: Vec<NoteEvent> = Vec::new();
        let mut special_heads = false;
        for (pos_key, dur_key) in [("Pos", "Dur"), ("Pos2", "Dur2")] {
            for text in record.list(pos_key) {
                let head = parse_pos(text)?;
                special_heads |= head.special;
                notes.push(NoteEvent {
                    grace,
                    beam: BeamMode::Auto,
                    lyrics: Vec::new(),
                    pos: head.pos,
                    duration: length,
                    accidental: head.accidental,
                    tie: head.tie,
                    slur: record.has(dur_key, "Slur"),
                    articulations: crate::model::Articulations {
                        staccato: record.has(dur_key, "Staccato"),
                        accent: record.has(dur_key, "Accent"),
                        tenuto: record.has(dur_key, "Tenuto"),
                    },
                });
            }
        }
        notes.sort_by_key(|note| note.pos);
        notes.dedup_by(|a, b| {
            let same = a.pos == b.pos;
            if same {
                b.tie |= a.tie;
                b.accidental = b.accidental.or(a.accidental);
            }
            same
        });

        self.common_losses(record, losses);
        self.stems_up += match record.list("Opts").find_map(|o| o.strip_prefix("Stem=")) {
            Some("Up") => 1,
            Some("Down") => -1,
            _ => 0,
        };
        losses.add_if(has_rest, Loss::RestWithNote);
        losses.add_if(special_heads, Loss::Noteheads);
        losses.add_if(record.has("Opts", "Muted"), Loss::MutedNotes);
        self.hairpin_at(record);
        if notes.is_empty() {
            return None;
        }
        notes[0].lyrics = self.syllables(record, &notes);
        self.push(match notes.len() {
            1 => StaffItem::Note(notes.remove(0)),
            _ => StaffItem::Chord(notes),
        });
        self.hold_last(losses);
        if !self.octaves_used.contains(&self.octave) {
            self.octaves_used.push(self.octave);
        }
        Some(())
    }

    fn verse(&mut self, record: &Record, losses: &mut Losses) {
        let text = record.get("Text").unwrap_or_default();
        let verse = self.lyrics.len();
        if text.trim().is_empty() {
            self.lyrics.push(VecDeque::new());
        } else if verse >= MAX_VERSES {
            losses.add(Loss::Lyrics);
        } else {
            let syllables = split_verse(text, verse as u8, self.underscore_is_space);
            self.lyrics.push(syllables.into());
            losses.add_if(self.lyrics_above, Loss::LyricsAbove);
        }
    }

    /// Takes the next syllable of every verse, unless this note is still on the last one: it is
    /// a grace note, or tied or slurred to the note before it.
    fn syllables(&mut self, record: &Record, notes: &[NoteEvent]) -> Vec<Lyric> {
        let sung = match record.list("Opts").find_map(|o| o.strip_prefix("Lyric=")) {
            Some("Always") => true,
            Some("Never") => false,
            _ => {
                let mut before = self.staff.items.iter().rev().filter(|i| is_timed(i));
                let previous = before.find(|i| !i.is_grace());
                let held = previous.is_some_and(|p| continues(p, &StaffItem::Chord(notes.to_vec())));
                !held && !notes[0].grace
            }
        };
        if !sung {
            return Vec::new();
        }
        self.lyrics.iter_mut().filter_map(|verse| verse.pop_front().flatten()).collect()
    }

    fn rest(&mut self, record: &Record, losses: &mut Losses) -> Option<()> {
        let duration = parse_duration(record, "Dur")?;
        self.common_losses(record, losses);
        self.hairpin_at(record);
        self.push(StaffItem::Rest(duration));
        self.hold_last(losses);
        Some(())
    }

    fn common_losses(&mut self, record: &Record, losses: &mut Losses) {
        let any = |flags: &[&str]| {
            flags
                .iter()
                .any(|f| record.has("Dur", f) || record.has("Dur2", f) || record.has("Opts", f))
        };
        losses.add_if(any(&["Marcato", "Staccatissimo", "Sforzando"]), Loss::Articulations);
        if any(&["Fermata"]) {
            self.fermata = self.fermata.or(Some(None));
        }
        losses.add_if(any(&["Stem", "Beam"]), Loss::StemsAndBeams);
    }

    /// Hairpins are a flag on each note they cover; the model marks their start and end instead.
    fn hairpin_at(&mut self, record: &Record) {
        let hairpin = if record.has("Opts", "Crescendo") {
            Some(Hairpin::Crescendo)
        } else if record.has("Opts", "Diminuendo") {
            Some(Hairpin::Diminuendo)
        } else {
            None
        };
        self.set_hairpin(hairpin);
    }

    fn set_hairpin(&mut self, hairpin: Option<Hairpin>) {
        if hairpin == self.hairpin {
            return;
        }
        match self.hairpin {
            Some(Hairpin::Crescendo) => {
                self.push(StaffItem::Dynamic(DynamicMarking::CrescendoEnd));
            }
            Some(Hairpin::Diminuendo) => {
                self.push(StaffItem::Dynamic(DynamicMarking::DiminuendoEnd));
            }
            None => {}
        }
        match hairpin {
            Some(Hairpin::Crescendo) => {
                self.push(StaffItem::Dynamic(DynamicMarking::CrescendoStart));
            }
            Some(Hairpin::Diminuendo) => {
                self.push(StaffItem::Dynamic(DynamicMarking::DiminuendoStart));
            }
            None => {}
        }
        self.hairpin = hairpin;
    }

    fn tempo(&mut self, record: &Record, losses: &mut Losses) -> Option<()> {
        let quarters_per_beat = match record.get("Base").unwrap_or("Quarter") {
            "Eighth" => 0.5,
            "Eighth Dotted" => 0.75,
            "Quarter" => 1.0,
            "Quarter Dotted" => 1.5,
            "Half" => 2.0,
            "Half Dotted" => 3.0,
            _ => return None,
        };
        let tempo: f32 = record.number("Tempo")?;
        losses.add_if(quarters_per_beat != 1.0, Loss::TempoUnits);
        self.text(record.get("Text").unwrap_or(""));
        let bpm = (tempo * quarters_per_beat).round().clamp(1.0, 999.0);
        self.push(StaffItem::Tempo(bpm as u16));
        Some(())
    }

    fn dynamic(&mut self, record: &Record, losses: &mut Losses) -> Option<()> {
        let marking = match record.get("Style")? {
            "ppp" => DynamicMarking::Ppp,
            "pp" => DynamicMarking::Pp,
            "p" => DynamicMarking::P,
            "mp" => DynamicMarking::Mp,
            "mf" => DynamicMarking::Mf,
            "f" => DynamicMarking::F,
            "ff" => DynamicMarking::Ff,
            "fff" => DynamicMarking::Fff,
            _ => return None,
        };
        let custom = record.has("Opts", "Velocity") || record.has("Opts", "Volume");
        losses.add_if(custom, Loss::DynamicVolumes);
        self.push(StaffItem::Dynamic(marking));
        Some(())
    }

    fn text_object(&mut self, record: &Record, losses: &mut Losses) -> Option<()> {
        if record.get("Font") == Some("StaffSymbols") {
            losses.add(Loss::SymbolText);
        } else {
            self.text(record.get("Text")?);
        }
        Some(())
    }

    fn tempo_variance(&mut self, record: &Record, losses: &mut Losses) -> Option<()> {
        match record.get("Style")? {
            "Fermata" => self.fermata = Some(record.number("Pause")),
            "Breath Mark" => losses.add(Loss::Breaths),
            "Accelerando" => self.text("accel."),
            "Allargando" => self.text("allarg."),
            "Rallentando" => self.text("rall."),
            "Ritardando" => self.text("rit."),
            "Ritenuto" => self.text("riten."),
            "Rubato" => self.text("rubato"),
            "Stringendo" => self.text("string."),
            _ => return None,
        }
        Some(())
    }

    fn dynamic_variance(&mut self, record: &Record) -> Option<()> {
        self.text(match record.get("Style")? {
            "Crescendo" => "cresc.",
            "Decrescendo" => "decresc.",
            "Diminuendo" => "dim.",
            "Rinforzando" => "rfz",
            "Sforzando" => "sfz",
            _ => return None,
        });
        Some(())
    }

    /// An `Ending` without numbers only draws the bracket of the last one over another bar.
    fn ending(&mut self, record: &Record) {
        let numbers = record.list("Endings").filter_map(|n| n.parse().ok());
        let passes = EndingPasses {
            after_jump: record.has("Endings", "D"),
            ..EndingPasses::from_numbers(numbers)
        };
        if !passes.is_empty() {
            self.push(StaffItem::Ending(passes));
        }
    }

    /// Puts the fermata that came before the item just added on it. Grace notes pass it on.
    fn hold_last(&mut self, losses: &mut Losses) {
        let Some(last) = self.staff.items.last().filter(|i| !i.is_grace()) else {
            return;
        };
        if let Some(sixteenths) = self.fermata.take() {
            // On all but one staff it is usually 0
            let own = extra_sixteenths(length(last));
            losses.add_if(sixteenths.is_some_and(|s| s != 0 && s != own), Loss::FermataLengths);
            self.push(StaffItem::Fermata);
        }
    }

    fn flow(&mut self, record: &Record) -> Option<()> {
        let style = record.get("Style")?;
        let (_, mark) = FLOW_STYLES.iter().find(|(name, _)| *name == style)?;
        self.push(StaffItem::Flow(*mark));
        Some(())
    }

    fn finish(mut self, losses: &mut Losses) -> LayeredStaff {
        for _ in self.lyrics.iter().flatten().flatten() {
            losses.add(Loss::Lyrics);
        }
        self.fill_full_bar_rest(losses);
        self.set_hairpin(None);
        // With nothing after it, a fermata can only be meant for the last note
        if self.fermata.is_some() {
            if let Some(last) = self.staff.items.iter().rposition(|i| is_timed(i) && !i.is_grace()) {
                if fermata_on(&self.staff.items, last).is_none() {
                    self.staff.items.insert(last + 1, StaffItem::Fermata);
                }
            }
        }

        // NoteWorthy draws the closing barline as a staff property rather than an item.
        let has_music = self.staff.items.iter().any(is_timed);
        let ends_with_bar = {
            let mut before = self.staff.items.iter().rev().filter(|i| **i != StaffItem::Fermata);
            matches!(before.next(), Some(StaffItem::Barline(_)))
        };
        if let Some(ending_bar) = self.ending_bar.filter(|_| has_music && !ends_with_bar) {
            self.push(StaffItem::Barline(ending_bar));
        }

        // The model has no octave clefs. Transposing the whole staff keeps the pitch right as
        // long as every note on it is under the same kind of clef.
        match self.octaves_used[..] {
            [] | [0] => {}
            [octave] => {
                self.staff.transposition += octave * 12;
                losses.add(Loss::OctaveClefs);
            }
            _ => losses.add(Loss::MixedOctaveClefs),
        }

        // Without a clef NoteWorthy reads the staff as treble.
        let first_clef = self.staff.items.iter().position(|i| matches!(i, StaffItem::Clef(_)));
        let first_note = self.staff.items.iter().position(is_timed);
        if first_clef.is_none() || first_note < first_clef && first_note.is_some() {
            self.staff.items.insert(0, StaffItem::Clef(ClefType::Treble));
        }
        LayeredStaff {
            staff: self.staff,
            with_next: self.with_next,
            joined_to_next: self.joined_to_next,
            stems_up: self.stems_up,
        }
    }
}

fn parse_duration(record: &Record, key: &str) -> Option<Duration> {
    let base = match record.list(key).next()? {
        "Whole" => DurationBase::Whole,
        "Half" => DurationBase::Half,
        "4th" => DurationBase::Quarter,
        "8th" => DurationBase::Eighth,
        "16th" => DurationBase::Sixteenth,
        "32nd" => DurationBase::ThirtySecond,
        "64th" => DurationBase::SixtyFourth,
        _ => return None,
    };
    let dots = if record.has(key, "DblDotted") {
        2
    } else {
        u8::from(record.has(key, "Dotted"))
    };
    Some(Duration {
        base,
        dots,
        triplet: record.has(key, "Triplet"),
    })
}

struct Head {
    pos: i32,
    accidental: Option<Accidental>,
    tie: bool,
    special: bool,
}

/// Parses one notehead: accidental, staff position, notehead shape, tie. E.g. `#-2x^`.
fn parse_pos(text: &str) -> Option<Head> {
    let accidental = match text.chars().next()? {
        '#' => Some(Accidental::Sharp),
        'b' => Some(Accidental::Flat),
        'n' => Some(Accidental::Natural),
        'x' => Some(Accidental::DoubleSharp),
        'v' => Some(Accidental::DoubleFlat),
        _ => None,
    };
    let rest = &text[usize::from(accidental.is_some())..];
    let digits_end = rest
        .find(|c: char| !c.is_ascii_digit() && c != '-')
        .unwrap_or(rest.len());
    let (pos, suffix) = rest.split_at(digits_end);
    let pos = pos.parse().ok().filter(|p: &i32| p.abs() <= MAX_POS)?;
    Some(Head {
        pos,
        accidental,
        tie: suffix.contains('^'),
        special: !suffix.trim_end_matches('^').is_empty(),
    })
}
