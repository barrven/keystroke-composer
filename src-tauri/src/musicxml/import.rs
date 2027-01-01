use std::collections::HashMap;
use std::ops::Range;

use roxmltree::{Document, Node, ParsingOptions};

use super::{
    AccidentalState, AppExtras, SavedLayout, MusicXmlImport, AFTER_JUMP_INSTRUCTION, APP_NAME, APP_TAG, BEAM_INSTRUCTIONS,
    AFTER_VOICES_INSTRUCTION, COMMENTS_FIELD, FERMATA_INSTRUCTION, HAIRPIN_END_INSTRUCTIONS,
    LINE_BREAK_INSTRUCTION, REPEAT_START_INSTRUCTION, SLUR_INSTRUCTION, SPACE_INSTRUCTION,
    STEM_INSTRUCTIONS, TEXT_INSTRUCTION, VOICE_INSTRUCTIONS,
};
use crate::bar_rests::bar_rest;
use crate::beaming::{match_beams, FileBeam};
use crate::editor::Cursor;
use crate::endings::EndingPasses;
use crate::jumps::FlowMark;
use crate::lyrics::{Lyric, MAX_VERSES};
use crate::texts::StaffText;
use crate::model::{
    Accidental, Articulations, BarlineType, BeamMode, ClefType, Duration, DurationBase, DynamicMarking,
    MidiPatch, NoteEvent, Score, Staff, StaffItem, StaffJoin, StemMode, Voice, TempoMark,
};
use crate::rehearsal;
use crate::signatures::last_time;
use crate::staff_groups;
use crate::tuplets::Tuplet;
use crate::voices::{self, advance, barline_kinds, shared_signs, BarPlace};

/// Internal time unit. Divides evenly by every `Duration` and by common tuplets.
const TICKS_PER_QUARTER: i64 = 20160;
/// Differences below this (a 128th note) cannot be written with the durations the AST has.
const MIN_GAP: i64 = TICKS_PER_QUARTER / 32;
/// Caps any single duration, so a corrupt file cannot expand into millions of rests.
const MAX_TICKS: i64 = 64 * TICKS_PER_QUARTER;

const DURATION_BASES: [DurationBase; 7] = [
    DurationBase::Whole,
    DurationBase::Half,
    DurationBase::Quarter,
    DurationBase::Eighth,
    DurationBase::Sixteenth,
    DurationBase::ThirtySecond,
    DurationBase::SixtyFourth,
];

/// Reads an uncompressed MusicXML document (UTF-8 or UTF-16).
pub fn import_musicxml(bytes: &[u8]) -> Result<MusicXmlImport, String> {
    read_document(&decode_text(bytes)?, false)
}

/// Reads what `foreign` made from another program's file. Unlike files from elsewhere, it uses this
/// app's instructions for beams, stems, hidden rests, line breaks and plain text.
pub(crate) fn import_converted(text: &str) -> Result<MusicXmlImport, String> {
    read_document(text, true)
}

fn read_document(text: &str, converted: bool) -> Result<MusicXmlImport, String> {
    let options = ParsingOptions {
        allow_dtd: true,
        ..ParsingOptions::default()
    };
    let doc = Document::parse_with_options(text, options)
        .map_err(|e| format!("Not a readable MusicXML file: {e}"))?;
    let root = doc.root_element();
    match root.tag_name().name() {
        "score-partwise" => {}
        "score-timewise" => {
            return Err(
                "This MusicXML file uses the rare \"timewise\" layout, which is not supported"
                    .to_string(),
            )
        }
        other => return Err(format!("Not a MusicXML score (found <{other}>)")),
    }

    // Our own processing instructions only mean something if we were the last to write the file.
    let own = root
        .descendants()
        .find(|n| n.has_tag_name("software"))
        .is_some_and(|n| text_of(n).starts_with(APP_NAME));

    let mut lost = Lost::default();
    let mut score = Score::new_starter();
    score.staves.clear();
    let layout = read_header(root, own, &mut score, &mut lost);

    let mut base_bpm = None;
    let mut part_ends = Vec::new();
    for (index, part) in children(root, "part").enumerate() {
        let info = part.attribute("id").and_then(|id| {
            root.descendants()
                .find(|n| n.has_tag_name("score-part") && n.attribute("id") == Some(id))
        });
        let mut reader = PartReader::new(own, index == 0, &mut lost, &mut base_bpm);
        reader.converted = converted;
        score.staves.extend(reader.read(part, info, index));
        part_ends.push((part.attribute("id"), voices::groups(&score.staves).len()));
    }
    join_part_groups(root, &part_ends, &mut score.staves, &mut lost);
    if score.staves.is_empty() {
        return Err("This MusicXML file has no parts in it".to_string());
    }
    if let Some(bpm) = base_bpm {
        score.tempo_map.base_bpm = bpm;
    }
    let marks = rehearsal::of(&score);
    rehearsal::set(&mut score, &mut Cursor::default(), &marks);
    voices::sync(&mut score, &mut Cursor::default());
    if let Some(layout) = layout.filter(|l| l.staves.len() == score.staves.len()) {
        score.metadata.heading_moves = layout.headings;
        for (staff, layout) in score.staves.iter_mut().zip(layout.staves) {
            let end = staff.items.len();
            staff.layout = layout.with_places(|index| (index < end).then_some(index));
        }
    }
    Ok(MusicXmlImport {
        score,
        unsupported: lost.phrases(),
    })
}

/// Braces and brackets around several parts. `part_ends` has the id of each part, and how many
/// staves there are up to its end.
fn join_part_groups(
    root: Node,
    part_ends: &[(Option<&str>, usize)],
    staves: &mut [Staff],
    lost: &mut Lost,
) {
    let Some(list) = child(root, "part-list") else { return };
    let mut open: Vec<(&str, usize, Option<StaffJoin>)> = Vec::new();
    let mut found: Vec<(Range<usize>, Option<StaffJoin>)> = Vec::new();
    let mut end = 0;
    for node in list.children().filter(Node::is_element) {
        if node.has_tag_name("score-part") {
            let id = node.attribute("id");
            end = part_ends.iter().find(|(part, _)| *part == id).map_or(end, |(_, end)| *end);
            continue;
        }
        let number = node.attribute("number").unwrap_or("1");
        if node.attribute("type") == Some("stop") {
            if let Some(i) = open.iter().rposition(|(n, ..)| *n == number) {
                let (_, start, style) = open.remove(i);
                found.push((start..end, style));
            }
            continue;
        }
        let value = |name| child(node, name).map(text_of).unwrap_or_default();
        let style = match value("group-symbol").trim() {
            "brace" => Some(StaffJoin::Brace),
            "bracket" | "line" | "square" if value("group-barline").trim() == "yes" => Some(StaffJoin::Bracket),
            "bracket" | "line" | "square" => Some(StaffJoin::Choir),
            _ => None,
        };
        open.push((number, end, style));
        if child(node, "group-name").is_some() {
            lost.add("names of staff groups");
        }
    }

    // One staff can only be in one group: a piano part keeps its brace, and otherwise the larger
    // group wins.
    let mut joins = staff_groups::joins(staves);
    found.sort_by_key(|(range, _)| std::cmp::Reverse(range.len()));
    for (range, style) in found.into_iter().filter(|(range, _)| range.len() > 1) {
        let inner = range.start + 1..range.end;
        let whole_group = staff_groups::groups(&joins).contains(&range);
        let is_free = joins[inner.clone()].iter().all(|j| *j == StaffJoin::Apart)
            && joins[range.start] == StaffJoin::Apart
            && joins.get(range.end).is_none_or(|j| *j == StaffJoin::Apart);
        match style {
            Some(style) if is_free || whole_group => joins[inner].fill(style),
            Some(_) => lost.add("staff groups within other groups"),
            None => lost.add("staff groups without a brace or bracket"),
        }
    }
    staff_groups::set_joins(staves, &joins);
}

