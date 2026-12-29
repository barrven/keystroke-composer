use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::beaming::{item_ticks, match_beams, stem_directions, FileBeam};
use crate::editor::Cursor;
use crate::endings::EndingPasses;
use crate::fermatas::{extra_sixteenths, fermata_on};
use crate::jumps::remove_known;
use crate::line_breaks;
use crate::lyrics::{continues, split_verse, Lyric, MAX_VERSES};
use crate::model::{
    Accidental, BarlineType, BeamMode, ClefType, Duration, DurationBase, DynamicMarking, NoteEvent, Score,
    Staff, StaffItem, StaffJoin, StemMode, Voice,
};
use crate::playback::{duration_ticks, length};
use crate::staff_groups;
use crate::voices::{self, BarPlace};

use super::records::Record;
use super::split::{chord, split, Held};
use super::{NwcImport, FLOW_STYLES};

/// Farthest notehead from the center line that is accepted; anything beyond is a damaged value.
const MAX_POS: i32 = 60;
/// On one staff.
const MAX_VOICES: usize = 3;

/// What an import had to drop or change, in the order it is reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Loss {
    Lyrics,
    LyricsAbove,
    TwoRhythms,
    RestWithNote,
    HeldSlurs,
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
    CurveDirections,
    MultiBarRests,
    Unknown,
}

impl Loss {
    fn label(self) -> &'static str {
        match self {
            Loss::Lyrics => "lyrics that have no note to go under",
            Loss::LyricsAbove => "lyrics above the staff, now below",
            Loss::TwoRhythms => "chords with two rhythms, now the shorter one",
            Loss::RestWithNote => "rests written together with a note",
            Loss::HeldSlurs => "slurs from a held note into another voice",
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
            Loss::CurveDirections => "slurs and ties set to go above or below, now automatic",
            Loss::MultiBarRests => "signs for rests of several bars",
            Loss::Unknown => "items that could not be read",
        }
    }

    /// Whether the number of occurrences tells the user anything.
    fn counted(self) -> bool {
        !matches!(
            self,
            Loss::LyricsAbove
                | Loss::OctaveClefs
                | Loss::CurveDirections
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

    fn add_times(&mut self, loss: Loss, times: usize) {
        if times > 0 {
            *self.0.entry(loss).or_default() += times;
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
    // Without a single beam, nobody has decided about them.
    let has_beams = records.iter().any(|r| beam_of(r) != FileBeam::None);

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
                score.metadata.lyricist = field("Lyricist").to_string();
                score.metadata.comments = field("Comments").to_string();
            }
            "Editor" | "PgSetup" | "PgMargins" | "Font" => {}
            "AddStaff" => {
                if let Some(done) = current.take() {
                    staves.push(done.finish(&mut losses));
                }
                current = Some(StaffBuilder::new(record, has_beams));
            }
            _ => current
                // Clipboard text has no staff header
                .get_or_insert_with(|| StaffBuilder::new(record, has_beams))
                .add(record, &mut losses),
        }
    }
    if let Some(done) = current {
        staves.push(done.finish(&mut losses));
    }
    let breaks: BTreeSet<usize> = staves.iter().flat_map(|s| s.breaks.iter().copied()).collect();
    score.staves = join_layers(staves, &mut losses);
    voices::sync(&mut score, &mut Cursor::default());
    line_breaks::set(&mut score, &mut Cursor::default(), &breaks);
    keep_unusual_stems(&mut score);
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
    /// The longer parts of chords with two rhythms, for a voice of their own.
    held: Vec<Held>,
    /// Line breaks, as how many barlines come before each.
    breaks: BTreeSet<usize>,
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
                let fits = group.len() < MAX_VOICES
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
        // Stems of the first voice point up, whichever staff that was. A staff that is only there
        // now and then stays second, so that the first voice is the one that goes on.
        if let [a, b] = &mut group[..] {
            let gaps = |s: &LayeredStaff| {
                s.staff.items.iter().filter(|i| matches!(i, StaffItem::Space(_))).count()
            };
            if a.stems_up < 0 && b.stems_up > 0 && gaps(b) <= gaps(a) {
                std::mem::swap(a, b);
            }
        }
        // NoteWorthy needs these on every staff.
        let (top, others) = group.split_at_mut(1);
        others.iter_mut().for_each(|o| remove_known(&mut o.staff.items, &top[0].staff));
        let mut room = MAX_VOICES - group.len();
        let mut voices: Vec<Vec<StaffItem>> = Vec::new();
        for mut layer in group {
            let (held, lost) = split(&mut layer.staff, layer.held, room);
            losses.add_times(Loss::TwoRhythms, lost.chords);
            losses.add_times(Loss::RestWithNote, lost.rests);
            losses.add_times(Loss::HeldSlurs, lost.slurs);
            room -= held.len();
            voices.push(layer.staff.items);
            voices.extend(held);
        }
        for voice in &mut voices[1..] {
            unhide_unused_bars(voice);
        }
        let count = voices.len();
        for (i, items) in voices.into_iter().enumerate() {
            let voice = match i {
                0 => Voice::Top,
                _ if i + 1 == count => Voice::Bottom,
                _ => Voice::Middle,
            };
            joined.push(Staff { voice, items, ..first.clone() });
        }
    }
    joins.pop(); // there is nothing below the last staff
    losses.add_if(staff_groups::even_out(&mut joins), Loss::MixedGroups);
    staff_groups::set_joins(&mut joined, &joins);
    joined
}

