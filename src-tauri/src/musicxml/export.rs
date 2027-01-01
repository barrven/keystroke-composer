use std::collections::HashMap;
use std::fmt::Write;
use std::ops::Range;

use super::{
    AccidentalState, AppExtras, SavedLayout, AFTER_JUMP_INSTRUCTION, APP_NAME, APP_TAG, BEAM_INSTRUCTIONS,
    AFTER_VOICES_INSTRUCTION, COMMENTS_FIELD, FERMATA_INSTRUCTION, HAIRPIN_END_INSTRUCTIONS,
    LINE_BREAK_INSTRUCTION, REPEAT_START_INSTRUCTION, SLUR_INSTRUCTION, SPACE_INSTRUCTION,
    STEM_INSTRUCTIONS, TEXT_INSTRUCTION, VOICE_INSTRUCTIONS,
};
use crate::arrange::is_arranged;
use crate::beaming::beamed_items;
use crate::endings::{ending_spans, EndingSpan};
use crate::jumps::FlowMark;
use crate::lyrics::Lyric;
use crate::model::{
    Accidental, BarlineType, ClefType, Duration, DurationBase, DynamicMarking, NoteEvent, Score,
    Staff, StaffItem, StaffJoin, TempoMark,
};
use crate::multi_rests::{self, MultiRest};
use crate::staff_groups;
use crate::texts::StaffText;
use crate::tuplets::{self, Tuplet};
use crate::voices::{groups, placements, Placement};

/// Divisions per quarter note, at least. Represents every `Duration` without a tuplet exactly, and
/// triplets, too.
const DIVISIONS: u32 = 192;

/// Divisions per quarter note with which everything in the score is a whole number.
fn divisions_for(score: &Score) -> u32 {
    let gcd = |mut a: u32, mut b: u32| {
        while b > 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    let rest = |item: &StaffItem| match item {
        StaffItem::Rest(duration) | StaffItem::Space(duration) => duration.tuplet,
        _ => None,
    };
    let items = score.staves.iter().flat_map(|s| &s.items);
    let tuplets = items.flat_map(|i| i.notes().iter().map(|n| n.duration.tuplet).chain([rest(i)]));
    tuplets.flatten().fold(DIVISIONS, |divisions, Tuplet { actual, normal }| {
        let parts = u32::from(actual) / gcd(actual.into(), normal.into());
        // 64 for a double-dotted 64th
        let needed = 64 * parts;
        divisions / gcd(divisions, needed) * needed
    })
}

/// Writes a score as an uncompressed MusicXML 4.0 `score-partwise` document.
pub fn export_musicxml(score: &Score) -> String {
    let mut x = Xml::default();
    x.out.push_str(concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<!DOCTYPE score-partwise PUBLIC \"-//Recordare//DTD MusicXML 4.0 Partwise//EN\" ",
        "\"http://www.musicxml.org/dtds/partwise.dtd\">\n",
    ));
    x.open("score-partwise version=\"4.0\"");
    write_header(&mut x, score);

    let divisions = divisions_for(score);
    let rests = multi_rests::find(&score.staves);
    let parts: Vec<Vec<PartWriter>> =
        groups(&score.staves).into_iter().map(|range| part_writers(score, range, divisions, &rests)).collect();
    let measure_count = parts.iter().flatten().map(|w| w.measures.len()).max().unwrap_or(0);
    for (i, voices) in parts.into_iter().enumerate() {
        x.open(&format!("part id=\"P{}\"", i + 1));
        let base_bpm = (i == 0).then_some(score.tempo_map.base_bpm);
        write_part(&mut x, voices, measure_count, base_bpm);
        x.close("part");
    }
    x.close("score-partwise");
    x.out
}