fn decode_text(bytes: &[u8]) -> Result<String, String> {
    let utf16 = |unit: fn([u8; 2]) -> u16| {
        let units = bytes[2..].chunks_exact(2).map(|p| unit([p[0], p[1]]));
        char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .map_err(|_| "This MusicXML file has damaged UTF-16 text".to_string())
    };
    match bytes {
        [0xFF, 0xFE, ..] => utf16(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => utf16(u16::from_be_bytes),
        _ => {
            let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
            String::from_utf8(bytes.to_vec())
                .map_err(|_| "This MusicXML file is not UTF-8 or UTF-16 text".to_string())
        }
    }
}

/// Notation the AST cannot hold, counted by kind in the order first seen.
#[derive(Default)]
struct Lost {
    counts: Vec<(String, usize)>,
}

impl Lost {
    fn add(&mut self, what: impl Into<String>) {
        let what = what.into();
        match self.counts.iter_mut().find(|(w, _)| *w == what) {
            Some((_, n)) => *n += 1,
            None => self.counts.push((what, 1)),
        }
    }

    /// Records an element there is no specific handling for.
    fn add_element(&mut self, node: Node) {
        let name = node.tag_name().name();
        let known = match name {
            "ornaments" => "ornaments",
            "technical" => "fingerings and playing techniques",
            "arpeggiate" | "non-arpeggiate" => "arpeggios",
            "glissando" | "slide" => "glissandos and slides",
            "harmony" => "chord symbols",
            "figured-bass" => "figured bass",
            "notehead" | "notehead-text" => "special noteheads",
            "segno" | "coda" => "segno and coda signs",
            "pedal" => "pedal marks",
            "octave-shift" => "octave lines (8va)",
            "measure-style" => "slash notation and signs for repeated bars",
            "staff-details" => "staff line settings",
            "print" | "defaults" | "credit" => "page layout and formatting",
            _ => return self.add(format!("{} marks", name.replace('-', " "))),
        };
        self.add(known);
    }

    fn phrases(self) -> Vec<String> {
        self.counts
            .into_iter()
            .map(|(what, n)| match n {
                1 => what,
                _ if what == "page layout and formatting" => what,
                _ => format!("{what} ({n})"),
            })
            .collect()
    }
}

/// Returns what was moved by hand, which can only be put in place once the staves are there.
fn read_header(root: Node, own: bool, score: &mut Score, lost: &mut Lost) -> Option<SavedLayout> {
    let mut layout = None;
    let meta = &mut score.metadata;
    let work_title = child(root, "work").and_then(|w| child(w, "work-title"));
    let movement_title = child(root, "movement-title");
    let credit_title = || {
        children(root, "credit")
            .find(|c| children(*c, "credit-type").any(|t| text_of(t).trim() == "title"))
            .and_then(|c| child(c, "credit-words"))
    };
    meta.title = work_title
        .filter(|n| !text_of(*n).trim().is_empty())
        .or(movement_title)
        .or_else(credit_title)
        .map(|n| clean(n, own))
        .unwrap_or_default();
    if work_title.is_some() && movement_title.is_some() {
        lost.add("movement title");
    }

    if let Some(id) = child(root, "identification") {
        let mut has_composer = false;
        for creator in children(id, "creator") {
            let is_composer = creator.attribute("type").map_or(true, |t| t == "composer");
            let is_lyricist = matches!(creator.attribute("type"), Some("lyricist" | "poet"));
            if is_lyricist && meta.lyricist.is_empty() {
                meta.lyricist = clean(creator, own);
            } else if is_composer && !has_composer {
                meta.composer = clean(creator, own);
                has_composer = true;
            } else {
                lost.add("other credits (such as the arranger)");
            }
        }
        let rights: Vec<String> = children(id, "rights").map(|n| clean(n, own)).collect();
        meta.copyright = rights.join("\n");
        meta.comments = id
            .descendants()
            .find(|n| {
                n.has_tag_name("miscellaneous-field") && n.attribute("name") == Some(COMMENTS_FIELD)
            })
            .map(|n| clean(n, own))
            .unwrap_or_default();
        let extras = id
            .descendants()
            .find(|n| n.has_tag_name("miscellaneous-field") && n.attribute("name") == Some(APP_TAG))
            .and_then(|n| serde_json::from_str::<AppExtras>(&text_of(n)).ok());
        if let (true, Some(extras)) = (own, extras) {
            [
                meta.margin_top,
                meta.margin_left,
                meta.margin_right,
                meta.margin_bottom,
            ] = extras.margins;
            score.tempo_map.changes = extras.tempo_changes;
            layout = extras.layout;
        }
    }
    for node in root.children().filter(Node::is_element) {
        match node.tag_name().name() {
            "work" | "movement-title" | "identification" | "part" => {}
            "part-list" => {} // read with the parts
            "movement-number" => lost.add("movement number"),
            _ => lost.add_element(node),
        }
    }
    layout
}

/// Something placed at a point in a measure.
struct Event<'a> {
    onset: i64,
    staff: usize,
    kind: EventKind<'a>,
}

enum EventKind<'a> {
    /// Clef, key or time signature, dynamic, tempo or text.
    Item(StaffItem),
    LeftRepeat,
    Timed(Timed<'a>),
}

/// A rest (no `notes`), note or chord.
struct Timed<'a> {
    voice: &'a str,
    ticks: i64,
    /// A rest that isn't printed.
    space: bool,
    /// A rest that stands for the whole bar.
    whole_bar: bool,
    /// More than one when the written length had to be split into tied pieces.
    durations: Vec<Duration>,
    notes: Vec<RawNote>,
    slur_starts: Vec<&'a str>,
    slur_stops: Vec<&'a str>,
    lyrics: Vec<Lyric>,
    beam: FileBeam,
    fermata: bool,
}

struct RawNote {
    step: i32,
    alter: i8,
    accidental: Option<Accidental>,
    unpitched: bool,
    tie: bool,
    articulations: Articulations,
    duration: Duration,
    /// Manual beaming, known only for our own files.
    beam: BeamMode,
    stem: StemMode,
    /// Slurred to the next note, known only for our own files.
    slur: bool,
    grace: bool,
    cue: bool,
}

struct MeasureData<'a> {
    events: Vec<Event<'a>>,
    length: i64,
    /// `None` when our own file says the staff ends without a barline.
    closing: Option<BarlineType>,
    /// On the closing barline.
    fermata: bool,
}

/// Marks that work at the end of their bar, wherever other programs put them in it.
const BAR_END: i64 = i64::MAX;

struct PartReader<'a, 'l> {
    own: bool,
    /// See `import_converted`.
    converted: bool,
    first_part: bool,
    lost: &'l mut Lost,
    base_bpm: &'l mut Option<u16>,
    divisions: f64,
    staff_count: usize,
    transposition: Option<i8>,
    /// Open hairpins by number: true for crescendo.
    wedges: HashMap<&'a str, bool>,
    last_wedge_was_crescendo: bool,
    measures: Vec<MeasureData<'a>>,
    has_beams: bool,
    /// Our own files flag every slurred note, unless an early version wrote them.
    has_slur_flags: bool,
}

impl<'a, 'l> PartReader<'a, 'l> {
    fn new(
        own: bool,
        first_part: bool,
        lost: &'l mut Lost,
        base_bpm: &'l mut Option<u16>,
    ) -> Self {
        Self {
            own,
            converted: false,
            first_part,
            lost,
            base_bpm,
            divisions: 1.0,
            staff_count: 1,
            transposition: None,
            wedges: HashMap::new(),
            last_wedge_was_crescendo: true,
            measures: Vec::new(),
            has_beams: false,
            has_slur_flags: false,
        }
    }