/// Gaps in bars where a lower voice has no notes become plain rests, which aren't printed there.
pub(super) fn unhide_unused_bars(voice: &mut [StaffItem]) {
    let bars = voice.split_mut(|i| matches!(i, StaffItem::Barline(_)));
    for item in bars.filter(|bar| bar.iter().all(|i| i.notes().is_empty())).flatten() {
        if let StaffItem::Space(duration) = *item {
            *item = StaffItem::Rest(duration);
        }
    }
}

/// Leaves stems to the app where it draws them as the file does, so that they follow later changes.
fn keep_unusual_stems(score: &mut Score) {
    let mut plain = score.staves.clone();
    let items = plain.iter_mut().flat_map(|s| &mut s.items);
    items.for_each(|i| i.set_stem_mode(StemMode::Auto));
    let placements = voices::placements(&plain);
    for ((staff, plain), placements) in score.staves.iter_mut().zip(&plain).zip(&placements) {
        for (item, up) in staff.items.iter_mut().zip(stem_directions(plain, placements)) {
            if item.stem_mode().up() == up {
                item.set_stem_mode(StemMode::Auto);
            }
        }
    }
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
        StaffItem::Note(_) | StaffItem::Chord(_) | StaffItem::Rest(_) | StaffItem::Space(_)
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
    held: Vec<Held>,
    breaks: BTreeSet<usize>,
    /// How each note is beamed in the file, by item index.
    beams: Vec<(usize, FileBeam)>,
    has_beams: bool,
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
    fn new(record: &Record, has_beams: bool) -> Self {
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
            held: Vec::new(),
            breaks: BTreeSet::new(),
            beams: Vec::new(),
            has_beams,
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
            // The app spaces notes and staves itself
            "Spacer" | "Boundary" => return,
            "RestMultiBar" => return losses.add(Loss::MultiBarRests),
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
            Some(()) => losses.add_if(hidden && kind != "Rest", Loss::HiddenItems),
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
        if record.get("SysBreak") == Some("Y") {
            self.breaks.insert(self.place().0);
        }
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
        let rest = match bar[index] {
            StaffItem::Rest(duration) if duration == whole => StaffItem::Rest,
            StaffItem::Space(duration) if duration == whole => StaffItem::Space,
            _ => return,
        };
        let mut rests = Vec::new();
        while left > 0 {
            // A dotted whole rest only when it fills the bar, so 8/4 becomes two whole rests.
            let fits = |&&(length, _, _): &&(u32, DurationBase, u8)| {
                length == left || (length < left && length != 48)
            };
            let Some(&(length, base, dots)) = SPELLINGS.iter().find(fits) else {
                break;
            };
            rests.push(rest(Duration {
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

    /// The bar and time of whatever comes next.
    fn place(&self) -> BarPlace {
        let mut place = (0, 0);
        self.staff.items.iter().for_each(|item| voices::advance(&mut place, item));
        place
    }

    /// `Note` and `Chord`, plus `RestChord` (a rest and notes starting together).
    fn notes(&mut self, record: &Record, losses: &mut Losses) -> Option<()> {
        let has_rest = record.kind == "RestChord";
        // `Dur` belongs to `Pos`, `Dur2` to `Pos2`. In a RestChord `Dur` is the rest.
        let first = parse_duration(record, "Dur")?;
        let second = parse_duration(record, "Dur2");
        let grace = record.has("Dur", "Grace");
        let mut parts: Vec<Vec<NoteEvent>> = Vec::new();
        let mut special_heads = false;
        for (pos_key, dur_key, duration) in [("Pos", "Dur", Some(first)), ("Pos2", "Dur2", second)] {
            let mut notes = Vec::new();
            for text in record.list(pos_key) {
                let head = parse_pos(text)?;
                special_heads |= head.special;
                notes.push(NoteEvent {
                    grace,
                    beam: BeamMode::Auto,
                    stem: StemMode::Auto,
                    lyrics: Vec::new(),
                    pos: head.pos,
                    duration: duration.unwrap_or(first),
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
            parts.push(notes);
        }
        if parts.iter().all(Vec::is_empty) {
            return None;
        }

        self.common_losses(record, losses);
        let stem = match record.list("Opts").find_map(|o| o.strip_prefix("Stem=")) {
            Some("Up") => Some(true),
            Some("Down") => Some(false),
            _ => None,
        };
        self.stems_up += stem.map_or(0, |up| if up { 1 } else { -1 });
        losses.add_if(special_heads, Loss::Noteheads);
        losses.add_if(record.has("Opts", "Muted"), Loss::MutedNotes);

        let (mut main, held) = if has_rest {
            parts.retain(|p| !p.is_empty());
            parts.iter_mut().for_each(|p| set_stems(p, stem));
            let rest = StaffItem::Rest(first);
            let notes = chord(parts.concat());
            // The next item starts when the shorter part is done.
            if item_ticks(&notes) <= item_ticks(&rest) { (notes, Some(rest)) } else { (rest, Some(notes)) }
        } else {
            let average = |p: &[NoteEvent]| p.iter().map(|n| n.pos as f32).sum::<f32>() / p.len() as f32;
            let [a, b] = &mut parts[..] else {
                return None;
            };
            let ticks = |p: &[NoteEvent]| p.first().map_or(0, |n| duration_ticks(n.duration));
            if a.is_empty() || b.is_empty() || grace || ticks(a) == ticks(b) {
                let mut all = std::mem::take(a);
                // One stem for both, so one length as well
                all.append(b);
                set_stems(&mut all, stem);
                (chord(all), None)
            } else {
                // Each part has its own stem, the other way than the other one.
                let up = stem.unwrap_or(average(a) >= average(b));
                set_stems(a, Some(up));
                set_stems(b, Some(!up));
                let first_is_short = ticks(a) < ticks(b);
                let (a, b) = (chord(std::mem::take(a)), chord(std::mem::take(b)));
                if first_is_short { (a, Some(b)) } else { (b, Some(a)) }
            }
        };
        let mut held = held;
        let sung = if main.notes().is_empty() { held.as_mut() } else { Some(&mut main) };
        if let Some(sung) = sung {
            let lyrics = self.syllables(record, sung.notes());
            match sung {
                StaffItem::Note(note) => note.lyrics = lyrics,
                StaffItem::Chord(notes) => notes[0].lyrics = lyrics,
                _ => {}
            }
        }
        self.hairpin_at(record);
        self.held.extend(held.map(|item| Held { place: self.place(), item }));
        self.beams.push((self.staff.items.len(), beam_of(record)));
        self.push(main);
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
        let hidden = record.get("Visibility") == Some("Never");
        self.push(if hidden { StaffItem::Space(duration) } else { StaffItem::Rest(duration) });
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
        losses.add_if(has_direction(record), Loss::CurveDirections);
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
        if self.has_beams {
            self.staff.items = match_beams(std::mem::take(&mut self.staff.items), &self.beams);
        }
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
            held: self.held,
            breaks: self.breaks,
        }
    }
}

/// Stems of whole notes don't show.
fn set_stems(notes: &mut [NoteEvent], up: Option<bool>) {
    if let Some(up) = up {
        let with_stem = notes.iter_mut().filter(|n| n.duration.base != DurationBase::Whole);
        with_stem.for_each(|n| n.stem = StemMode::from_up(up));
    }
}

/// `Beam=First`, `Beam` and `Beam=End`; notes without it have their own flag.
fn beam_of(record: &Record) -> FileBeam {
    match record.list("Opts").find(|o| o.split('=').next() == Some("Beam")) {
        None => FileBeam::None,
        Some("Beam=First") => FileBeam::Starts,
        Some(_) => FileBeam::Continues,
    }
}

/// Whether a slur or tie is set to go `Upward` or `Downward`.
fn has_direction(record: &Record) -> bool {
    record.list("Opts").any(|o| o.starts_with("Slur=") || o.starts_with("Tie="))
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
