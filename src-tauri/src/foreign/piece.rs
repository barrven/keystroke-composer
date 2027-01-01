//! A piece as other programs describe it, on its way to MusicXML.
//!
//! Everything has a time within its bar, in [`QUARTER`]ths of a quarter note.

use std::collections::HashSet;

use crate::jumps::FlowMark;
use crate::model::{BeamMode, StemMode};
use crate::musicxml;

/// Divides evenly by notes down to a 1024th and by tuplets of up to 16 parts.
pub(super) const QUARTER: i64 = 11_531_520;

#[derive(Debug, Default)]
pub(super) struct Piece {
    pub title: String,
    pub composer: String,
    pub lyricist: String,
    pub arranger: String,
    pub copyright: String,
    pub parts: Vec<Part>,
    pub groups: Vec<Group>,
    pub bars: Vec<BarInfo>,
}

/// What a bar has on all staves.
#[derive(Debug, Default, Clone)]
pub(super) struct BarInfo {
    pub length: i64,
    pub new_line: bool,
    pub repeat_start: bool,
    /// How many times the music before the end is played.
    pub repeat_end: Option<u32>,
    /// Numbers of the ending that starts here.
    pub ending: Option<String>,
    pub flow: Vec<(i64, FlowMark)>,
}

/// A brace or bracket around the parts from `first` to `last`.
#[derive(Debug)]
pub(super) struct Group {
    pub first: usize,
    pub last: usize,
    pub symbol: &'static str,
    pub joined_barlines: bool,
}

#[derive(Debug, Default)]
pub(super) struct Part {
    pub name: String,
    /// General MIDI program, from 0.
    pub program: u8,
    pub drums: bool,
    /// From 0 to 127.
    pub volume: Option<u8>,
    pub pan: Option<u8>,
    /// Semitones from written to sounding pitch.
    pub transposition: i32,
    pub staves: Vec<Staff>,
}

#[derive(Debug, Default)]
pub(super) struct Staff {
    pub bars: Vec<Bar>,
}