    fn read(mut self, part: Node<'a, 'a>, info: Option<Node>, index: usize) -> Vec<Staff> {
        // Our own files say which voice everything belongs to, so each can be read by itself.
        let mut own_voices = VOICE_INSTRUCTIONS.map(|(voice, _)| (voice, Vec::new()));
        for measure in children(part, "measure") {
            if measure.attribute("implicit") == Some("yes") {
                self.lost.add("pickup-bar numbering");
            }
            let mut voice = None;
            let mut nodes: [Option<Vec<Node>>; 3] = [Some(Vec::new()), None, None];
            for node in measure.children() {
                let starts = |(_, name): &(Voice, &str)| self.own && is_instruction(node, name);
                if let Some(i) = VOICE_INSTRUCTIONS.iter().position(starts) {
                    voice = Some(i);
                    nodes[i + 1].get_or_insert_default();
                } else if self.own && is_instruction(node, AFTER_VOICES_INSTRUCTION) {
                    voice = None;
                } else if let Some(nodes) = &mut nodes[voice.map_or(0, |i| i + 1)] {
                    nodes.push(node);
                }
            }
            let [first, others @ ..] = nodes;
            self.read_measure(&first.unwrap_or_default());
            for ((_, measures), nodes) in own_voices.iter_mut().zip(others) {
                measures.extend(nodes);
            }
        }

        // One stream per staff, plus one for every further voice that has notes in it.
        let mut streams: Vec<(usize, Option<&str>)> = Vec::new();
        for staff in 0..self.staff_count {
            streams.push((staff, None));
            let primary = self.primary_voice(staff);
            for measure in &self.measures {
                let voices = voices_in(measure, staff);
                if voices.len() < 2 {
                    continue;
                }
                for voice in voices {
                    let has_notes = measure.events.iter().any(|e| {
                        e.staff == staff
                            && matches!(&e.kind, EventKind::Timed(t)
                                if t.voice == voice && !t.notes.is_empty())
                    });
                    if has_notes
                        && Some(voice) != primary
                        && !streams.contains(&(staff, Some(voice)))
                    {
                        streams.push((staff, Some(voice)));
                    }
                }
            }
        }
        let name = info
            .and_then(|i| child(i, "part-name"))
            .map(|n| clean(n, self.own))
            .unwrap_or_else(|| format!("Part {}", index + 1));
        let instrument = self.read_instrument(info, index);
        let transposition = self.transposition.unwrap_or(0);
        let new_staff = |name: String, voice: Voice, items: Vec<StaffItem>| Staff {
            name,
            instrument: instrument.clone(),
            transposition,
            voice,
            joined: StaffJoin::Apart,
            layout: Default::default(),
            items,
        };
        let mut staves = Vec::new();
        for staff in 0..self.staff_count {
            let mut name = name.clone();
            if staff > 0 {
                name.push_str(&format!(" (staff {})", staff + 1));
            }
            let mut extra = Vec::new();
            for &(_, voice) in streams.iter().filter(|s| s.0 == staff) {
                let items = self.build_stream(staff, voice, &[]);
                match voice {
                    None => {
                        let joined = if staff > 0 { StaffJoin::Brace } else { StaffJoin::Apart };
                        let staff = new_staff(name.clone(), Voice::Top, items);
                        staves.push(Staff { joined, ..staff });
                    }
                    Some(_) => extra.push(items),
                }
            }
            let own_staves = extra.split_off(extra.len().min(2));
            if extra.len() == 2 && average_step(&extra[0]) < average_step(&extra[1]) {
                extra.swap(0, 1);
            }
            let places = if extra.len() == 2 { vec![Voice::Middle] } else { Vec::new() };
            for (voice, items) in places.into_iter().chain([Voice::Bottom]).zip(extra) {
                staves.push(new_staff(name.clone(), voice, items));
            }
            for (i, items) in own_staves.into_iter().enumerate() {
                self.lost.add("more than three voices on one staff (the others now on their own staves)");
                staves.push(new_staff(format!("{name} (voice {})", i + 4), Voice::Top, items));
            }
        }
        for (voice, measures) in own_voices {
            if measures.is_empty() {
                continue;
            }
            let mut reader = PartReader::new(true, false, &mut *self.lost, &mut *self.base_bpm);
            reader.divisions = self.divisions;
            for nodes in &measures {
                reader.read_measure(nodes);
            }
            let items = reader.build_stream(0, None, &staves[0].items);
            staves.push(new_staff(name.clone(), voice, items));
        }
        staves
    }

    fn read_instrument(&mut self, info: Option<Node>, index: usize) -> MidiPatch {
        let mut patch = MidiPatch {
            // Channel 10 (index 9) is reserved for percussion.
            channel: [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15][index % 15],
            ..MidiPatch::default()
        };
        let Some(info) = info else { return patch };
        if children(info, "score-instrument").count() > 1 {
            self.lost.add("parts with several instruments");
        }
        let Some(midi) = child(info, "midi-instrument") else {
            return patch;
        };
        let value = |name| child(midi, name).and_then(number);
        if let Some(v) = value("midi-channel") {
            patch.channel = (v - 1.0).clamp(0.0, 255.0) as u8;
        }
        if let Some(v) = value("midi-bank") {
            patch.bank = (v - 1.0).clamp(0.0, 65535.0) as u16;
        }
        if let Some(v) = value("midi-program") {
            patch.program = (v - 1.0).clamp(0.0, 255.0) as u8;
        }
        if let Some(v) = value("volume") {
            patch.volume = (v * 1.27).round().clamp(0.0, 255.0) as u8;
        }
        if let Some(v) = value("pan") {
            patch.pan = (v * 64.0 / 90.0 + 64.0).round().clamp(0.0, 255.0) as u8;
        }
        patch
    }

    // ---- Reading measures ------------------------------------------------------------------

    fn read_measure(&mut self, nodes: &[Node<'a, 'a>]) {
        let has = |what| self.own && nodes.iter().any(|n| is_instruction(*n, what));
        if has("pad") {
            return;
        }
        let open = has("open");
        let first = self.measures.is_empty();
        let mut data = MeasureData {
            events: Vec::new(),
            length: 0,
            closing: (!open).then_some(BarlineType::Single),
            fermata: false,
        };
        let mut position = 0i64;
        // A start-repeat that came before the opening clef and key, to be placed after them.
        let mut held_repeat = false;
        let mut skip_filler = false;

        for &node in nodes {
            if self.own && is_instruction(node, "filler") {
                skip_filler = true;
            }
            if self.own && is_instruction(node, REPEAT_START_INSTRUCTION) {
                self.push_left_repeat(&mut data);
            }
            let marks = [
                (FERMATA_INSTRUCTION, StaffItem::Fermata),
                (LINE_BREAK_INSTRUCTION, StaffItem::LineBreak),
            ];
            for (_, mark) in marks.into_iter().filter(|(name, _)| {
                (self.own || self.converted) && is_instruction(node, name)
            }) {
                data.events.push(Event {
                    onset: position,
                    staff: 0,
                    kind: EventKind::Item(mark),
                });
            }
            if !node.is_element() {
                continue;
            }
            let name = node.tag_name().name();
            if held_repeat && name != "attributes" && name != "print" {
                held_repeat = false;
                self.push_left_repeat(&mut data);
            }
            match name {
                "note" if std::mem::take(&mut skip_filler) => {}
                "note" => self.read_note(node, &mut data, &mut position),
                "backup" => position = (position - self.ticks(node)).max(0),
                "forward" => position += self.ticks(node),
                "attributes" => self.read_attributes(node, position, &mut data),
                "direction" => self.read_direction(node, position, &mut data),
                "barline" => {
                    let ending = self.read_ending(node);
                    let opens_repeat = self.read_barline(node, &mut data);
                    for (name, mark) in [("segno", FlowMark::Segno), ("coda", FlowMark::Coda)] {
                        if child(node, name).is_some() {
                            self.push_flow(mark, position, 0, &mut data);
                        }
                    }
                    if opens_repeat {
                        if first && !self.own && data.events.is_empty() {
                            held_repeat = true;
                        } else {
                            self.push_left_repeat(&mut data);
                        }
                    }
                    if let Some(passes) = ending {
                        data.events.push(Event {
                            onset: position,
                            staff: usize::MAX,
                            kind: EventKind::Item(StaffItem::Ending(passes)),
                        });
                    }
                }
                "sound" => {
                    if let Some(mark) = flow_of_sound(node, "") {
                        self.push_flow(mark, position, 0, &mut data);
                    }
                    self.read_sound(node, position, 0, true, &mut data);
                }
                "listening" | "bookmark" | "link" | "grouping" => {}
                // Says the same as the instruction next to it
                "print" if self.own => {}
                _ => self.lost.add_element(node),
            }
            data.length = data.length.max(position);
        }
        if held_repeat {
            self.push_left_repeat(&mut data);
        }
        self.measures.push(data);
    }

    /// Whether we put this instruction directly inside `node`.
    fn has_instruction(&self, node: Node, what: &str) -> bool {
        (self.own || self.converted) && node.children().any(|n| is_instruction(n, what))
    }

    fn push_left_repeat(&self, data: &mut MeasureData<'a>) {
        // Every staff of the part gets it, like the barlines themselves.
        data.events.push(Event {
            onset: 0,
            staff: usize::MAX,
            kind: EventKind::LeftRepeat,
        });
    }