fn write_header(x: &mut Xml, score: &Score) {
    let meta = &score.metadata;
    if !meta.title.is_empty() {
        x.open("work");
        x.leaf("work-title", &meta.title);
        x.close("work");
    }
    x.open("identification");
    if !meta.composer.is_empty() {
        x.leaf("creator type=\"composer\"", &meta.composer);
    }
    if !meta.lyricist.is_empty() {
        x.leaf("creator type=\"lyricist\"", &meta.lyricist);
    }
    if !meta.copyright.is_empty() {
        x.leaf("rights", &meta.copyright);
    }
    x.open("encoding");
    x.leaf("software", &format!("{APP_NAME} {}", env!("CARGO_PKG_VERSION")));
    x.close("encoding");
    let extras = AppExtras {
        margins: [
            meta.margin_top,
            meta.margin_left,
            meta.margin_right,
            meta.margin_bottom,
        ],
        tempo_changes: score.tempo_map.changes.clone(),
        layout: is_arranged(score).then(|| SavedLayout {
            headings: meta.heading_moves.clone(),
            staves: score.staves.iter().map(|s| s.layout.clone()).collect(),
        }),
    };
    if let Ok(json) = serde_json::to_string(&extras) {
        x.open("miscellaneous");
        if !meta.comments.is_empty() {
            x.leaf(&format!("miscellaneous-field name=\"{COMMENTS_FIELD}\""), &meta.comments);
        }
        x.leaf(&format!("miscellaneous-field name=\"{APP_TAG}\""), &json);
        x.close("miscellaneous");
    }
    x.close("identification");

    x.open("part-list");
    let joins = staff_groups::joins(&score.staves);
    let staff_groups = staff_groups::groups(&joins);
    for (i, voices) in groups(&score.staves).into_iter().enumerate() {
        if let Some(group) = staff_groups.iter().find(|g| g.start == i && g.len() > 1) {
            let style = staff_groups::style(&joins, group);
            let symbol = if style == StaffJoin::Brace { "brace" } else { "bracket" };
            x.open("part-group type=\"start\" number=\"1\"");
            x.leaf("group-symbol", symbol);
            x.leaf("group-barline", if style.shares_barlines() { "yes" } else { "no" });
            x.close("part-group");
        }
        let staff = &score.staves[voices.start];
        let n = i + 1;
        let patch = &staff.instrument;
        x.open(&format!("score-part id=\"P{n}\""));
        x.leaf("part-name", &staff.name);
        x.open(&format!("score-instrument id=\"P{n}-I1\""));
        x.leaf("instrument-name", &staff.name);
        x.close("score-instrument");
        x.open(&format!("midi-instrument id=\"P{n}-I1\""));
        x.leaf("midi-channel", &(patch.channel as u32 + 1).to_string());
        x.leaf("midi-bank", &(patch.bank as u32 + 1).to_string());
        x.leaf("midi-program", &(patch.program as u32 + 1).to_string());
        // MIDI 0..=127 becomes a percentage, and pan becomes degrees around center (64).
        x.leaf("volume", &format!("{:.2}", patch.volume as f64 / 1.27));
        x.leaf("pan", &format!("{:.2}", (patch.pan as f64 - 64.0) * 90.0 / 64.0));
        x.close("midi-instrument");
        x.close("score-part");
        if staff_groups.iter().any(|g| g.end == n && g.len() > 1) {
            x.empty("part-group type=\"stop\" number=\"1\"");
        }
    }
    x.close("part-list");
}

/// One bar of a staff. `closing` is `None` when the staff ends without a barline.
#[derive(Default, Clone)]
struct Measure<'a> {
    /// Index of the first item within the staff.
    start: usize,
    items: Vec<&'a StaffItem>,
    closing: Option<BarlineType>,
    /// The closing barline has a fermata, which is not in `items`.
    fermata: bool,
}

fn is_timed(item: &StaffItem) -> bool {
    matches!(
        item,
        StaffItem::Note(_) | StaffItem::Chord(_) | StaffItem::Rest(_) | StaffItem::Space(_)
    )
}

/// Splits a staff's linear stream at its barlines.
///
/// MusicXML puts a start-repeat on the left edge of a measure, so `RepeatStart` stays in `items`
/// as the first thing in the bar it opens. The bar before it then ends in a plain barline, unless
/// there is nothing in between to put in a bar (start of the score, or `:||:`).
fn split_measures(items: &[StaffItem]) -> Vec<Measure<'_>> {
    let mut measures: Vec<Measure> = Vec::new();
    let mut cur = Measure::default();
    for (index, item) in items.iter().enumerate() {
        if *item == StaffItem::Fermata && index > 0 && cur.items.is_empty() {
            if let (StaffItem::Barline(_), Some(measure)) = (&items[index - 1], measures.last_mut()) {
                measure.fermata = true;
                continue;
            }
        }
        if cur.items.is_empty() {
            cur.start = index;
        }
        match item {
            StaffItem::Barline(BarlineType::RepeatStart) => {
                let after_plain_bar = measures
                    .last()
                    .is_some_and(|m| m.closing == Some(BarlineType::Single));
                let has_content = cur
                    .items
                    .iter()
                    .any(|i| is_timed(i) || matches!(i, StaffItem::Barline(_)));
                if has_content || after_plain_bar {
                    cur.closing = Some(BarlineType::Single);
                    measures.push(std::mem::take(&mut cur));
                    cur.start = index;
                }
                cur.items.push(item);
            }
            StaffItem::Barline(kind) => {
                cur.closing = Some(*kind);
                measures.push(std::mem::take(&mut cur));
            }
            _ => cur.items.push(item),
        }
    }
    if !cur.items.is_empty() || measures.is_empty() {
        measures.push(cur);
    }
    measures
}