#[derive(Debug, Default, Clone)]
pub(super) struct Bar {
    pub marks: Vec<(i64, Mark)>,
    pub voices: [Vec<Event>; 4],
    /// MusicXML's name for the style of the barline at the end, if it isn't an ordinary one.
    pub closing: Option<&'static str>,
    pub fermata_at_end: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Mark {
    Clef(Clef),
    /// Sharps, or flats when negative, as written.
    Key(i32),
    Time { beats: u32, unit: u32, symbol: Option<&'static str> },
    Words { text: String, below: bool },
    Rehearsal(String),
    /// MusicXML's name for it.
    Dynamic(String),
    WedgeStart { id: usize, crescendo: bool },
    WedgeEnd { id: usize },
    Tempo { quarters_per_minute: f64, words: String, hidden: bool },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Clef {
    /// `G`, `F`, `C` or `percussion`.
    pub sign: &'static str,
    pub line: u8,
    /// Octaves that it sounds higher than the plain clef.
    pub octave: i32,
}

impl Clef {
    pub const TREBLE: Clef = Clef { sign: "G", line: 2, octave: 0 };
}

/// A note, chord or rest. Rests have no `notes`.
#[derive(Debug, Clone, Default)]
pub(super) struct Event {
    pub onset: i64,
    pub ticks: i64,
    /// MusicXML's name for the written length, such as `eighth`. Empty for a rest of a whole bar.
    pub length: &'static str,
    pub dots: usize,
    /// Actual and normal number of notes in the tuplets around it, multiplied.
    pub ratio: (i64, i64),
    pub grace: bool,
    pub cue: bool,
    /// Takes its time, but isn't printed.
    pub hidden: bool,
    pub notes: Vec<Note>,
    /// Names of the slurs that start and end here. The two ends of a slur have the same name.
    pub slur_starts: Vec<String>,
    pub slur_ends: Vec<String>,
    pub lyrics: Vec<Syllable>,
    pub beam: BeamMode,
    /// MusicXML's name for what the outermost beam does here (`begin`, `continue`, `end`), from a
    /// file that says it for every note. Then notes without it have flags.
    pub beam_drawn: Option<&'static str>,
    pub stem: StemMode,
    pub fermata: bool,
    /// MusicXML's names for the articulations.
    pub articulations: Vec<&'static str>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Syllable {
    /// From 1.
    pub verse: usize,
    pub text: String,
    pub syllabic: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Note {
    /// Written height, counted in steps from C0.
    pub step: i32,
    pub alter: i32,
    /// MusicXML's name for the printed accidental.
    pub accidental: Option<&'static str>,
    pub tie: bool,
    /// A drum: `step` is only where it is printed.
    pub unpitched: bool,
}

pub(super) const WHOLE: i64 = 4 * QUARTER;

/// MusicXML's names for written lengths.
pub(super) const LENGTHS: [(&str, i64); 13] = [
    ("maxima", 8 * WHOLE),
    ("long", 4 * WHOLE),
    ("breve", 2 * WHOLE),
    ("whole", WHOLE),
    ("half", WHOLE / 2),
    ("quarter", QUARTER),
    ("eighth", QUARTER / 2),
    ("16th", QUARTER / 4),
    ("32nd", QUARTER / 8),
    ("64th", QUARTER / 16),
    ("128th", QUARTER / 32),
    ("256th", QUARTER / 64),
    ("512th", QUARTER / 128),
];

pub(super) fn reduced(a: i64, b: i64) -> (i64, i64) {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    // Plain tuplets keep their own numbers, such as 6 in the time of 4.
    if b == 0 || a == b { (1, 1) } else if a.max(b) > 100 { (a / x, b / x) } else { (a, b) }
}

/// Moves the fourth voice into a place that is free in the same bar. The app has three voices on a
/// staff, and few scores have four at the same time. Where one does, all stay as they are.
pub(super) fn use_three_voices(bars: &mut [Bar]) {
    let free = |bar: &Bar| bar.voices[..3].iter().rposition(|v| v.iter().all(|e| e.notes.is_empty()));
    let has_fourth = |bar: &Bar| bar.voices[3].iter().any(|e| !e.notes.is_empty());
    if bars.iter().any(|bar| has_fourth(bar) && free(bar).is_none()) {
        return;
    }
    for bar in bars {
        let fourth = std::mem::take(&mut bar.voices[3]);
        if let (true, Some(place)) = (fourth.iter().any(|e| !e.notes.is_empty()), free(bar)) {
            bar.voices[place] = fourth;
        }
    }
}

/// The usual order of signs at one place.
pub(super) fn mark_order(mark: &Mark) -> u8 {
    match mark {
        Mark::Clef(_) => 0,
        Mark::Key(_) => 1,
        Mark::Time { .. } => 2,
        Mark::WedgeEnd { .. } => 3,
        _ => 4,
    }
}

/// Whether MusicXML has an element of this name for a dynamic.
pub(super) fn is_dynamic(name: &str) -> bool {
    matches!(
        name,
        "pppppp" | "ppppp" | "pppp" | "ppp" | "pp" | "p" | "mp" | "mf" | "f" | "ff" | "fff" | "ffff"
            | "fffff" | "ffffff" | "sf" | "sfz" | "sff" | "sffz" | "sfp" | "sfpp" | "fp" | "rf" | "rfz"
            | "fz" | "pf" | "n"
    )
}

/// What can't be kept, counted by kind in the order first seen.
#[derive(Debug, Default)]
pub(super) struct Losses(Vec<(String, usize)>);

impl Losses {
    pub fn add(&mut self, what: &str) {
        match self.0.iter_mut().find(|(known, _)| known == what) {
            Some((_, count)) => *count += 1,
            None => self.0.push((what.to_string(), 1)),
        }
    }

    pub fn phrases(self) -> Vec<String> {
        let phrase = |(what, count): (String, usize)| match count {
            1 => what,
            _ => format!("{what} ({count})"),
        };
        self.0.into_iter().map(phrase).collect()
    }
}

/// Writes the piece as a MusicXML document that `musicxml::import_converted` reads.
pub(super) fn to_musicxml(piece: &Piece, losses: &mut Losses) -> String {
    let mut x = Writer::default();
    x.out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    x.open("score-partwise", &[("version", "4.0")]);
    if !piece.title.is_empty() {
        x.open("work", &[]);
        x.text("work-title", &piece.title);
        x.close("work");
    }
    x.open("identification", &[]);
    for (kind, name) in [
        ("composer", &piece.composer),
        ("lyricist", &piece.lyricist),
        ("arranger", &piece.arranger),
    ] {
        if !name.is_empty() {
            x.text_with("creator", &[("type", kind)], name);
        }
    }
    if !piece.copyright.is_empty() {
        x.text("rights", &piece.copyright);
    }
    x.close("identification");

    x.open("part-list", &[]);
    for (index, part) in piece.parts.iter().enumerate() {
        // The widest group starts first and ends last.
        let mut starts: Vec<usize> =
            (0..piece.groups.len()).filter(|&g| piece.groups[g].first == index).collect();
        starts.sort_by_key(|&g| std::cmp::Reverse(piece.groups[g].last));
        for g in starts {
            let group = &piece.groups[g];
            x.open("part-group", &[("type", "start"), ("number", &(g + 1).to_string())]);
            x.text("group-symbol", group.symbol);
            x.text("group-barline", if group.joined_barlines { "yes" } else { "no" });
            x.close("part-group");
        }
        write_part_info(&mut x, index, part);
        for g in (0..piece.groups.len()).filter(|&g| piece.groups[g].last == index) {
            x.empty("part-group", &[("type", "stop"), ("number", &(g + 1).to_string())]);
        }
    }
    x.close("part-list");
    for (index, part) in piece.parts.iter().enumerate() {
        write_part(&mut x, piece, index, part, losses);
    }
    x.close("score-partwise");
    x.out
}

fn write_part_info(x: &mut Writer, index: usize, part: &Part) {
    let id = format!("P{}", index + 1);
    let instrument = format!("{id}-I1");
    x.open("score-part", &[("id", &id)]);
    x.text("part-name", &part.name);
    x.open("score-instrument", &[("id", &instrument)]);
    x.text("instrument-name", &part.name);
    x.close("score-instrument");
    x.open("midi-instrument", &[("id", &instrument)]);
    // Channel 10 is for drums.
    let channel = [1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 12, 13, 14, 15, 16][index % 15];
    x.text("midi-channel", &if part.drums { 10 } else { channel }.to_string());
    x.text("midi-program", &(u32::from(part.program) + 1).to_string());
    if let Some(volume) = part.volume {
        x.text("volume", &format!("{:.2}", f32::from(volume.min(127)) / 1.27));
    }
    if let Some(pan) = part.pan {
        x.text("pan", &format!("{:.1}", (f32::from(pan.min(127)) - 64.0) * 90.0 / 64.0));
    }
    x.close("midi-instrument");
    x.close("score-part");
}

/// Octaves that all clefs of a part shift it by. The app has no such clefs, but it can transpose.
fn common_octave(part: &Part) -> i32 {
    let marks = part.staves.iter().flat_map(|s| &s.bars).flat_map(|b| &b.marks);
    let mut octaves = marks.filter_map(|(_, mark)| match mark {
        Mark::Clef(clef) => Some(clef.octave),
        _ => None,
    });
    let first = octaves.next().unwrap_or(0);
    if octaves.all(|o| o == first) { first } else { 0 }
}

fn write_part(x: &mut Writer, piece: &Piece, index: usize, part: &Part, losses: &mut Losses) {
    let octave = common_octave(part);
    if octave != 0 {
        losses.add("clefs with a small 8 (the staff is transposed by octaves instead)");
    }
    let slurs: Vec<HashSet<&str>> = part.staves.iter().map(|s| complete_slurs(s, losses)).collect();
    let several = part.staves.len() > 1;

    x.open("part", &[("id", &format!("P{}", index + 1))]);
    for (number, info) in piece.bars.iter().enumerate() {
        x.open("measure", &[("number", &(number + 1).to_string())]);
        if info.repeat_start || info.ending.is_some() {
            x.open("barline", &[("location", "left")]);
            if info.repeat_start {
                x.text("bar-style", "heavy-light");
            }
            if let Some(numbers) = &info.ending {
                x.empty("ending", &[("number", numbers), ("type", "start")]);
            }
            if info.repeat_start {
                x.empty("repeat", &[("direction", "forward")]);
            }
            x.close("barline");
        }
        if number == 0 {
            x.open("attributes", &[]);
            x.text("divisions", &QUARTER.to_string());
            if several {
                x.text("staves", &part.staves.len().to_string());
            }
            let semitones = part.transposition + 12 * octave;
            if semitones != 0 {
                x.open("transpose", &[]);
                x.text("chromatic", &(semitones % 12).to_string());
                x.text("octave-change", &(semitones / 12).to_string());
                x.close("transpose");
            }
            x.close("attributes");
        }
        if info.new_line && index == 0 {
            x.instruction(musicxml::LINE_BREAK_INSTRUCTION);
        }

        let mut at = 0;
        let bars = || part.staves.iter().enumerate().filter_map(|(i, s)| Some((i, s.bars.get(number)?)));
        // Signs come first, so that a repeat sign in the first bar goes after them.
        for signs in [true, false] {
            for (staff, bar) in bars() {
                for (onset, mark) in &bar.marks {
                    if signs == matches!(mark, Mark::Clef(_) | Mark::Key(_) | Mark::Time { .. }) {
                        x.move_to(&mut at, (*onset).clamp(0, info.length));
                        write_mark(x, mark, staff, several, octave);
                    }
                }
            }
        }
        if index == 0 {
            for (onset, mark) in &info.flow {
                x.move_to(&mut at, (*onset).clamp(0, info.length));
                write_flow(x, *mark);
            }
        }
        for (staff, bar) in bars() {
            for (voice, events) in bar.voices.iter().enumerate().filter(|(_, v)| !v.is_empty()) {
                let voice = (staff * 4 + voice + 1).to_string();
                let staff_number = several.then(|| (staff + 1).to_string());
                x.move_to(&mut at, 0);
                for event in events {
                    write_gap(x, &mut at, event.onset, &voice, staff_number.as_deref());
                    write_event(x, event, &voice, staff_number.as_deref(), octave, &slurs[staff]);
                    at += event.ticks;
                }
                write_gap(x, &mut at, info.length, &voice, staff_number.as_deref());
            }
        }
        x.move_to(&mut at, info.length);

        let closing = bars().find_map(|(_, b)| b.closing);
        let fermata = bars().any(|(_, b)| b.fermata_at_end);
        if info.repeat_end.is_some() || closing.is_some() || fermata {
            x.open("barline", &[("location", "right")]);
            let style = if info.repeat_end.is_some() { Some("light-heavy") } else { closing };
            if let Some(style) = style {
                x.text("bar-style", style);
            }
            if fermata {
                x.empty("fermata", &[]);
            }
            if let Some(times) = info.repeat_end {
                x.empty("repeat", &[("direction", "backward"), ("times", &times.to_string())]);
            }
            x.close("barline");
        }
        x.close("measure");
    }
    x.close("part");
}

/// Slurs with both ends in the same voice of a staff. The others are lost.
fn complete_slurs<'a>(staff: &'a Staff, losses: &mut Losses) -> HashSet<&'a str> {
    let mut complete = HashSet::new();
    for voice in 0..4 {
        let events = || staff.bars.iter().flat_map(move |b| &b.voices[voice]);
        let ends: HashSet<&str> = events().flat_map(|e| &e.slur_ends).map(String::as_str).collect();
        for start in events().flat_map(|e| &e.slur_starts) {
            if ends.contains(start.as_str()) {
                complete.insert(start.as_str());
            } else {
                losses.add("slurs that go to another voice or staff");
            }
        }
    }
    complete
}

fn write_mark(x: &mut Writer, mark: &Mark, staff: usize, several: bool, octave: i32) {
    let number = (staff + 1).to_string();
    let numbered: &[(&str, &str)] = if several { &[("number", &number)] } else { &[] };
    match mark {
        Mark::Clef(clef) => {
            x.open("attributes", &[]);
            x.open("clef", numbered);
            x.text("sign", clef.sign);
            if clef.sign != "percussion" {
                x.text("line", &clef.line.to_string());
            }
            if clef.octave != octave {
                x.text("clef-octave-change", &(clef.octave - octave).to_string());
            }
            x.close("clef");
            x.close("attributes");
        }
        Mark::Key(fifths) => {
            x.open("attributes", &[]);
            x.open("key", numbered);
            x.text("fifths", &fifths.to_string());
            x.close("key");
            x.close("attributes");
        }
        Mark::Time { beats, unit, symbol } => {
            x.open("attributes", &[]);
            let mut attributes = numbered.to_vec();
            attributes.extend(symbol.map(|s| ("symbol", s)));
            x.open("time", &attributes);
            x.text("beats", &beats.to_string());
            x.text("beat-type", &unit.to_string());
            x.close("time");
            x.close("attributes");
        }
        Mark::Words { text, below } => write_direction(x, *below, several.then_some(&number), |x| {
            x.text("words", text);
        }),
        Mark::Rehearsal(text) => write_direction(x, false, several.then_some(&number), |x| {
            x.text("rehearsal", text);
        }),
        Mark::Dynamic(name) => write_direction(x, true, several.then_some(&number), |x| {
            x.open("dynamics", &[]);
            x.empty(name, &[]);
            x.close("dynamics");
        }),
        Mark::WedgeStart { id, crescendo } => {
            let kind = if *crescendo { "crescendo" } else { "diminuendo" };
            write_direction(x, true, several.then_some(&number), |x| {
                x.empty("wedge", &[("type", kind), ("number", &id.to_string())]);
            });
        }
        Mark::WedgeEnd { id } => write_direction(x, true, several.then_some(&number), |x| {
            x.empty("wedge", &[("type", "stop"), ("number", &id.to_string())]);
        }),
        Mark::Tempo { quarters_per_minute, hidden: true, .. } => {
            x.empty("sound", &[("tempo", &format!("{quarters_per_minute:.3}"))]);
        }
        Mark::Tempo { quarters_per_minute, words, .. } => {
            x.open("direction", &[("placement", "above")]);
            if !words.is_empty() {
                x.open("direction-type", &[]);
                x.text("words", words);
                x.close("direction-type");
            }
            x.open("direction-type", &[]);
            x.open("metronome", &[]);
            x.text("beat-unit", "quarter");
            x.text("per-minute", &format!("{quarters_per_minute:.3}"));
            x.close("metronome");
            x.close("direction-type");
            x.close("direction");
        }
    }
}

fn write_direction(x: &mut Writer, below: bool, staff: Option<&String>, kind: impl FnOnce(&mut Writer)) {
    x.open("direction", &[("placement", if below { "below" } else { "above" })]);
    x.open("direction-type", &[]);
    kind(x);
    x.close("direction-type");
    if let Some(staff) = staff {
        x.text("staff", staff);
    }
    // Says that words such as "Fine" are only text: real ones are written by `write_flow`.
    x.instruction(musicxml::TEXT_INSTRUCTION);
    x.close("direction");
}

fn write_flow(x: &mut Writer, mark: FlowMark) {
    use FlowMark::*;
    x.open("direction", &[("placement", "above")]);
    x.open("direction-type", &[]);
    match mark {
        Segno => x.empty("segno", &[]),
        Coda => x.empty("coda", &[]),
        _ => x.text("words", mark.label()),
    }
    x.close("direction-type");
    let sound = match mark {
        Segno => ("segno", "segno"),
        Coda => ("coda", "coda"),
        Fine => ("fine", "yes"),
        ToCoda => ("tocoda", "coda"),
        DaCapo | DaCapoAlFine | DaCapoAlCoda => ("dacapo", "yes"),
        DalSegno | DalSegnoAlFine | DalSegnoAlCoda => ("dalsegno", "segno"),
    };
    x.empty("sound", &[sound]);
    x.close("direction");
}

/// A stretch where a voice has nothing, not even a rest.
fn write_gap(x: &mut Writer, at: &mut i64, until: i64, voice: &str, staff: Option<&str>) {
    if until <= *at {
        return;
    }
    x.open("note", &[("print-object", "no")]);
    x.empty("rest", &[]);
    x.text("duration", &(until - *at).to_string());
    x.text("voice", voice);
    if let Some(staff) = staff {
        x.text("staff", staff);
    }
    x.instruction(musicxml::SPACE_INSTRUCTION);
    x.close("note");
    *at = until;
}

fn write_event(
    x: &mut Writer,
    event: &Event,
    voice: &str,
    staff: Option<&str>,
    octave: i32,
    slurs: &HashSet<&str>,
) {
    let notes: Vec<Option<&Note>> = match event.notes.as_slice() {
        [] => vec![None],
        notes => notes.iter().map(Some).collect(),
    };
    for (i, note) in notes.into_iter().enumerate() {
        let hidden = event.hidden && note.is_none();
        x.open("note", if hidden { &[("print-object", "no")] } else { &[] });
        if event.grace {
            x.empty("grace", &[]);
        }
        if event.cue {
            x.empty("cue", &[]);
        }
        if i > 0 {
            x.empty("chord", &[]);
        }
        match note {
            None if event.length.is_empty() => x.empty("rest", &[("measure", "yes")]),
            None => x.empty("rest", &[]),
            Some(note) => {
                let height = if note.unpitched { note.step } else { note.step - 7 * octave };
                let letter = ["C", "D", "E", "F", "G", "A", "B"][height.rem_euclid(7) as usize];
                let in_octave = height.div_euclid(7).to_string();
                if note.unpitched {
                    x.open("unpitched", &[]);
                    x.text("display-step", letter);
                    x.text("display-octave", &in_octave);
                    x.close("unpitched");
                } else {
                    x.open("pitch", &[]);
                    x.text("step", letter);
                    if note.alter != 0 {
                        x.text("alter", &note.alter.to_string());
                    }
                    x.text("octave", &in_octave);
                    x.close("pitch");
                }
            }
        }
        if !event.grace {
            x.text("duration", &event.ticks.to_string());
        }
        let tie = note.is_some_and(|n| n.tie);
        if tie {
            x.empty("tie", &[("type", "start")]);
        }
        x.text("voice", voice);
        if !event.length.is_empty() {
            x.text("type", event.length);
        }
        for _ in 0..event.dots {
            x.empty("dot", &[]);
        }
        if let Some(accidental) = note.and_then(|n| n.accidental) {
            x.text("accidental", accidental);
        }
        let (actual, normal) = event.ratio;
        if actual != normal {
            x.open("time-modification", &[]);
            x.text("actual-notes", &actual.to_string());
            x.text("normal-notes", &normal.to_string());
            x.close("time-modification");
        }
        if let Some(staff) = staff {
            x.text("staff", staff);
        }
        if let (Some(beam), 0) = (event.beam_drawn, i) {
            x.text_with("beam", &[("number", "1")], beam);
        }
        let beams = [(BeamMode::Join, "beam-join"), (BeamMode::Break, "beam-break"), (BeamMode::Flag, "beam-flag")];
        let stems = [(StemMode::Up, "stem-up"), (StemMode::Down, "stem-down")];
        for (_, name) in beams.iter().filter(|(mode, _)| *mode == event.beam) {
            x.instruction(name);
        }
        for (_, name) in stems.iter().filter(|(mode, _)| *mode == event.stem) {
            x.instruction(name);
        }
        if hidden {
            x.instruction(musicxml::SPACE_INSTRUCTION);
        }
        write_notations(x, event, i == 0, tie, slurs);
        if i == 0 {
            for syllable in &event.lyrics {
                x.open("lyric", &[("number", &syllable.verse.to_string())]);
                x.text("syllabic", syllable.syllabic);
                x.text("text", &syllable.text);
                x.close("lyric");
            }
        }
        x.close("note");
    }
}

fn write_notations(x: &mut Writer, event: &Event, first: bool, tie: bool, slurs: &HashSet<&str>) {
    let known = |names: &[String]| -> Vec<String> {
        names.iter().filter(|n| slurs.contains(n.as_str())).cloned().collect()
    };
    let (starts, ends) = (known(&event.slur_starts), known(&event.slur_ends));
    let has_marks = event.fermata
        || !event.articulations.is_empty()
        || !starts.is_empty()
        || !ends.is_empty();
    if !tie && !(first && has_marks) {
        return;
    }
    x.open("notations", &[]);
    if tie {
        x.empty("tied", &[("type", "start")]);
    }
    if first {
        for end in &ends {
            x.empty("slur", &[("type", "stop"), ("number", end)]);
        }
        for start in &starts {
            x.empty("slur", &[("type", "start"), ("number", start)]);
        }
        if !event.articulations.is_empty() {
            x.open("articulations", &[]);
            for name in &event.articulations {
                x.empty(name, &[]);
            }
            x.close("articulations");
        }
        if event.fermata {
            x.empty("fermata", &[]);
        }
    }
    x.close("notations");
}

#[derive(Default)]
struct Writer {
    out: String,
}

impl Writer {
    fn tag(&mut self, name: &str, attributes: &[(&str, &str)], end: &str) {
        self.out.push('<');
        self.out.push_str(name);
        for (key, value) in attributes {
            self.out.push_str(&format!(" {key}=\""));
            self.escape(value);
            self.out.push('"');
        }
        self.out.push_str(end);
    }

    fn open(&mut self, name: &str, attributes: &[(&str, &str)]) {
        self.tag(name, attributes, ">");
    }

    fn empty(&mut self, name: &str, attributes: &[(&str, &str)]) {
        self.tag(name, attributes, "/>\n");
    }

    fn close(&mut self, name: &str) {
        self.out.push_str(&format!("</{name}>\n"));
    }

    fn text(&mut self, name: &str, text: &str) {
        self.text_with(name, &[], text);
    }

    fn text_with(&mut self, name: &str, attributes: &[(&str, &str)], text: &str) {
        self.tag(name, attributes, ">");
        self.escape(text);
        self.close(name);
    }

    fn instruction(&mut self, what: &str) {
        self.out.push_str(&format!("<?{} {what}?>", musicxml::APP_TAG));
    }

    fn escape(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '&' => self.out.push_str("&amp;"),
                '<' => self.out.push_str("&lt;"),
                '>' => self.out.push_str("&gt;"),
                '"' => self.out.push_str("&quot;"),
                // XML can't hold these at all.
                c if c.is_control() && !matches!(c, '\n' | '\t') => {}
                '\u{fffe}' | '\u{ffff}' => {}
                c => self.out.push(c),
            }
        }
    }

    /// Goes to another time in the bar.
    fn move_to(&mut self, at: &mut i64, to: i64) {
        let name = if to < *at { "backup" } else { "forward" };
        if to != *at {
            self.open(name, &[]);
            self.text("duration", &(to - *at).abs().to_string());
            self.close(name);
        }
        *at = to;
    }
}