    fn push_flow(&self, mark: FlowMark, onset: i64, staff: usize, data: &mut MeasureData<'a>) {
        let onset = if self.own || mark.is_target() { onset } else { BAR_END };
        let kind = EventKind::Item(StaffItem::Flow(mark));
        data.events.push(Event { onset, staff, kind });
    }

    fn ticks(&self, node: Node) -> i64 {
        let duration = child(node, "duration").and_then(number).unwrap_or(0.0);
        let ticks = duration / self.divisions * TICKS_PER_QUARTER as f64;
        (ticks.round() as i64).clamp(0, MAX_TICKS)
    }

    fn staff_of(&mut self, node: Node) -> usize {
        let staff = child(node, "staff")
            .and_then(number)
            .map_or(0, |n| (n as usize).clamp(1, 16) - 1);
        self.staff_count = self.staff_count.max(staff + 1);
        staff
    }

    fn read_attributes(&mut self, node: Node<'a, 'a>, onset: i64, data: &mut MeasureData<'a>) {
        if let Some(d) = child(node, "divisions").and_then(number).filter(|d| *d > 0.0) {
            self.divisions = d;
        }
        if let Some(n) = child(node, "staves").and_then(number) {
            self.staff_count = self.staff_count.max((n as usize).clamp(1, 16));
        }
        // `number` picks one staff; without it, keys and times apply to all of them.
        let staff_number = |n: Node| {
            n.attribute("number")
                .and_then(|v| v.trim().parse::<usize>().ok())
                .map(|v| v.clamp(1, 16) - 1)
        };
        let mut push = |staff: usize, item: StaffItem| {
            data.events.push(Event {
                onset,
                staff,
                kind: EventKind::Item(item),
            });
        };
        for clef in children(node, "clef") {
            let staff = staff_number(clef).unwrap_or(0);
            self.staff_count = self.staff_count.max(staff + 1);
            push(staff, StaffItem::Clef(self.read_clef(clef)));
        }
        for key in children(node, "key") {
            let staff = staff_number(key).unwrap_or(usize::MAX);
            match child(key, "fifths").and_then(number) {
                Some(fifths) => {
                    let fifths = fifths.clamp(-7.0, 7.0) as i8;
                    push(staff, StaffItem::KeySignature(fifths));
                    let mode = child(key, "mode").map(text_of).unwrap_or_default();
                    if !matches!(mode.trim(), "" | "none" | "major") {
                        self.lost.add("minor or modal key names");
                    }
                }
                None => self.lost.add("custom key signatures"),
            }
        }
        for time in children(node, "time") {
            let staff = staff_number(time).unwrap_or(usize::MAX);
            // Additive meters such as 3+2/8 keep their total.
            let beats: Option<u32> = child(time, "beats").and_then(|n| {
                text_of(n)
                    .split('+')
                    .map(|b| b.trim().parse::<u32>().ok().filter(|b| *b <= 255))
                    .sum()
            });
            let beat_type = child(time, "beat-type").and_then(number);
            match (beats, beat_type) {
                (Some(beats @ 1..=255), Some(beat_type)) if (1.0..=255.0).contains(&beat_type) => {
                    push(
                        staff,
                        StaffItem::TimeSignature {
                            numerator: beats as u8,
                            denominator: beat_type as u8,
                        },
                    );
                    if child(time, "beats").is_some_and(|b| text_of(b).contains('+'))
                        || children(time, "beats").count() > 1
                    {
                        self.lost.add("compound time signatures");
                    } else if time.attribute("symbol").is_some_and(|s| s != "normal") {
                        self.lost.add("common-time and cut-time symbols");
                    }
                }
                _ => self.lost.add("free time signatures"),
            }
        }
        if let Some(transpose) = child(node, "transpose") {
            let part = |name| child(transpose, name).and_then(number).unwrap_or(0.0);
            let semitones = part("chromatic") + 12.0 * part("octave-change");
            let semitones = semitones.clamp(-128.0, 127.0) as i8;
            match self.transposition {
                Some(current) if current != semitones => {
                    self.lost.add("transposition changes")
                }
                _ => self.transposition = Some(semitones),
            }
        }
        for other in node.children().filter(Node::is_element) {
            match other.tag_name().name() {
                "staff-details"
                    if other.children().filter(Node::is_element).all(|n| {
                        n.has_tag_name("staff-lines") && text_of(n).trim() == "5"
                    }) => {}
                // The bars of these rests are all there, and drawn together without being told.
                "measure-style"
                    if other.children().filter(Node::is_element).all(|n| n.has_tag_name("multiple-rest")) => {}
                "divisions" | "staves" | "clef" | "key" | "time" | "transpose" | "instruments"
                | "part-symbol" | "footnote" | "level" => {}
                _ => self.lost.add_element(other),
            }
        }
    }

    fn read_clef(&mut self, node: Node) -> ClefType {
        let sign = child(node, "sign").map(text_of).unwrap_or_default();
        let line = child(node, "line").and_then(number).map(|n| n as i32);
        let (clef, exact) = match (sign.trim(), line) {
            ("G", None | Some(2)) => (ClefType::Treble, true),
            ("F", None | Some(4)) => (ClefType::Bass, true),
            ("C", None | Some(3)) => (ClefType::Alto, true),
            ("C", Some(4)) => (ClefType::Tenor, true),
            ("percussion", _) => (ClefType::Percussion, true),
            ("F", _) => (ClefType::Bass, false),
            ("C", _) => (ClefType::Alto, false),
            _ => (ClefType::Treble, false),
        };
        let shifted = child(node, "clef-octave-change")
            .and_then(number)
            .is_some_and(|n| n != 0.0);
        if !exact || shifted {
            self.lost.add("clefs the app does not have (nearest one used)");
        }
        clef
    }

    /// The ending that starts at a barline. Where it stops follows from the repeat signs.
    fn read_ending(&mut self, barline: Node) -> Option<EndingPasses> {
        let start = children(barline, "ending").find(|e| e.attribute("type") == Some("start"))?;
        let numbers = start.attribute("number").unwrap_or_default();
        let numbers = numbers.split([',', ' ']).filter_map(|n| n.trim().parse().ok());
        let passes = EndingPasses {
            after_jump: self.has_instruction(barline, AFTER_JUMP_INSTRUCTION),
            ..EndingPasses::from_numbers(numbers)
        };
        if passes.is_empty() && !self.own {
            self.lost.add("endings without a number from 1 to 8");
            return None;
        }
        Some(passes)
    }

    /// Reads a barline, returning whether it opens a repeat.
    fn read_barline(&mut self, node: Node, data: &mut MeasureData) -> bool {
        let style = child(node, "bar-style").map(text_of).unwrap_or_default();
        let repeat = child(node, "repeat").and_then(|r| r.attribute("direction"));
        for other in node.children().filter(Node::is_element) {
            match other.tag_name().name() {
                "bar-style" | "footnote" | "level" => {}
                "repeat" => {
                    if other.attribute("times").is_some_and(|t| t.trim() != "2") {
                        self.lost.add("repeat counts");
                    }
                }
                "ending" => {} // see `read_ending`
                "fermata" if node.attribute("location").unwrap_or("right") == "right" => data.fermata = true,
                "segno" | "coda" => {} // see `read_measure`
                _ => self.lost.add_element(other),
            }
        }
        if repeat == Some("forward") {
            return true;
        }
        let kind = match (repeat, style.trim()) {
            (Some("backward"), _) => BarlineType::RepeatEnd,
            (_, "light-light") => BarlineType::Double,
            (_, "light-heavy") => BarlineType::Final,
            (_, "" | "regular") => BarlineType::Single,
            _ => {
                self.lost.add("special barline styles");
                BarlineType::Single
            }
        };
        match node.attribute("location").unwrap_or("right") {
            "right" => {
                if data.closing.is_some() {
                    data.closing = Some(kind);
                }
            }
            _ if kind != BarlineType::Single => self.lost.add("barlines inside a bar"),
            _ => {}
        }
        false
    }