/// Start/stop marks for one note, chord or rest.
#[derive(Default, Clone, Copy)]
struct Marks {
    slur_start: bool,
    slur_stop: bool,
    tuplet_start: bool,
    tuplet_stop: bool,
    fermata: bool,
    /// `<beam>` value for the eighth, 16th, 32nd and 64th beam.
    beams: [Option<&'static str>; 4],
}

/// Writes one voice of a part. The first voice also writes everything the voices share.
struct PartWriter<'a> {
    staff: &'a Staff,
    measures: Vec<Measure<'a>>,
    /// MusicXML voice number, counted from 1.
    number: usize,
    placements: Vec<Placement>,
    /// How many barlines the first voice of the staff has. It writes those for every voice.
    first_barlines: usize,
    clef: ClefType,
    /// Per quarter note.
    divisions: u32,
    /// Length of a full bar, in divisions.
    bar_length: u32,
    /// How far into the measure the voice has been written, in divisions.
    position: u32,
    accidentals: AccidentalState,
    slurring: bool,
    /// Verses whose last syllable ended in a hyphen.
    open_words: Vec<u8>,
    beams: HashMap<usize, [Option<&'static str>; 4]>,
    /// Endings by the item index of the barline they reach.
    endings: HashMap<usize, EndingSpan>,
    /// Rests that all staves have for several bars, by the index of the first one: how many bars.
    multi_rests: HashMap<usize, u16>,
}

fn part_writers<'a>(score: &'a Score, range: Range<usize>, divisions: u32, rests: &[MultiRest]) -> Vec<PartWriter<'a>> {
    let voices = &score.staves[range.clone()];
    let is_barline = |i: &&StaffItem| matches!(i, StaffItem::Barline(_));
    let first_barlines = voices[0].items.iter().filter(is_barline).count();
    let voices = voices.iter().zip(placements(voices)).enumerate();
    voices
        .map(|(i, (staff, placements))| PartWriter {
            staff,
            measures: split_measures(&staff.items),
            number: i + 1,
            placements,
            first_barlines,
            clef: ClefType::Treble,
            divisions,
            bar_length: 4 * divisions,
            position: 0,
            accidentals: AccidentalState::default(),
            slurring: false,
            open_words: Vec::new(),
            beams: beam_marks(staff),
            endings: ending_spans(&staff.items).into_iter().map(|s| (s.end, s)).collect(),
            multi_rests: rests.iter().filter_map(|r| Some((r.rests[range.start + i]?.0, r.bars))).collect(),
        })
        .collect()
}

/// Writes the measures of a part: the first voice of each, then the others from the same start.
fn write_part(x: &mut Xml, mut voices: Vec<PartWriter>, count: usize, base_bpm: Option<u16>) {
    for i in 0..count {
        x.open(&format!("measure number=\"{}\"", i + 1));
        let (first, others) = voices.split_at_mut(1);
        let first = &mut first[0];
        first.position = 0;
        if i < first.measures.len() {
            first.write_measure(x, i, base_bpm.filter(|_| i == 0));
        } else {
            x.app_instruction("pad");
            first.write_full_bar_rest(x);
        }

        let mut written = first.position;
        let mut has_others = false;
        for voice in others.iter_mut().filter(|v| i < v.measures.len()) {
            if written > 0 {
                x.open("backup");
                x.leaf("duration", &written.to_string());
                x.close("backup");
            }
            let names = VOICE_INSTRUCTIONS.iter();
            if let Some((_, name)) = names.clone().find(|(v, _)| *v == voice.staff.voice) {
                x.app_instruction(name);
            }
            voice.position = 0;
            voice.write_measure(x, i, None);
            voice.write_closing(x, i);
            written = voice.position;
            has_others = true;
        }
        if i < first.measures.len() {
            if has_others {
                x.app_instruction(AFTER_VOICES_INSTRUCTION);
            }
            first.write_closing(x, i);
        }
        x.close("measure");
    }
}