    fn read_direction(&mut self, node: Node<'a, 'a>, onset: i64, data: &mut MeasureData<'a>) {
        let staff = self.staff_of(node);
        let mut has_tempo = false;
        let sound = child(node, "sound");
        let words: Vec<&str> = node
            .descendants()
            .filter(|n| n.has_tag_name("words"))
            .filter_map(|n| n.text())
            .collect();
        let words = words.join(" ");
        // Words next to a metronome mark describe the tempo.
        let metronome = node.descendants().find(|n| n.has_tag_name("metronome")).and_then(metronome_bpm);
        let written = FlowMark::from_words(&words)
            .filter(|m| if self.own { m.label() == words && metronome.is_none() } else { true })
            .filter(|_| !self.has_instruction(node, TEXT_INSTRUCTION));
        let of_tempo = metronome.is_some() && written.is_none();
        let signs = ["segno", "coda"].map(|name| node.descendants().any(|n| n.has_tag_name(name)));
        let flow = sound.and_then(|s| flow_of_sound(s, &words)).or(written).or(match signs {
            [true, _] => Some(FlowMark::Segno),
            [_, true] => Some(FlowMark::Coda),
            _ => None,
        });
        if let Some(mark) = flow {
            self.push_flow(mark, onset, staff, data);
        }
        for part in children(node, "direction-type").flat_map(|t| t.children()) {
            if !part.is_element() {
                continue;
            }
            let item = match part.tag_name().name() {
                "words" if written.is_some() || of_tempo => None,
                "segno" | "coda" => None,
                "words" => text_item(part, self.own, is_below(node, part)),
                "rehearsal" if onset == 0 => {
                    let label = text_of(part).split_whitespace().collect::<Vec<_>>().join(" ");
                    if !label.is_empty() {
                        // Before any grace notes, but after a repeat sign
                        let repeat = data.events.iter().rposition(|e| matches!(e.kind, EventKind::LeftRepeat));
                        let kind = EventKind::Item(StaffItem::Rehearsal(label));
                        data.events.insert(repeat.map_or(0, |i| i + 1), Event { onset, staff, kind });
                    }
                    None
                }
                "rehearsal" => {
                    self.lost.add("rehearsal marks inside a bar (kept as text)");
                    text_item(part, self.own, is_below(node, part))
                }
                "dynamics" => {
                    self.read_dynamics(part, onset, staff, data);
                    None
                }
                "wedge" => {
                    let known = HAIRPIN_END_INSTRUCTIONS
                        .iter()
                        .find(|(_, name)| self.has_instruction(node, name));
                    match known {
                        Some((end, _)) => Some(StaffItem::Dynamic(*end)),
                        None => self.read_wedge(part),
                    }
                }
                "metronome" => {
                    let bpm = metronome_bpm(part);
                    match bpm {
                        Some(bpm) => {
                            has_tempo = true;
                            self.note_base_tempo(bpm, onset);
                        }
                        None => self.lost.add("tempo relationships"),
                    }
                    let words = match (of_tempo, self.own) {
                        (false, _) => "",
                        (true, true) => words.as_str(),
                        // Often written as "Andante (♩ = 76)", with the signs around it in the words
                        (true, false) => words.trim_matches(|c: char| c.is_whitespace() || "()[]".contains(c)),
                    };
                    bpm.map(|bpm| StaffItem::Tempo(TempoMark { bpm, words: words.to_string() }))
                }
                _ => {
                    // Lines report once, not for both their start and stop.
                    if part.attribute("type") != Some("stop") {
                        self.lost.add_element(part);
                    }
                    None
                }
            };
            if let Some(item) = item {
                data.events.push(Event {
                    onset,
                    staff,
                    kind: EventKind::Item(item),
                });
            }
        }
        if let Some(sound) = sound {
            self.read_sound(sound, onset, staff, !has_tempo, data);
        }
    }

    fn read_sound(
        &mut self,
        node: Node,
        onset: i64,
        staff: usize,
        use_tempo: bool,
        data: &mut MeasureData<'a>,
    ) {
        let tempo = node.attribute("tempo").and_then(|t| t.trim().parse().ok());
        if let (true, Some(bpm)) = (use_tempo, tempo.and_then(to_bpm)) {
            // An opening tempo with no printed mark is the score's base tempo.
            if !self.note_base_tempo(bpm, onset) {
                data.events.push(Event {
                    onset,
                    staff,
                    kind: EventKind::Item(StaffItem::tempo(bpm)),
                });
            }
        }
    }

    /// Takes the first tempo at the very start of the score as its base tempo.
    fn note_base_tempo(&mut self, bpm: u16, onset: i64) -> bool {
        let opening =
            self.first_part && self.measures.is_empty() && onset == 0 && self.base_bpm.is_none();
        if opening {
            *self.base_bpm = Some(bpm);
        }
        opening
    }

    fn read_dynamics(
        &mut self,
        node: Node,
        onset: i64,
        staff: usize,
        data: &mut MeasureData<'a>,
    ) {
        for mark in node.children().filter(Node::is_element) {
            let mark = match mark.tag_name().name() {
                "ppp" => DynamicMarking::Ppp,
                "pp" => DynamicMarking::Pp,
                "p" => DynamicMarking::P,
                "mp" => DynamicMarking::Mp,
                "mf" => DynamicMarking::Mf,
                "f" => DynamicMarking::F,
                "ff" => DynamicMarking::Ff,
                "fff" => DynamicMarking::Fff,
                _ => {
                    self.lost.add("special dynamics (sfz, fp)");
                    continue;
                }
            };
            data.events.push(Event {
                onset,
                staff,
                kind: EventKind::Item(StaffItem::Dynamic(mark)),
            });
        }
    }

    fn read_wedge(&mut self, node: Node<'a, 'a>) -> Option<StaffItem> {
        let number = node.attribute("number").unwrap_or("1");
        let mark = match node.attribute("type")? {
            "crescendo" => {
                self.wedges.insert(number, true);
                DynamicMarking::CrescendoStart
            }
            "diminuendo" => {
                self.wedges.insert(number, false);
                DynamicMarking::DiminuendoStart
            }
            "stop" => {
                let crescendo = self
                    .wedges
                    .remove(number)
                    .unwrap_or(self.last_wedge_was_crescendo);
                self.last_wedge_was_crescendo = crescendo;
                if crescendo {
                    DynamicMarking::CrescendoEnd
                } else {
                    DynamicMarking::DiminuendoEnd
                }
            }
            _ => return None,
        };
        Some(StaffItem::Dynamic(mark))
    }

    fn read_note(&mut self, node: Node<'a, 'a>, data: &mut MeasureData<'a>, position: &mut i64) {
        let grace = child(node, "grace");
        if grace.is_some_and(|g| g.attribute("slash") == Some("yes")) {
            self.lost.add("slashes through grace notes");
        }
        let grace = grace.is_some();
        let cue = child(node, "cue").is_some();
        if node.attribute("print-object") == Some("no") && child(node, "rest").is_none() {
            self.lost.add("hidden notes (now visible)");
        }
        let ticks = if grace { 0 } else { self.ticks(node) };
        let is_chord_tone = child(node, "chord").is_some();
        let mut durations = self.read_durations(node, ticks);
        if grace {
            durations.truncate(1);
        }

        let mut starts = Vec::new();
        let mut stops = Vec::new();
        let mut articulations = Articulations::default();
        let mut fermata = false;
        let mut tie = children(node, "tie").any(|t| t.attribute("type") == Some("start"));
        let staff = if is_chord_tone { 0 } else { self.staff_of(node) };
        for mark in children(node, "notations").flat_map(|n| n.children()) {
            if !mark.is_element() {
                continue;
            }
            match mark.tag_name().name() {
                "tied" => match mark.attribute("type") {
                    Some("start") => tie = true,
                    Some("let-ring") => self.lost.add("let-ring ties"),
                    _ => {}
                },
                "slur" => {
                    let number = mark.attribute("number").unwrap_or("1");
                    match mark.attribute("type") {
                        Some("start") => starts.push(number),
                        Some("stop") => stops.push(number),
                        _ => {}
                    }
                }
                "tuplet" | "footnote" | "level" => {}
                "fermata" => fermata = true,
                "articulations" => self.read_articulations(mark, &mut articulations),
                "dynamics" => self.read_dynamics(mark, *position, staff, data),
                "glissando" | "slide" if mark.attribute("type") == Some("stop") => {}
                _ => self.lost.add_element(mark),
            }
        }
        for other in node.children().filter(Node::is_element) {
            match other.tag_name().name() {
                "chord" | "grace" | "pitch" | "unpitched" | "rest" | "duration" | "tie" | "cue"
                | "instrument" | "footnote" | "level" | "voice" | "type" | "dot"
                | "accidental" | "time-modification" | "stem" | "staff" | "beam" | "notations"
                | "lyric" | "play" | "listen" => {}
                "notehead" if text_of(other).trim() == "normal" => {}
                _ => self.lost.add_element(other),
            }
        }

        let beam = match child(node, "beam").map(text_of).as_deref().map(str::trim) {
            None => FileBeam::None,
            Some("continue" | "end") => FileBeam::Continues,
            Some(_) => FileBeam::Starts,
        };
        self.has_beams |= beam != FileBeam::None;

        let mut notes = Vec::new();
        if child(node, "rest").is_none() {
            if let Some(note) = self.read_pitch(node, tie, articulations, durations[0]) {
                notes.push(RawNote { grace, cue, ..note });
            }
        }

        let mut lyrics = self.read_lyrics(node);
        if is_chord_tone {
            let previous = data.events.iter_mut().rev().find_map(|e| match &mut e.kind {
                EventKind::Timed(t) => Some(t),
                _ => None,
            });
            if let Some(timed) = previous {
                timed.notes.append(&mut notes);
                timed.fermata |= fermata;
                timed.slur_starts.append(&mut starts);
                timed.slur_stops.append(&mut stops);
                if timed.lyrics.is_empty() {
                    timed.lyrics.append(&mut lyrics);
                }
                return;
            }
        }
        data.events.push(Event {
            onset: *position,
            staff,
            kind: EventKind::Timed(Timed {
                voice: child(node, "voice").and_then(|v| v.text()).unwrap_or("1"),
                ticks,
                durations,
                notes,
                slur_starts: starts,
                slur_stops: stops,
                lyrics,
                beam,
                fermata,
                space: self.has_instruction(node, SPACE_INSTRUCTION),
                whole_bar: is_bar_rest(node),
            }),
        });
        *position += ticks;
    }