impl PartWriter<'_> {
    fn is_first(&self) -> bool {
        self.number == 1
    }

    /// Whether the first voice writes the barline that this voice has at `item`.
    fn is_shared_barline(&self, item: usize) -> bool {
        let before = self.staff.items[..item].iter();
        !self.is_first()
            && before.filter(|i| matches!(i, StaffItem::Barline(_))).count() < self.first_barlines
    }

    /// Writes everything in a measure but its closing barline.
    fn write_measure(&mut self, x: &mut Xml, number: usize, base_bpm: Option<u16>) {
        let Measure { start, items, closing, .. } = self.measures[number].clone();
        if closing.is_none() {
            x.app_instruction("open");
        }
        self.accidentals.start_bar();
        let marks = self.marks(start, &items);
        let mut index = 0;
        if number == 0 {
            let mark = usize::from(matches!(items.first(), Some(StaffItem::Rehearsal(_))));
            index += self.write_attributes(x, &items[mark..], true);
            if let Some(bpm) = base_bpm {
                x.empty(&format!("sound tempo=\"{bpm}\""));
            }
            if mark > 0 {
                self.write_item(x, items[0], start, marks[0]);
                index += 1;
            }
        }
        while let Some(item) = items.get(index) {
            if let Some(bars) = self.multi_rests.get(&(start + index)).filter(|_| self.is_first()) {
                x.open("attributes");
                x.open("measure-style");
                x.leaf("multiple-rest", &bars.to_string());
                x.close("measure-style");
                x.close("attributes");
            }
            index += match item {
                StaffItem::Clef(_) | StaffItem::KeySignature(_) | StaffItem::TimeSignature { .. } => {
                    self.write_attributes(x, &items[index..], false)
                }
                // Programs expect a clef or key before any directions.
                StaffItem::Rehearsal(_) if items.get(index + 1).is_some_and(|i| {
                    matches!(i, StaffItem::Clef(_) | StaffItem::KeySignature(_) | StaffItem::TimeSignature { .. })
                }) => {
                    let used = self.write_attributes(x, &items[index + 1..], false);
                    self.write_item(x, item, start + index, marks[index]);
                    1 + used
                }
                StaffItem::Fermata if index > 0 && is_timed(items[index - 1]) => 1,
                _ => {
                    self.write_item(x, item, start + index, marks[index]);
                    1
                }
            };
        }
        if self.is_first() && !items.iter().any(|i| is_timed(i)) {
            x.app_instruction("filler");
            self.write_full_bar_rest(x);
        }
    }

    fn write_closing(&self, x: &mut Xml, number: usize) {
        let measure = &self.measures[number];
        let end = measure.start + measure.items.len();
        let closing = measure.closing.filter(|_| !self.is_shared_barline(end));
        let style = match closing {
            Some(BarlineType::Double) => Some("light-light"),
            Some(BarlineType::Final) | Some(BarlineType::RepeatEnd) => Some("light-heavy"),
            _ => None,
        };
        let ending = self.endings.get(&end);
        if style.is_some() || ending.is_some() || measure.fermata {
            x.open("barline location=\"right\"");
            if let Some(style) = style {
                x.leaf("bar-style", style);
            }
            if measure.fermata {
                x.empty("fermata");
            }
            if let Some(ending) = ending {
                let kind = if ending.closed { "stop" } else { "discontinue" };
                let numbers = ending.passes.list();
                x.empty(&format!("ending number=\"{numbers}\" type=\"{kind}\""));
            }
            if closing == Some(BarlineType::RepeatEnd) {
                x.empty("repeat direction=\"backward\"");
            }
            x.close("barline");
        }
    }

    /// Writes the leading run of clef, key and time items as one `<attributes>` element and
    /// returns how many items it used. Only the first voice puts them in the file. The reader restores them in clef, key, time order, so an
    /// item that breaks that order is left for another `<attributes>`.
    fn write_attributes(&mut self, x: &mut Xml, items: &[&StaffItem], first: bool) -> usize {
        let (mut clef, mut key, mut time) = (None, None, None);
        let mut used = 0;
        for item in items {
            match item {
                StaffItem::Clef(c) if clef.is_none() && key.is_none() && time.is_none() => {
                    clef = Some(*c)
                }
                StaffItem::KeySignature(k) if key.is_none() && time.is_none() => key = Some(*k),
                StaffItem::TimeSignature {
                    numerator,
                    denominator,
                } if time.is_none() => time = Some((*numerator, *denominator)),
                _ => break,
            }
            used += 1;
        }
        if let Some(fifths) = key {
            self.accidentals.fifths = fifths;
        }
        if let Some((beats, beat_type)) = time {
            self.bar_length =
                (4 * self.divisions * beats as u32 / (beat_type as u32).max(1)).max(1);
        }
        self.clef = clef.unwrap_or(self.clef);
        if !self.is_first() {
            return used;
        }

        x.open("attributes");
        if first {
            x.leaf("divisions", &self.divisions.to_string());
        }
        if let Some(fifths) = key {
            x.open("key");
            x.leaf("fifths", &fifths.to_string());
            x.close("key");
        }
        if let Some((beats, beat_type)) = time {
            x.open("time");
            x.leaf("beats", &beats.to_string());
            x.leaf("beat-type", &beat_type.to_string());
            x.close("time");
        }
        if let Some(clef) = clef {
            let (sign, line) = match clef {
                ClefType::Treble => ("G", Some("2")),
                ClefType::Bass => ("F", Some("4")),
                ClefType::Alto => ("C", Some("3")),
                ClefType::Tenor => ("C", Some("4")),
                ClefType::Percussion => ("percussion", None),
            };
            x.open("clef");
            x.leaf("sign", sign);
            if let Some(line) = line {
                x.leaf("line", line);
            }
            x.close("clef");
        }
        if first && self.staff.transposition != 0 {
            const DIATONIC: [i32; 12] = [0, 1, 1, 2, 2, 3, 3, 4, 5, 5, 6, 6];
            let semitones = self.staff.transposition as i32;
            let (octaves, chromatic) = (semitones / 12, semitones % 12);
            x.open("transpose");
            let diatonic = DIATONIC[chromatic.unsigned_abs() as usize] * chromatic.signum();
            x.leaf("diatonic", &diatonic.to_string());
            x.leaf("chromatic", &chromatic.to_string());
            if octaves != 0 {
                x.leaf("octave-change", &octaves.to_string());
            }
            x.close("transpose");
        }
        x.close("attributes");
        used
    }

    fn write_item(&mut self, x: &mut Xml, item: &StaffItem, index: usize, marks: Marks) {
        let placement = self.placements[index];
        match item {
            StaffItem::Barline(_) if self.is_shared_barline(index) => {
                x.app_instruction(REPEAT_START_INSTRUCTION);
            }
            StaffItem::Barline(_) => {
                // Only `RepeatStart` is left inside a measure; see `split_measures`.
                x.open("barline location=\"left\"");
                x.leaf("bar-style", "heavy-light");
                x.empty("repeat direction=\"forward\"");
                x.close("barline");
            }
            StaffItem::Note(note) => self.write_notes(x, std::slice::from_ref(note), placement, marks),
            StaffItem::Chord(notes) => self.write_notes(x, notes, placement, marks),
            StaffItem::Rest(duration) | StaffItem::Space(duration) => {
                let length = duration.ticks(self.divisions);
                // Rests that only fill up a voice would clutter the staff in other programs.
                x.open(if placement.filler { "note print-object=\"no\"" } else { "note" });
                if matches!(item, StaffItem::Space(_)) {
                    x.app_instruction(SPACE_INSTRUCTION);
                }
                let fills_bar = duration.fills_bar.is_some();
                x.empty(if fills_bar { "rest measure=\"yes\"" } else { "rest" });
                x.leaf("duration", &length.to_string());
                self.position += length;
                x.leaf("voice", &self.number.to_string());
                if !fills_bar {
                    write_note_type(x, *duration, None, None);
                }
                write_notations(x, marks, None);
                x.close("note");
                self.accidentals.finish_event(false);
            }
            StaffItem::Dynamic(mark) => self.write_dynamic(x, *mark),
            StaffItem::Tempo(TempoMark { bpm, words }) => {
                x.open("direction placement=\"above\"");
                if !words.is_empty() {
                    x.open("direction-type");
                    x.leaf("words xml:space=\"preserve\"", words);
                    x.close("direction-type");
                }
                x.open("direction-type");
                x.open("metronome");
                x.leaf("beat-unit", "quarter");
                x.leaf("per-minute", &bpm.to_string());
                x.close("metronome");
                x.close("direction-type");
                self.write_direction_voice(x);
                x.empty(&format!("sound tempo=\"{bpm}\""));
                x.close("direction");
            }
            StaffItem::Text(StaffText { text, below }) => {
                let placement = if *below { "below" } else { "above" };
                x.open(&format!("direction placement=\"{placement}\""));
                if FlowMark::from_words(text).is_some() {
                    x.app_instruction(TEXT_INSTRUCTION);
                }
                x.open("direction-type");
                x.leaf("words xml:space=\"preserve\"", text);
                x.close("direction-type");
                self.write_direction_voice(x);
                x.close("direction");
            }
            StaffItem::Ending(passes) => {
                x.open("barline location=\"left\"");
                if passes.after_jump {
                    x.app_instruction(AFTER_JUMP_INSTRUCTION);
                }
                x.empty(&format!("ending number=\"{}\" type=\"start\"", passes.list()));
                x.close("barline");
            }
            StaffItem::Fermata => x.app_instruction(FERMATA_INSTRUCTION),
            StaffItem::LineBreak => {
                x.app_instruction(LINE_BREAK_INSTRUCTION);
                x.empty("print new-system=\"yes\"");
            }
            StaffItem::Flow(mark) => write_flow(x, *mark),
            StaffItem::Rehearsal(label) => {
                x.open("direction placement=\"above\"");
                x.open("direction-type");
                x.leaf("rehearsal enclosure=\"square\" font-weight=\"bold\"", label);
                x.close("direction-type");
                x.close("direction");
            }
            StaffItem::Clef(_) | StaffItem::KeySignature(_) | StaffItem::TimeSignature { .. } => {
                unreachable!("handled by write_attributes")
            }
        }
    }

    /// Directions without a voice belong to the first one.
    fn write_direction_voice(&self, x: &mut Xml) {
        if !self.is_first() {
            x.leaf("voice", &self.number.to_string());
        }
    }

    fn write_notes(
        &mut self,
        x: &mut Xml,
        notes: &[NoteEvent],
        placement: Placement,
        marks: Marks,
    ) {
        // A chord advances by its first note's duration, and the others may not be longer.
        let grace = notes.first().is_some_and(|n| n.grace);
        let mut lyrics = notes.iter().map(|n| &n.lyrics).find(|l| !l.is_empty());
        let divisions = self.divisions;
        let mut notes: Vec<&NoteEvent> = notes.iter().collect();
        notes.sort_by_key(|n| std::cmp::Reverse(n.duration.ticks(divisions)));
        if !grace {
            self.position += notes.first().map_or(0, |n| n.duration.ticks(divisions));
        }

        for (i, note) in notes.into_iter().enumerate() {
            let step = self.clef.center_diatonic_step() + note.pos;
            let tied_into = self.accidentals.is_tied_into(step);
            let alter = self.accidentals.write(step, note.accidental, note.tie);
            let name = ["C", "D", "E", "F", "G", "A", "B"][step.rem_euclid(7) as usize];
            let octave = step.div_euclid(7).clamp(0, 9).to_string();

            x.open("note");
            if let Some((_, name)) = BEAM_INSTRUCTIONS.iter().find(|(mode, _)| *mode == note.beam) {
                x.app_instruction(name);
            }
            if let Some((_, name)) = STEM_INSTRUCTIONS.iter().find(|(mode, _)| *mode == note.stem) {
                x.app_instruction(name);
            }
            if note.slur {
                x.app_instruction(SLUR_INSTRUCTION);
            }
            if grace {
                x.empty("grace");
            }
            if note.cue {
                x.empty("cue");
            }
            if i > 0 {
                x.empty("chord");
            }
            if self.clef == ClefType::Percussion {
                x.open("unpitched");
                x.leaf("display-step", name);
                x.leaf("display-octave", &octave);
                x.close("unpitched");
            } else {
                x.open("pitch");
                x.leaf("step", name);
                if alter != 0 {
                    x.leaf("alter", &alter.to_string());
                }
                x.leaf("octave", &octave);
                x.close("pitch");
            }
            if !grace {
                x.leaf("duration", &note.duration.ticks(divisions).to_string());
            }
            if tied_into {
                x.empty("tie type=\"stop\"");
            }
            if note.tie {
                x.empty("tie type=\"start\"");
            }
            x.leaf("voice", &self.number.to_string());
            write_note_type(x, note.duration, note.accidental, placement.stem_up);
            let marks = if i == 0 { marks } else { Marks::default() };
            for (level, value) in marks.beams.iter().enumerate() {
                if let Some(value) = value {
                    x.leaf(&format!("beam number=\"{}\"", level + 1), value);
                }
            }
            write_notations(x, marks, Some((note, tied_into)));
            for lyric in lyrics.take().into_iter().flatten() {
                self.write_lyric(x, lyric);
            }
            x.close("note");
        }
        self.accidentals.finish_event(grace);
    }

    fn write_dynamic(&self, x: &mut Xml, mark: DynamicMarking) {
        let (name, wedge) = match mark {
            DynamicMarking::Ppp => ("ppp", false),
            DynamicMarking::Pp => ("pp", false),
            DynamicMarking::P => ("p", false),
            DynamicMarking::Mp => ("mp", false),
            DynamicMarking::Mf => ("mf", false),
            DynamicMarking::F => ("f", false),
            DynamicMarking::Ff => ("ff", false),
            DynamicMarking::Fff => ("fff", false),
            DynamicMarking::CrescendoStart => ("crescendo", true),
            DynamicMarking::DiminuendoStart => ("diminuendo", true),
            DynamicMarking::CrescendoEnd | DynamicMarking::DiminuendoEnd => ("stop", true),
        };
        x.open("direction placement=\"below\"");
        if let Some((_, name)) = HAIRPIN_END_INSTRUCTIONS.iter().find(|(end, _)| *end == mark) {
            x.app_instruction(name);
        }
        x.open("direction-type");
        if wedge {
            x.empty(&format!("wedge type=\"{name}\""));
        } else {
            x.open("dynamics");
            x.empty(name);
            x.close("dynamics");
        }
        x.close("direction-type");
        self.write_direction_voice(x);
        x.close("direction");
    }

    fn write_lyric(&mut self, x: &mut Xml, lyric: &Lyric) {
        let inside_word = self.open_words.contains(&lyric.verse);
        self.open_words.retain(|v| *v != lyric.verse);
        if lyric.hyphen {
            self.open_words.push(lyric.verse);
        }
        x.open(&format!("lyric number=\"{}\"", u32::from(lyric.verse) + 1));
        x.leaf(
            "syllabic",
            match (inside_word, lyric.hyphen) {
                (false, false) => "single",
                (false, true) => "begin",
                (true, true) => "middle",
                (true, false) => "end",
            },
        );
        x.leaf("text", &lyric.text);
        x.close("lyric");
    }

    fn write_full_bar_rest(&mut self, x: &mut Xml) {
        self.position += self.bar_length;
        x.open("note");
        x.empty("rest measure=\"yes\"");
        x.leaf("duration", &self.bar_length.to_string());
        x.leaf("voice", &self.number.to_string());
        x.close("note");
    }

    /// Works out slur, beam and tuplet marks for each item of a measure.
    fn marks(&mut self, start: usize, items: &[&StaffItem]) -> Vec<Marks> {
        let mut marks = vec![Marks::default(); items.len()];
        for (i, mark) in marks.iter_mut().enumerate() {
            mark.beams = self.beams.get(&(start + i)).copied().unwrap_or_default();
            mark.fermata = items.get(i + 1) == Some(&&StaffItem::Fermata);
        }

        // The AST flags every slurred-to-the-next note; MusicXML wants one start and one stop.
        for (item, mark) in items.iter().zip(&mut marks) {
            let slurred = match item {
                StaffItem::Note(n) => n.slur,
                StaffItem::Chord(notes) => notes.iter().any(|n| n.slur),
                _ => continue,
            };
            mark.slur_start = slurred && !self.slurring;
            mark.slur_stop = !slurred && self.slurring;
            self.slurring = slurred;
        }

        let items: Vec<StaffItem> = items.iter().map(|item| (*item).clone()).collect();
        for group in tuplets::groups(&items).iter().filter(|g| g.complete) {
            marks[group.items[0]].tuplet_start = true;
            marks[group.items[group.items.len() - 1]].tuplet_stop = true;
        }
        marks
    }
}