    fn read_lyrics(&mut self, node: Node) -> Vec<Lyric> {
        let mut lyrics: Vec<Lyric> = Vec::new();
        for lyric in children(node, "lyric") {
            // Several texts are syllables of different words sung on one note.
            let text: Vec<String> = children(lyric, "text").map(|t| clean(t, self.own)).collect();
            let text = text.join(" ");
            if text.is_empty() {
                continue; // only the line after a held word
            }
            if child(node, "rest").is_some() {
                self.lost.add("lyrics on rests");
                continue;
            }
            // Usually a plain number, but names such as "part1verse2" are allowed.
            let number = lyric.attribute("number").unwrap_or_default();
            let digits = number.rsplit(|c: char| !c.is_ascii_digit()).next().unwrap_or_default();
            let wanted = digits.parse::<usize>().unwrap_or(1).max(1) - 1;
            let taken = |verse: usize| lyrics.iter().any(|l| usize::from(l.verse) == verse);
            let Some(verse) = (wanted..MAX_VERSES).find(|&verse| !taken(verse)) else {
                self.lost.add("lyrics past the 32nd verse");
                continue;
            };
            let syllabic = children(lyric, "syllabic").last().map(text_of).unwrap_or_default();
            lyrics.push(Lyric {
                verse: verse as u8,
                text,
                hyphen: matches!(syllabic.trim(), "begin" | "middle"),
            });
        }
        lyrics.sort_by_key(|l| l.verse);
        lyrics
    }

    /// Written length of a note or rest. Never empty.
    fn read_durations(&mut self, node: Node, ticks: i64) -> Vec<Duration> {
        let whole_bar = is_bar_rest(node);
        let kind = child(node, "type").map(text_of).unwrap_or_default();
        let base = match kind.trim() {
            "whole" => Some(DurationBase::Whole),
            "half" => Some(DurationBase::Half),
            "quarter" => Some(DurationBase::Quarter),
            "eighth" => Some(DurationBase::Eighth),
            "16th" => Some(DurationBase::Sixteenth),
            "32nd" => Some(DurationBase::ThirtySecond),
            "64th" => Some(DurationBase::SixtyFourth),
            _ => None,
        };
        let dots = children(node, "dot").count();
        let ratio = child(node, "time-modification").map(|m| {
            let part = |name| child(m, name).and_then(number).unwrap_or(1.0) as i64;
            (part("actual-notes"), part("normal-notes"))
        });
        let tuplet = match ratio {
            Some((actual, normal)) if actual != normal => {
                let known = known_tuplet(actual, normal);
                if known.is_none() {
                    self.lost.add("unusual tuplets (now plain notes)");
                }
                known
            }
            _ => None,
        };
        if let (Some(base), true, false) = (base, dots <= 2, whole_bar) {
            return vec![Duration {
                base,
                dots: dots as u8,
                tuplet,
                fills_bar: None,
                bars: 1,
            }];
        }

        let pieces = decompose(ticks);
        match kind.trim() {
            "128th" | "256th" | "512th" | "1024th" => {
                self.lost.add("notes shorter than a 64th (lengthened)")
            }
            "breve" | "long" | "maxima" => self.lost.add("notes longer than a whole (now tied)"),
            _ if dots > 2 => self.lost.add("triple dots (now tied)"),
            _ => {}
        }
        if pieces.is_empty() {
            return vec![Duration {
                base: DurationBase::SixtyFourth,
                dots: 0,
                tuplet: None,
                fills_bar: None,
                bars: 1,
            }];
        }
        pieces
    }

    fn read_pitch(
        &mut self,
        node: Node,
        tie: bool,
        articulations: Articulations,
        duration: Duration,
    ) -> Option<RawNote> {
        let (holder, prefix) = match child(node, "pitch") {
            Some(pitch) => (pitch, ""),
            None => (child(node, "unpitched")?, "display-"),
        };
        let unpitched = !prefix.is_empty();
        let part = |name: &str| {
            holder
                .children()
                .find(|n| n.tag_name().name().strip_prefix(prefix) == Some(name))
        };
        let letter = part("step").map(text_of).unwrap_or_default();
        // Unpitched notes may leave out their position, which means the middle line.
        let index = "CDEFGAB".find(letter.trim()).filter(|_| !letter.trim().is_empty());
        let octave = part("octave").and_then(number).unwrap_or(4.0).clamp(0.0, 9.0) as i32;
        let step = octave * 7 + index.unwrap_or(6) as i32;

        let alter = part("alter").and_then(number).unwrap_or(0.0);
        if alter.fract() != 0.0 || alter.abs() > 2.0 {
            self.lost.add("microtones");
        }
        let printed = child(node, "accidental");
        let accidental = printed.and_then(|n| match text_of(n).trim() {
            "sharp" | "natural-sharp" => Some(Accidental::Sharp),
            "flat" | "natural-flat" => Some(Accidental::Flat),
            "natural" => Some(Accidental::Natural),
            "double-sharp" | "sharp-sharp" => Some(Accidental::DoubleSharp),
            "flat-flat" => Some(Accidental::DoubleFlat),
            _ => None,
        });
        if printed.is_some_and(|n| {
            accidental.is_none()
                || n.attribute("parentheses") == Some("yes")
                || n.attribute("bracket") == Some("yes")
        }) {
            self.lost.add("special accidentals");
        }
        let beam = BEAM_INSTRUCTIONS
            .iter()
            .find(|(_, name)| self.has_instruction(node, name))
            .map_or(BeamMode::Auto, |(mode, _)| *mode);
        let stem = STEM_INSTRUCTIONS
            .iter()
            .find(|(_, name)| self.has_instruction(node, name))
            .map_or(StemMode::Auto, |(mode, _)| *mode);
        let slur = self.has_instruction(node, SLUR_INSTRUCTION);
        self.has_slur_flags |= slur;
        Some(RawNote {
            beam,
            stem,
            slur,
            grace: false,
            cue: false,
            step,
            alter: alter.round().clamp(-2.0, 2.0) as i8,
            accidental,
            unpitched,
            tie,
            articulations,
            duration,
        })
    }

    fn read_articulations(&mut self, node: Node, out: &mut Articulations) {
        for mark in node.children().filter(Node::is_element) {
            match mark.tag_name().name() {
                "accent" => out.accent = true,
                "staccato" => out.staccato = true,
                "tenuto" => out.tenuto = true,
                "detached-legato" => {
                    out.staccato = true;
                    out.tenuto = true;
                }
                "breath-mark" | "caesura" => self.lost.add("breath marks"),
                _ => self.lost.add("other articulations (marcato, staccatissimo)"),
            }
        }
    }

    // ---- Building staves -------------------------------------------------------------------

    fn primary_voice(&self, staff: usize) -> Option<&'a str> {
        self.measures
            .iter()
            .find_map(|m| voices_in(m, staff).first().copied())
    }

    /// Flattens one voice of one staff into a linear stream. `voice` is `None` for the staff's
    /// main stream, which also carries the staff's dynamics, tempo and text. The clefs and
    /// signatures in `first`, another voice of the staff, are put in at the same places.
    fn build_stream(
        &mut self,
        staff: usize,
        voice: Option<&str>,
        first: &[StaffItem],
    ) -> Vec<StaffItem> {
        let mut signs = SharedSigns::new(first);
        let mut beams: Vec<(usize, FileBeam)> = Vec::new();
        let main = voice.is_none();
        let primary = self.primary_voice(staff);
        let mut items: Vec<StaffItem> = Vec::new();
        let mut slurs = Slurs::default();
        let mut state = AccidentalState::default();
        let mut clef = ClefType::Treble;

        for measure in &self.measures {
            state.start_bar();
            let voices = voices_in(measure, staff);
            // A bar with a single voice belongs to the main stream whatever its number.
            let wanted = match (voice, voices.as_slice()) {
                (None, [only]) => Some(*only),
                (None, _) => primary,
                (Some(_), [_]) => None,
                (Some(v), _) => Some(v),
            };
            let mut events: Vec<&Event> = measure
                .events
                .iter()
                .filter(|e| match &e.kind {
                    EventKind::Timed(t) => e.staff == staff && Some(t.voice) == wanted,
                    EventKind::LeftRepeat => true,
                    EventKind::Item(item) => {
                        (e.staff == staff || e.staff == usize::MAX)
                            && (main
                                || matches!(
                                    item,
                                    StaffItem::Clef(_)
                                        | StaffItem::KeySignature(_)
                                        | StaffItem::TimeSignature { .. }
                                        | StaffItem::Ending(_)
                                ))
                    }
                })
                .collect();
            // Signs at a given moment come before the note that starts there. The sort is stable,
            // so everything else keeps its order in the file. Our own files are in order already,
            // and there a sign may stand between a grace note and the note after it.
            if !self.own {
                events.sort_by_key(|e| (e.onset, matches!(e.kind, EventKind::Timed(_))));
            }

            let mut position = 0;
            for event in events {
                let turns_repeat = matches!(event.kind, EventKind::LeftRepeat)
                    && items.last() == Some(&StaffItem::Barline(BarlineType::Single));
                let is_fermata = matches!(event.kind, EventKind::Item(StaffItem::Fermata));
                if !turns_repeat && !is_fermata {
                    signs.put_in(&mut items, &mut clef, &mut state.fifths);
                }
                match &event.kind {
                    EventKind::Item(item) => {
                        if event.onset == BAR_END {
                            push_rests(&mut items, measure.length - position);
                            position = position.max(measure.length);
                        }
                        match item {
                            StaffItem::Clef(c) => clef = *c,
                            StaffItem::KeySignature(k) => state.fifths = *k,
                            _ => {}
                        }
                        items.push(item.clone());
                    }
                    EventKind::LeftRepeat => match items.last_mut() {
                        Some(last @ StaffItem::Barline(BarlineType::Single)) => {
                            *last = StaffItem::Barline(BarlineType::RepeatStart)
                        }
                        _ => items.push(StaffItem::Barline(BarlineType::RepeatStart)),
                    },
                    EventKind::Timed(timed) => {
                        push_rests(&mut items, event.onset - position);
                        position = position.max(event.onset) + timed.ticks;
                        let first = items.len();
                        let bar_rest = bar_rest(last_time(&items).unwrap_or((4, 4)));
                        if timed.whole_bar && (length_of(bar_rest) - timed.ticks).abs() < 2 {
                            let rest = if timed.space { StaffItem::Space } else { StaffItem::Rest };
                            items.push(rest(bar_rest));
                            state.finish_event(false);
                        } else {
                            // A bar of another length, such as a pickup, is spelled out.
                            if timed.whole_bar {
                                self.lost.add("rests for whole bars of unusual length (now ordinary rests)");
                            }
                            push_timed(&mut items, timed, clef, &mut state);
                        }
                        if !timed.notes.is_empty() {
                            slurs.note(first, timed);
                            if timed.durations.len() == 1 {
                                beams.push((first, timed.beam));
                            }
                        }
                        if timed.fermata {
                            items.push(StaffItem::Fermata);
                        }
                    }
                }
            }
            push_rests(&mut items, measure.length - position);
            if let Some(closing) = measure.closing {
                signs.put_in(&mut items, &mut clef, &mut state.fifths);
                items.push(StaffItem::Barline(signs.barline().unwrap_or(closing)));
                if measure.fermata && main {
                    items.push(StaffItem::Fermata);
                }
            }
        }
        signs.put_in(&mut items, &mut clef, &mut state.fifths);
        if !self.has_slur_flags {
            slurs.apply(&mut items, self.own, self.lost);
        }
        // Files without any beam information are simply beamed automatically.
        if self.has_beams && !self.own {
            items = match_beams(items, &beams);
        }
        items
    }
}

/// Clefs and signatures of a staff's first voice, on their way into another voice.
struct SharedSigns<'a> {
    signs: std::iter::Peekable<std::vec::IntoIter<(BarPlace, &'a StaffItem)>>,
    barlines: Vec<BarlineType>,
    place: BarPlace,
    /// How many items of the other voice `place` has passed.
    passed: usize,
}

impl<'a> SharedSigns<'a> {
    fn new(first: &'a [StaffItem]) -> Self {
        Self {
            signs: shared_signs(first).into_iter().peekable(),
            barlines: barline_kinds(first),
            place: (0, 0),
            passed: 0,
        }
    }

    /// The kind of barline that the first voice has here. A start-repeat is left out, because
    /// the file has it in the next measure.
    fn barline(&self) -> Option<BarlineType> {
        self.barlines.get(self.place.0).copied().filter(|k| *k != BarlineType::RepeatStart)
    }

    /// Adds the signs that come before whatever is next in `items`.
    fn put_in(&mut self, items: &mut Vec<StaffItem>, clef: &mut ClefType, fifths: &mut i8) {
        for item in &items[self.passed..] {
            advance(&mut self.place, item);
        }
        while let Some((_, sign)) = self.signs.next_if(|(at, _)| *at <= self.place) {
            match sign {
                StaffItem::Clef(c) => *clef = *c,
                StaffItem::KeySignature(k) => *fifths = *k,
                _ => {}
            }
            items.push(sign.clone());
        }
        self.passed = items.len();
    }
}

/// How high the notes of a voice are on average, as a diatonic step.
fn average_step(items: &[StaffItem]) -> f32 {
    let mut clef = ClefType::Treble;
    let mut steps = Vec::new();
    for item in items {
        if let StaffItem::Clef(c) = item {
            clef = *c;
        }
        steps.extend(item.notes().iter().map(|n| (clef.center_diatonic_step() + n.pos) as f32));
    }
    steps.iter().sum::<f32>() / steps.len().max(1) as f32
}

/// Voices with notes or rests on a staff, in order of appearance.
fn voices_in<'a>(measure: &MeasureData<'a>, staff: usize) -> Vec<&'a str> {
    let mut voices = Vec::new();
    for event in &measure.events {
        if let EventKind::Timed(t) = &event.kind {
            if event.staff == staff && !voices.contains(&t.voice) {
                voices.push(t.voice);
            }
        }
    }
    voices
}

fn push_rests(items: &mut Vec<StaffItem>, ticks: i64) {
    items.extend(decompose(ticks).into_iter().map(StaffItem::Rest));
}