/// `<beam>` values for every beamed item of a staff, by item index.
fn beam_marks(staff: &Staff) -> HashMap<usize, [Option<&'static str>; 4]> {
    let mut marks = HashMap::new();
    for group in beamed_items(staff) {
        let has = |at: Option<usize>, level: u8| {
            at.and_then(|at| group.get(at))
                .is_some_and(|&item| staff.items[item].beam_count() > level)
        };
        for (at, &item) in group.iter().enumerate() {
            let beams = [0, 1, 2, 3].map(|level| {
                let before = has(at.checked_sub(1), level);
                let after = has(Some(at + 1), level);
                has(Some(at), level).then_some(match (before, after) {
                    (true, true) => "continue",
                    (true, false) => "end",
                    (false, true) => "begin",
                    (false, false) if at == 0 => "forward hook",
                    (false, false) => "backward hook",
                })
            });
            marks.insert(item, beams);
        }
    }
    marks
}

/// Also writes which way the stem points, where that isn't left to the pitch.
fn write_note_type(
    x: &mut Xml,
    duration: Duration,
    accidental: Option<Accidental>,
    stem_up: Option<bool>,
) {
    x.leaf(
        "type",
        match duration.base {
            DurationBase::Whole => "whole",
            DurationBase::Half => "half",
            DurationBase::Quarter => "quarter",
            DurationBase::Eighth => "eighth",
            DurationBase::Sixteenth => "16th",
            DurationBase::ThirtySecond => "32nd",
            DurationBase::SixtyFourth => "64th",
        },
    );
    for _ in 0..duration.dots.min(2) {
        x.empty("dot");
    }
    if let Some(accidental) = accidental {
        x.leaf(
            "accidental",
            match accidental {
                Accidental::DoubleFlat => "flat-flat",
                Accidental::Flat => "flat",
                Accidental::Natural => "natural",
                Accidental::Sharp => "sharp",
                Accidental::DoubleSharp => "double-sharp",
            },
        );
    }
    if let Some(Tuplet { actual, normal }) = duration.tuplet {
        x.open("time-modification");
        x.leaf("actual-notes", &actual.to_string());
        x.leaf("normal-notes", &normal.to_string());
        x.close("time-modification");
    }
    if let Some(up) = stem_up {
        x.leaf("stem", if up { "up" } else { "down" });
    }
}

/// `note` pairs the note with whether a tie leads into it; rests pass `None`.
fn write_notations(x: &mut Xml, marks: Marks, note: Option<(&NoteEvent, bool)>) {
    let mut lines: Vec<&str> = Vec::new();
    if let Some((note, tied_into)) = note {
        if tied_into {
            lines.push("tied type=\"stop\"");
        }
        if note.tie {
            lines.push("tied type=\"start\"");
        }
    }
    for (on, line) in [
        (marks.slur_stop, "slur type=\"stop\" number=\"1\""),
        (marks.slur_start, "slur type=\"start\" number=\"1\""),
        (marks.tuplet_start, "tuplet type=\"start\""),
        (marks.tuplet_stop, "tuplet type=\"stop\""),
    ] {
        if on {
            lines.push(line);
        }
    }
    let mut articulations: Vec<&str> = Vec::new();
    if let Some((note, _)) = note {
        let a = note.articulations;
        for (on, name) in [
            (a.accent, "accent"),
            (a.staccato, "staccato"),
            (a.tenuto, "tenuto"),
        ] {
            if on {
                articulations.push(name);
            }
        }
    }
    if lines.is_empty() && articulations.is_empty() && !marks.fermata {
        return;
    }
    x.open("notations");
    for line in lines {
        x.empty(line);
    }
    if !articulations.is_empty() {
        x.open("articulations");
        for name in articulations {
            x.empty(name);
        }
        x.close("articulations");
    }
    if marks.fermata {
        x.empty("fermata");
    }
    x.close("notations");
}