fn push_timed(
    items: &mut Vec<StaffItem>,
    timed: &Timed,
    clef: ClefType,
    state: &mut AccidentalState,
) {
    if timed.notes.is_empty() {
        let rest = if timed.space { StaffItem::Space } else { StaffItem::Rest };
        items.extend(timed.durations.iter().map(|d| rest(*d)));
        state.finish_event(false);
        return;
    }
    let pieces = timed.durations.len();
    let mut written: Vec<NoteEvent> = Vec::new();
    for raw in &timed.notes {
        // Print an accidental when the file does, or when the pitch would otherwise come out wrong.
        let sounds_right = raw.accidental.map_or(state.implied(raw.step), |a| a.semitones());
        let accidental = if raw.unpitched || sounds_right == raw.alter {
            raw.accidental
        } else {
            Some(match raw.alter {
                -2 => Accidental::DoubleFlat,
                -1 => Accidental::Flat,
                1 => Accidental::Sharp,
                2 => Accidental::DoubleSharp,
                _ => Accidental::Natural,
            })
        };
        state.write(raw.step, accidental, raw.tie);
        written.push(NoteEvent {
            pos: raw.step - clef.center_diatonic_step(),
            duration: raw.duration,
            accidental,
            tie: raw.tie,
            slur: raw.slur,
            articulations: raw.articulations,
            beam: raw.beam,
            stem: raw.stem,
            grace: raw.grace,
            cue: raw.cue,
            lyrics: Vec::new(),
        });
    }
    state.finish_event(timed.notes.iter().any(|n| n.grace));
    written.sort_by_key(|n| n.pos);
    written[0].lyrics = timed.lyrics.clone();

    for (i, duration) in timed.durations.iter().enumerate() {
        let notes: Vec<NoteEvent> = written
            .iter()
            .cloned()
            .map(|mut note| {
                if pieces > 1 {
                    note.duration = *duration;
                    note.tie |= i + 1 < pieces;
                }
                if i > 0 {
                    note.accidental = None;
                    note.lyrics.clear();
                    note.articulations = Articulations::default();
                }
                note
            })
            .collect();
        items.push(match <[NoteEvent; 1]>::try_from(notes) {
            Ok([note]) => StaffItem::Note(note),
            Err(notes) => StaffItem::Chord(notes),
        });
    }
}

/// Collects slur starts and stops, then flags each note that is slurred to the next one.
#[derive(Default)]
struct Slurs {
    open: Vec<(String, usize)>,
    /// First item, and the item the slur ends on.
    spans: Vec<(usize, usize)>,
}

impl Slurs {
    fn note(&mut self, item: usize, timed: &Timed) {
        for number in &timed.slur_stops {
            if let Some(i) = self.open.iter().position(|(n, _)| n == number) {
                let (_, start) = self.open.remove(i);
                self.spans.push((start, item));
            }
        }
        for number in &timed.slur_starts {
            self.open.push((number.to_string(), item));
        }
    }

    fn apply(mut self, items: &mut [StaffItem], own: bool, lost: &mut Lost) {
        // The app allows a slur that is not finished yet; elsewhere it is a slip in the file.
        for (_, start) in self.open.drain(..) {
            self.spans.push((start, if own { items.len() } else { start + 1 }));
        }
        self.spans.sort_unstable();
        if self.spans.windows(2).any(|w| w[1].0 <= w[0].1) {
            lost.add("overlapping or back-to-back slurs (now joined)");
        }
        for (start, end) in self.spans {
            for item in items.iter_mut().take(end).skip(start) {
                match item {
                    StaffItem::Note(note) => note.slur = true,
                    StaffItem::Chord(notes) => {
                        if let Some(note) = notes.first_mut() {
                            note.slur = true;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// The tuplet with this ratio, if necessary with fewer parts, as in 12 in the time of 8.
fn known_tuplet(mut actual: i64, mut normal: i64) -> Option<Tuplet> {
    loop {
        let known = Tuplet::new(u32::try_from(actual).ok()?, u32::try_from(normal).ok()?);
        if known.is_some() {
            return known;
        }
        if actual.saturating_mul(2) == normal.saturating_mul(3) {
            return Some(Tuplet::TRIPLET);
        }
        if actual < 2 || actual % 2 != 0 || normal % 2 != 0 {
            return None;
        }
        (actual, normal) = (actual / 2, normal / 2);
    }
}

fn is_bar_rest(note: Node) -> bool {
    child(note, "rest").is_some_and(|r| r.attribute("measure") == Some("yes"))
}

fn length_of(duration: Duration) -> i64 {
    (duration.quarter_units() * TICKS_PER_QUARTER as f32).round() as i64
}

/// Splits a length into written durations: a single one if any fits exactly, otherwise a run of
/// undotted ones, longest first. Anything too short to write is dropped.
fn decompose(ticks: i64) -> Vec<Duration> {
    let duration = |base, dots, tuplet| Duration {
        base,
        dots,
        tuplet,
        fills_bar: None,
        bars: 1,
    };
    // Dotted triplets are left out: a dotted triplet quarter is just a quarter.
    let single = [(0, None), (1, None), (2, None), (0, Some(Tuplet::TRIPLET))]
        .into_iter()
        .flat_map(|(dots, tuplet)| DURATION_BASES.map(|base| duration(base, dots, tuplet)))
        .find(|d| (length_of(*d) - ticks).abs() < 2);
    if let Some(single) = single {
        return vec![single];
    }
    let mut rest = ticks.min(MAX_TICKS);
    let mut pieces = Vec::new();
    while rest >= MIN_GAP {
        let fitting = DURATION_BASES
            .map(|base| duration(base, 0, None))
            .into_iter()
            .find(|d| length_of(*d) <= rest + 1);
        let Some(piece) = fitting else { break };
        pieces.push(piece);
        rest -= length_of(piece);
    }
    pieces
}

/// The mark that a `<sound>` plays, going by the words next to it for where a jump leads.
fn flow_of_sound(sound: Node, words: &str) -> Option<FlowMark> {
    use FlowMark::*;
    let words = words.to_lowercase();
    let pick = |plain, fine, coda| match () {
        _ if words.contains("fine") => fine,
        _ if words.contains("coda") => coda,
        _ => plain,
    };
    let has = |name| sound.has_attribute(name);
    match () {
        _ if sound.attribute("dacapo") == Some("yes") => Some(pick(DaCapo, DaCapoAlFine, DaCapoAlCoda)),
        _ if has("dalsegno") => Some(pick(DalSegno, DalSegnoAlFine, DalSegnoAlCoda)),
        _ if has("tocoda") => Some(ToCoda),
        _ if has("fine") => Some(Fine),
        _ if has("segno") => Some(Segno),
        _ if has("coda") => Some(Coda),
        _ => None,
    }
}

fn metronome_bpm(node: Node) -> Option<u16> {
    let quarters = match text_of(child(node, "beat-unit")?).trim() {
        "whole" => 4.0,
        "half" => 2.0,
        "quarter" => 1.0,
        "eighth" => 0.5,
        "16th" => 0.25,
        _ => return None,
    };
    let dots = children(node, "beat-unit-dot").count();
    let dotted = quarters * [1.0, 1.5, 1.75][dots.min(2)];
    // "ca. 120" and "120-126" are both allowed here; use the first number.
    let text = text_of(child(node, "per-minute")?);
    let digits: String = text
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    to_bpm(digits.parse::<f64>().ok()? * dotted)
}

fn to_bpm(quarters_per_minute: f64) -> Option<u16> {
    let bpm = quarters_per_minute.round();
    (1.0..=65535.0).contains(&bpm).then_some(bpm as u16)
}

fn is_instruction(node: Node, what: &str) -> bool {
    node.pi()
        .is_some_and(|pi| pi.target == APP_TAG && pi.value.map(str::trim) == Some(what))
}

fn text_item(node: Node, own: bool, below: bool) -> Option<StaffItem> {
    let text = clean(node, own);
    (own || !text.is_empty()).then_some(StaffItem::Text(StaffText { text, below }))
}

/// Whether words in a direction are below the staff. Without a placement, their height tells,
/// which is counted from the top line in tenths of a staff space.
fn is_below(direction: Node, words: Node) -> bool {
    let height = || words.attribute("default-y")?.trim().parse::<f64>().ok();
    match direction.attribute("placement") {
        Some(placement) => placement == "below",
        None => height().is_some_and(|y| y < -40.0),
    }
}

fn children<'a, 'i>(
    node: Node<'a, 'i>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(move |n| n.has_tag_name(name))
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.has_tag_name(name))
}

fn text_of(node: Node) -> String {
    node.children().filter_map(|n| n.text()).collect()
}

/// Element text as saved by us, or trimmed when it comes from another program.
fn clean(node: Node, own: bool) -> String {
    let text = text_of(node);
    if own {
        text
    } else {
        text.trim().to_string()
    }
}

fn number(node: Node) -> Option<f64> {
    text_of(node).trim().parse().ok().filter(|n: &f64| n.is_finite())
}