fn write_flow(x: &mut Xml, mark: FlowMark) {
    let sound = match mark {
        FlowMark::Segno => "segno=\"segno\"",
        FlowMark::Coda => "coda=\"coda\"",
        FlowMark::Fine => "fine=\"yes\"",
        FlowMark::ToCoda => "tocoda=\"coda\"",
        FlowMark::DaCapo | FlowMark::DaCapoAlFine | FlowMark::DaCapoAlCoda => "dacapo=\"yes\"",
        FlowMark::DalSegno | FlowMark::DalSegnoAlFine | FlowMark::DalSegnoAlCoda => {
            "dalsegno=\"segno\""
        }
    };
    x.open("direction placement=\"above\"");
    x.open("direction-type");
    match mark {
        FlowMark::Segno => x.empty("segno"),
        FlowMark::Coda => x.empty("coda"),
        _ => x.leaf("words", mark.label()),
    }
    x.close("direction-type");
    x.empty(&format!("sound {sound}"));
    x.close("direction");
}

/// Minimal indenting XML writer. Tag arguments may include attributes, which callers build only
/// from fixed text and numbers; element text is escaped here.
#[derive(Default)]
struct Xml {
    out: String,
    depth: usize,
}

impl Xml {
    fn line(&mut self, args: std::fmt::Arguments) {
        for _ in 0..self.depth {
            self.out.push_str("  ");
        }
        let _ = self.out.write_fmt(args);
        self.out.push('\n');
    }

    fn open(&mut self, tag: &str) {
        self.line(format_args!("<{tag}>"));
        self.depth += 1;
    }

    fn close(&mut self, name: &str) {
        self.depth -= 1;
        self.line(format_args!("</{name}>"));
    }

    fn empty(&mut self, tag: &str) {
        self.line(format_args!("<{tag}/>"));
    }

    fn app_instruction(&mut self, what: &str) {
        self.line(format_args!("<?{APP_TAG} {what}?>"));
    }

    fn leaf(&mut self, tag: &str, text: &str) {
        let name = tag.split(' ').next().unwrap_or(tag);
        let mut escaped = String::with_capacity(text.len());
        for c in text.chars() {
            match c {
                '&' => escaped.push_str("&amp;"),
                '<' => escaped.push_str("&lt;"),
                '>' => escaped.push_str("&gt;"),
                '\r' => escaped.push_str("&#13;"),
                '\t' | '\n' => escaped.push(c),
                // Other control characters and these two are not allowed in XML at all.
                c if c < ' ' || c == '\u{fffe}' || c == '\u{ffff}' => {}
                c => escaped.push(c),
            }
        }
        self.line(format_args!("<{tag}>{escaped}</{name}>"));
    }
}
