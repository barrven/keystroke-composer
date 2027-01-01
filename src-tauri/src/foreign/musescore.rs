//! MuseScore files from version 2 on.
//!
//! Each staff has its measures, and those list up to four voices one after the other. Since
//! version 3, each voice has its own element, and a line (slur, hairpin, ending) gives the distance
//! to its other end. Version 2 has all voices directly in the measure, with `<tick>` going back to
//! an earlier time, and the two ends of a line share a number. Files from the newest version 4 can
//! also have all lines in one list, which refers to chords and bars by their `<eid>`, or to times.

use std::collections::{HashMap, HashSet};

use roxmltree::{Document, Node, ParsingOptions};

use super::piece::{
    Bar, BarInfo, Clef, Event, Group, Losses, Mark, Note, Part, Piece, Staff, Syllable, QUARTER,
};
use super::{read_entry, Zip};
use crate::jumps::FlowMark;
use crate::model::{BeamMode, StemMode};

const WHOLE: i64 = 4 * QUARTER;
/// MuseScore 2 counts time in these.
const OLD_TICKS_PER_QUARTER: i64 = 480;

const LENGTHS: [(&str, i64); 13] = [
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

pub(super) fn read(bytes: &[u8], losses: &mut Losses) -> Result<Piece, String> {
    let unpacked;
    let bytes = if bytes.starts_with(b"PK") {
        unpacked = unpack(bytes)?;
        &unpacked
    } else {
        bytes
    };
    let text = String::from_utf8_lossy(bytes);
    let options = ParsingOptions { allow_dtd: true, ..ParsingOptions::default() };
    let doc = Document::parse_with_options(text.trim_start_matches('\u{feff}'), options)
        .map_err(|e| format!("Not a readable MuseScore file: {e}"))?;
    let root = doc.root_element();
    if !root.has_tag_name("museScore") {
        return Err("This is not a MuseScore file".to_string());
    }
    let version = root.attribute("version").and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
    if version < 2.0 {
        return Err("This file is from MuseScore 1, which Keystroke Composer can't open. \
                    Open it in a newer MuseScore and save it there first."
            .to_string());
    }
    let score = child(root, "Score").ok_or("This MuseScore file has no score in it")?;
    Ok(Reader::new(score, version < 3.0, losses).read())
}

/// The main score of an `.mscz` file, which can hold parts and pictures, too.
fn unpack(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut zip = Zip::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("Not a valid MuseScore file: {e}"))?;
    let named = read_entry(&mut zip, "META-INF/container.xml").ok().and_then(|container| {
        let text = String::from_utf8_lossy(&container).into_owned();
        let doc = Document::parse(&text).ok()?;
        let mut files = doc.descendants().filter(|n| n.tag_name().name() == "rootfile");
        files.find_map(|n| n.attribute("full-path").filter(|p| p.ends_with(".mscx")).map(str::to_string))
    });
    let first = || {
        let names = zip.file_names().filter_map(|n| n.ok()).filter(|n| n.ends_with(".mscx"));
        names.min_by_key(|n| n.matches('/').count()).map(|n| n.into_owned())
    };
    let name = named
        .filter(|name| zip.index_for_name(name).is_some())
        .or_else(first)
        .ok_or("This MuseScore file has no score in it")?;
    read_entry(&mut zip, &name)
}

/// A place in a staff: bar, and time within it.
type Place = (usize, i64);

struct Reader<'a, 'l> {
    score: Node<'a, 'a>,
    /// Written by MuseScore 2.
    old: bool,
    /// Shown at concert pitch instead of as the players read it.
    concert: bool,
    losses: &'l mut Losses,
    piece: Piece,
    next_wedge: usize,
    /// Slurs from the list of lines: first chord, last chord.
    slurs: Vec<(&'a str, &'a str)>,
    /// Notes that a tie starts from, in files where the note at its other end has the tie.
    tied: HashSet<&'a str>,
}

/// What reading one staff keeps track of.
struct StaffReader {
    index: usize,
    /// How many semitones lower the written notes sound, with the sign of MuseScore's files.
    transposition: i32,
    /// Where each drum is printed, by MIDI pitch.
    drums: Option<HashMap<i32, i32>>,
    bars: Vec<Bar>,
    /// For bars that only have a sign to repeat earlier ones: how many bars back those are.
    repeats: Vec<(usize, usize)>,
    /// Octave lines: start, end and octaves.
    octave_lines: Vec<(Place, Place, i32)>,
    /// MuseScore 2's lines that have not ended yet, by number.
    open: HashMap<String, OpenLine>,
    /// Ends of hairpins by bar, some of which are still to be read.
    wedge_ends: Vec<(usize, i64, usize)>,
    /// Number of notes per beat here, if the staff has a time signature of its own.
    stretch: (i64, i64),
}

enum OpenLine {
    Wedge(usize),
    Octave(Place, i32),
}

/// Time and tuplets while going through a voice.
#[derive(Default)]
struct VoiceState {
    at: i64,
    tuplets: Vec<(i64, i64)>,
    /// Grace notes waiting for the note they are printed before or after.
    before: Vec<Event>,
    after: Vec<Event>,
    fermata: bool,
}

impl<'a, 'l> Reader<'a, 'l> {
    fn new(score: Node<'a, 'a>, old: bool, losses: &'l mut Losses) -> Self {
        let concert = child(score, "Style").and_then(|s| value(s, "concertPitch")) == Some("1");
        Self { score, old, concert, losses, piece: Piece::default(), next_wedge: 1, slurs: Vec::new(), tied: HashSet::new() }
    }

    fn read(mut self) -> Piece {
        self.read_credits();
        let contents: Vec<Node> = children(self.score, "Staff").collect();
        self.read_bars(&contents);
        let ties = self.score.descendants().filter(|n| n.has_tag_name("Tie"));
        self.tied = ties.filter_map(|t| value(t, "startElement")).collect();
        self.read_listed_slurs_and_endings(&contents);
        let mut contents = contents.into_iter();
        let mut first_staves = Vec::new();
        let mut index = 0;
        for node in children(self.score, "Part") {
            let descriptions: Vec<Node> = children(node, "Staff").collect();
            let mut part = self.read_part(node);
            first_staves.push(index);
            for (i, description) in descriptions.iter().enumerate() {
                let Some(content) = contents.next() else { break };
                part.staves.push(self.read_staff(node, *description, content, i, index));
                index += 1;
            }
            if part.staves.is_empty() {
                first_staves.pop();
            } else {
                self.piece.parts.push(part);
            }
        }
        self.read_groups(&first_staves);
        self.piece
    }

    // ---- The whole score -------------------------------------------------------------------

    fn read_credits(&mut self) {
        let tag = |name: &str| {
            children(self.score, "metaTag")
                .find(|n| n.attribute("name") == Some(name))
                .map(plain_text)
                .unwrap_or_default()
        };
        let frames = children(self.score, "Staff").take(1).flat_map(|s| children(s, "VBox"));
        let texts: Vec<(String, String)> = frames
            .flat_map(|f| children(f, "Text"))
            .filter_map(|t| {
                let style = value(t, "style")?.to_lowercase();
                Some((style, child(t, "text").map(plain_text).unwrap_or_default()))
            })
            .collect();
        let printed = |styles: &[&str]| {
            texts.iter().find(|(s, t)| styles.contains(&s.as_str()) && !t.is_empty()).map(|(_, t)| t.clone())
        };
        let known = |name: &str, placeholder: &str| {
            Some(tag(name)).filter(|t| !t.eq_ignore_ascii_case(placeholder)).unwrap_or_default()
        };
        let title = printed(&["title"]).unwrap_or_else(|| known("workTitle", "Untitled score"));
        let composer =
            printed(&["composer"]).unwrap_or_else(|| known("composer", "Composer / arranger"));
        let lyricist = printed(&["lyricist", "poet"]).unwrap_or_else(|| known("lyricist", ""));
        let (arranger, copyright) = (known("arranger", ""), known("copyright", ""));
        self.piece = Piece { title, composer, lyricist, arranger, copyright, ..Piece::default() };
        for (style, _) in &texts {
            if !matches!(style.as_str(), "title" | "composer" | "lyricist" | "poet") {
                self.losses.add("subtitles and other text at the top");
            }
        }
        let frames = children(self.score, "Staff").flat_map(|s| s.children());
        for _ in frames.filter(|n| ["TBox", "FBox", "HBox"].iter().any(|t| n.has_tag_name(*t))) {
            self.losses.add("text frames and spaces between bars");
        }
    }

    /// The length of each bar, and the signs that hold for all staves.
    fn read_bars(&mut self, staves: &[Node<'a, 'a>]) {
        let mut time = WHOLE;
        let count = staves.iter().map(|s| bars_of(*s).count()).max().unwrap_or(0);
        self.piece.bars = vec![BarInfo::default(); count];
        for (i, bar) in staves.iter().take(1).flat_map(|s| bars_of(*s).enumerate()) {
            let sign = bar.descendants().find(|n| n.has_tag_name("TimeSig"));
            if let Some((sign, (beats, unit))) = sign.and_then(|s| Some((s, time_of(s)?))) {
                let (own, shared) = stretch_of(sign);
                time = WHOLE * i64::from(beats) * shared / (i64::from(unit) * own);
            }
            self.piece.bars[i].length = bar.attribute("len").and_then(fraction).unwrap_or(time);
        }
        for staff in staves {
            for (i, bar) in bars_of(*staff).enumerate() {
                let info = &mut self.piece.bars[i];
                info.repeat_start |= child(bar, "startRepeat").is_some();
                if let Some(end) = child(bar, "endRepeat") {
                    info.repeat_end = Some(plain_text(end).parse().unwrap_or(2));
                }
                let breaks_after = children(bar, "LayoutBreak")
                    .any(|b| matches!(value(b, "subtype"), Some("line" | "page" | "section")));
                if let (true, Some(next)) = (breaks_after, self.piece.bars.get_mut(i + 1)) {
                    next.new_line = true;
                }
            }
        }
    }

    fn read_listed_slurs_and_endings(&mut self, staves: &[Node<'a, 'a>]) {
        for line in children(self.score, "SpannerMap").flat_map(|m| m.children()) {
            let ends = (value(line, "startElement"), value(line, "endElement"));
            let (Some(start), Some(end)) = ends else { continue };
            if line.has_tag_name("Slur") {
                self.slurs.push((start, end));
            } else if line.has_tag_name("Volta") {
                let is_start = |bar: Node| value(bar, "eid") == Some(start);
                let bar = staves.iter().find_map(|s| bars_of(*s).position(is_start));
                if let Some(bar) = bar {
                    self.read_ending(bar, line);
                }
            }
        }
    }

    /// Lines that the list gives by their times in the whole score.
    fn read_listed_lines(&mut self, staff: &mut StaffReader) {
        for line in children(self.score, "SpannerMap").flat_map(|m| m.children()) {
            let track = value(line, "track").and_then(|t| t.parse::<usize>().ok()).unwrap_or(0);
            let time = |name| value(line, name).and_then(fraction);
            let (Some(start), Some(length)) = (time("startTick"), time("ticks")) else { continue };
            if track / 4 == staff.index {
                let (start, end) = (self.place_at(start), self.place_at(start + length));
                self.read_line_between(staff, line.tag_name().name(), Some(line), start, end);
            }
        }
    }

    /// The bar at a time counted from the beginning.
    fn place_at(&self, mut time: i64) -> Place {
        for (i, bar) in self.piece.bars.iter().enumerate() {
            if time < bar.length {
                return (i, time);
            }
            time -= bar.length;
        }
        (self.piece.bars.len(), time)
    }

    fn read_groups(&mut self, first_staves: &[usize]) {
        let part_of = |staff: usize| first_staves.iter().rposition(|&first| first <= staff);
        let mut groups = Vec::new();
        let descriptions = children(self.score, "Part").flat_map(|p| children(p, "Staff"));
        for (index, staff) in descriptions.enumerate() {
            let line = value(staff, "barLineSpan").and_then(|s| s.parse::<i32>().ok()).unwrap_or(0);
            let joined_barlines = line > i32::from(self.old);
            let brackets = children(staff, "bracket")
                .map(|b| (b.attribute("type").unwrap_or("").to_string(), b.attribute("span").map(str::to_string)));
            let items = children(staff, "BracketItem").map(|b| {
                (value(b, "type").unwrap_or("Normal").to_string(), value(b, "span").map(str::to_string))
            });
            for (kind, span) in brackets.chain(items) {
                let symbol = match kind.as_str() {
                    "0" | "Normal" => "bracket",
                    "1" | "Brace" => "brace",
                    "2" | "Square" => "square",
                    "3" | "Line" => "line",
                    _ => continue,
                };
                let span: usize = span.and_then(|s| s.parse().ok()).unwrap_or(1);
                let (Some(first), Some(last)) = (part_of(index), part_of(index + span.max(1) - 1)) else {
                    continue;
                };
                // The staves of one part are joined anyway.
                if last > first {
                    groups.push(Group { first, last, symbol, joined_barlines });
                }
            }
        }
        self.piece.groups = groups;
    }

    // ---- Parts and staves ------------------------------------------------------------------

    fn read_part(&mut self, node: Node) -> Part {
        let instrument = child(node, "Instrument");
        let found = |holder: Option<Node>, name: &str| {
            let text = holder?.descendants().find(|n| n.has_tag_name(name)).map(plain_text)?;
            Some(text).filter(|t| !t.is_empty())
        };
        let name = found(instrument, "longName")
            .or_else(|| child(node, "trackName").map(plain_text).filter(|t| !t.is_empty()))
            .or_else(|| found(instrument, "trackName"))
            .unwrap_or_default();
        let channel = instrument.and_then(|i| child(i, "Channel"));
        let controller = |number: &str| {
            children(channel?, "controller")
                .find(|c| c.attribute("ctrl") == Some(number))
                .and_then(|c| c.attribute("value")?.parse::<u8>().ok())
        };
        let program = channel
            .and_then(|c| child(c, "program")?.attribute("value")?.parse::<u8>().ok())
            .unwrap_or(0)
            .min(127);
        Part {
            name,
            program,
            drums: instrument.is_some_and(|i| value(i, "useDrumset") == Some("1")),
            volume: controller("7"),
            pan: controller("10"),
            transposition: if self.concert { 0 } else { chromatic(instrument) },
            staves: Vec::new(),
        }
    }

    fn read_staff(
        &mut self,
        part: Node<'a, 'a>,
        description: Node,
        content: Node<'a, 'a>,
        number: usize,
        index: usize,
    ) -> Staff {
        let instrument = child(part, "Instrument");
        let drums = instrument.filter(|i| value(*i, "useDrumset") == Some("1")).map(|i| {
            let line = |d: Node| Some((d.attribute("pitch")?.parse().ok()?, value(d, "line")?.parse().ok()?));
            children(i, "Drum").filter_map(line).collect()
        });
        let kind = child(description, "StaffType").and_then(|t| t.attribute("group"));
        if kind == Some("tablature") {
            self.losses.add("tablature (now ordinary notes)");
        }
        let mut reader = StaffReader {
            index,
            transposition: if self.concert { 0 } else { chromatic(instrument) },
            drums,
            bars: Vec::new(),
            repeats: Vec::new(),
            octave_lines: Vec::new(),
            open: HashMap::new(),
            wedge_ends: Vec::new(),
            stretch: (1, 1),
        };
        // Places of MuseScore 2 are counted from the beginning.
        let mut bar_start = 0;
        for (i, bar) in bars_of(content).enumerate() {
            reader.bars.push(Bar::default());
            if self.old {
                self.read_old_bar(&mut reader, i, bar, bar_start);
            } else {
                self.read_bar(&mut reader, i, bar);
            }
            bar_start += self.piece.bars[i].length;
        }
        self.read_listed_lines(&mut reader);
        if reader.bars.first().is_some_and(|b| !has_clef_at_start(b)) {
            let clef = self.opening_clef(description, instrument, number);
            if let Some(first) = reader.bars.first_mut() {
                first.marks.insert(0, (0, Mark::Clef(clef)));
            }
        }
        self.write_out_repeats(&mut reader, content);
        for (bar, at, id) in std::mem::take(&mut reader.wedge_ends) {
            if let Some(bar) = reader.bars.get_mut(bar) {
                bar.marks.push((at, Mark::WedgeEnd { id }));
            }
        }
        for bar in &mut reader.bars {
            bar.marks.sort_by_key(|(at, mark)| (*at, mark_order(mark)));
        }
        for (start, end, octaves) in std::mem::take(&mut reader.octave_lines) {
            for (i, bar) in reader.bars.iter_mut().enumerate() {
                for event in bar.voices.iter_mut().flatten() {
                    if (start..end).contains(&(i, event.onset)) {
                        event.notes.iter_mut().filter(|n| !n.unpitched).for_each(|n| n.step += 7 * octaves);
                    }
                }
            }
        }
        use_three_voices(&mut reader.bars);
        Staff { bars: reader.bars }
    }

    fn opening_clef(&self, staff: Node, instrument: Option<Node>, number: usize) -> Clef {
        let for_staff = if self.concert { "defaultConcertClef" } else { "defaultTransposingClef" };
        let of_instrument = || {
            let number = (number + 1).to_string();
            let mut clefs = instrument?.children().filter(|n| n.has_tag_name("clef"));
            clefs.find(|c| c.attribute("staff").unwrap_or("1") == number).map(plain_text)
        };
        let name = child(staff, for_staff).or_else(|| child(staff, "defaultClef")).map(plain_text);
        name.or_else(of_instrument).map_or(Clef::TREBLE, |name| clef_named(&name))
    }

    /// Replaces signs to repeat one or more bars by the music of those bars.
    fn write_out_repeats(&mut self, reader: &mut StaffReader, content: Node) {
        // In a group of several bars, one has the sign, and all have their number in the group.
        let counts: Vec<Option<usize>> = bars_of(content)
            .map(|b| value(b, "measureRepeatCount").and_then(|c| c.parse().ok()))
            .collect();
        let size_at = |i: usize| reader.repeats.iter().find(|(bar, _)| *bar == i).map(|(_, size)| *size);
        let mut sources = Vec::new();
        for (i, count) in counts.iter().enumerate() {
            let size = match count {
                Some(count) => {
                    let start = (i + 1).saturating_sub(*count);
                    (start..start + 4).find_map(size_at)
                }
                None => size_at(i),
            };
            sources.extend(size.map(|size| (i, size)));
        }
        for (i, size) in sources {
            self.losses.add("signs for repeated bars (now written out)");
            let Some(source) = i.checked_sub(size) else { continue };
            if self.piece.bars[source].length != self.piece.bars[i].length {
                continue;
            }
            let mut voices = reader.bars[source].voices.clone();
            for event in voices.iter_mut().flatten() {
                event.slur_starts.clear();
                event.slur_ends.clear();
                event.lyrics.clear();
            }
            reader.bars[i].voices = voices;
        }
    }

    // ---- Bars ------------------------------------------------------------------------------

    fn read_bar(&mut self, staff: &mut StaffReader, bar: usize, node: Node) {
        for other in node.children().filter(Node::is_element) {
            self.read_bar_mark(staff, bar, other);
        }
        for (number, voice) in children(node, "voice").enumerate().take(4) {
            let mut state = VoiceState::default();
            for item in voice.children().filter(Node::is_element) {
                match item.tag_name().name() {
                    "location" => {
                        state.at += value(item, "fractions").and_then(fraction).unwrap_or(0);
                    }
                    "Tuplet" => {
                        let (actual, normal) = tuplet_ratio(item);
                        let (outer_actual, outer_normal) = state.tuplets.last().copied().unwrap_or((1, 1));
                        state.tuplets.push((actual * outer_actual, normal * outer_normal));
                    }
                    "endTuplet" => {
                        state.tuplets.pop();
                    }
                    _ => {
                        let ratio = state.tuplets.last().copied().unwrap_or((1, 1));
                        self.read_item(staff, bar, number, &mut state, ratio, item);
                    }
                }
            }
            self.finish_voice(staff, bar, number, state);
        }
    }

    fn read_old_bar(&mut self, staff: &mut StaffReader, bar: usize, node: Node, bar_start: i64) {
        let mut states: [VoiceState; 4] = Default::default();
        let mut tuplets: HashMap<String, (i64, i64)> = HashMap::new();
        let mut at = 0;
        for item in node.children().filter(Node::is_element) {
            match item.tag_name().name() {
                "tick" => {
                    let ticks = plain_text(item).parse::<i64>().unwrap_or(0);
                    at = ticks * (QUARTER / OLD_TICKS_PER_QUARTER) - bar_start;
                }
                "Tuplet" => {
                    let (actual, normal) = tuplet_ratio(item);
                    let outer = value(item, "Tuplet").and_then(|id| tuplets.get(id)).copied();
                    let (outer_actual, outer_normal) = outer.unwrap_or((1, 1));
                    let id = item.attribute("id").unwrap_or_default().to_string();
                    tuplets.insert(id, (actual * outer_actual, normal * outer_normal));
                }
                "endSpanner" => {
                    let open = item.attribute("id").and_then(|id| staff.open.remove(id));
                    self.end_line(staff, open, (bar, at));
                }
                "Chord" | "Rest" | "RepeatMeasure" => {
                    let track = value(item, "track").and_then(|t| t.parse::<usize>().ok()).unwrap_or(0);
                    let voice = track % 4;
                    let ratio = value(item, "Tuplet").and_then(|id| tuplets.get(id)).copied();
                    states[voice].at = at;
                    self.read_item(staff, bar, voice, &mut states[voice], ratio.unwrap_or((1, 1)), item);
                    at = states[voice].at;
                }
                _ => {
                    self.read_bar_mark(staff, bar, item);
                    let mut state = VoiceState { at, ..VoiceState::default() };
                    self.read_item(staff, bar, 0, &mut state, (1, 1), item);
                }
            }
        }
        for (voice, state) in states.into_iter().enumerate() {
            self.finish_voice(staff, bar, voice, state);
        }
    }

    fn finish_voice(&mut self, staff: &mut StaffReader, bar: usize, voice: usize, state: VoiceState) {
        let events = &mut staff.bars[bar].voices[voice];
        events.extend(state.before);
        events.extend(state.after);
        staff.bars[bar].fermata_at_end |= state.fermata;
    }

    /// Jumps and the signs they lead to, which are not inside a voice.
    fn read_bar_mark(&mut self, staff: &mut StaffReader, bar: usize, node: Node) {
        // Copies for other staves are linked to the one on the first staff.
        if staff.index > 0 && matches!(node.tag_name().name(), "Jump" | "Marker") {
            return;
        }
        let info = &mut self.piece.bars[bar];
        match node.tag_name().name() {
            "Jump" => match jump_of(node) {
                Some(mark) => info.flow.push((info.length, mark)),
                None => self.losses.add("unusual jumps"),
            },
            "Marker" => {
                let label = value(node, "label").unwrap_or_default().to_lowercase();
                let kind = value(node, "markerType").unwrap_or_default().to_lowercase();
                // Names of second signs, such as `segno2`, only tell them apart.
                let is = |name: &str| kind == name || label.starts_with(name);
                let mark = match () {
                    _ if is("codab") || is("varcoda") || is("codetta") || kind == "codasym" => FlowMark::Coda,
                    _ if is("segno") || is("varsegno") => FlowMark::Segno,
                    _ if is("fine") => FlowMark::Fine,
                    _ if is("coda") || is("tocoda") || is("dacoda") || is("dadblcoda") => FlowMark::ToCoda,
                    _ => {
                        self.losses.add("unusual jumps");
                        return;
                    }
                };
                info.flow.push((if mark.is_target() { 0 } else { info.length }, mark));
            }
            _ => {}
        }
    }

    /// Anything in a voice except tuplets and changes of place.
    fn read_item(
        &mut self,
        staff: &mut StaffReader,
        bar: usize,
        voice: usize,
        state: &mut VoiceState,
        ratio: (i64, i64),
        node: Node,
    ) {
        let at = state.at;
        let length = self.piece.bars[bar].length;
        let hidden = value(node, "visible") == Some("0");
        // Copies of a mark for all staves are linked to the one on the first staff.
        let is_copy = staff.index > 0
            && ["linkedTo", "linked"].iter().any(|t| child(node, t).is_some());
        let mut mark = |mark: Mark| staff.bars[bar].marks.push((at, mark));
        match node.tag_name().name() {
            "Chord" => self.read_chord(staff, bar, voice, state, ratio, node),
            "Rest" => self.read_rest(staff, bar, voice, state, ratio, node),
            "Clef" => {
                let name = if self.concert { "concertClefType" } else { "transposingClefType" };
                let name = value(node, name).or_else(|| value(node, "concertClefType"));
                if let Some(name) = name.or_else(|| value(node, "subtype")) {
                    mark(Mark::Clef(clef_named(name)));
                }
            }
            "KeySig" => {
                let named = ["concertKey", "accidental"].into_iter().find_map(|n| value(node, n));
                let written = value(node, "actualKey").filter(|_| !self.concert).or(named);
                let fifths = written.and_then(|k| k.parse().ok()).unwrap_or(0);
                if value(node, "custom") == Some("1") && child(node, "CustDef").is_some() {
                    self.losses.add("custom key signatures");
                }
                mark(Mark::Key(fifths));
            }
            "TimeSig" => {
                if let Some((beats, unit)) = time_of(node) {
                    let symbol = match value(node, "subtype") {
                        Some("1") => Some("common"),
                        Some("2") => Some("cut"),
                        _ => None,
                    };
                    mark(Mark::Time { beats, unit, symbol });
                }
                staff.stretch = stretch_of(node);
                if staff.stretch.0 != staff.stretch.1 {
                    self.losses.add("time signatures that only one staff has");
                }
            }
            "BarLine" => self.read_barline(staff, bar, at, node),
            "Dynamic" if hidden => self.losses.add("hidden dynamics"),
            "Dynamic" => match value(node, "subtype").unwrap_or_default() {
                name if is_dynamic(name) => mark(Mark::Dynamic(name.to_string())),
                _ => {
                    let text = child(node, "text").map(plain_text).unwrap_or_default();
                    if text.is_empty() {
                        self.losses.add("special dynamics (sfz, fp)");
                    } else {
                        mark(Mark::Words { text, below: true });
                    }
                }
            },
            "Tempo" if !is_copy => {
                let quarters = value(node, "tempo").and_then(|t| t.parse::<f64>().ok()).unwrap_or(2.0);
                let words = child(node, "text").map(tempo_words).unwrap_or_default();
                let quarters_per_minute = 60.0 * quarters;
                mark(Mark::Tempo { quarters_per_minute, words, hidden });
            }
            "RehearsalMark" if !is_copy => {
                let text = child(node, "text").map(plain_text).unwrap_or_default();
                if !text.is_empty() {
                    mark(Mark::Rehearsal(text));
                }
            }
            "StaffText" | "SystemText" | "Expression" | "PlayTechAnnotation" | "Sticking"
            | "InstrumentChange" | "Text"
                if !is_copy =>
            {
                if node.has_tag_name("InstrumentChange") {
                    self.losses.add("changes of instrument");
                }
                let text = child(node, "text").map(plain_text).unwrap_or_default();
                if !text.is_empty() && !hidden {
                    mark(Mark::Words { text, below: is_below(node) });
                }
            }
            "Fermata" => state.fermata = true,
            "HairPin" => {
                let id = self.start_wedge(staff, (bar, at), node);
                let line = node.attribute("id").unwrap_or_default().to_string();
                staff.open.insert(line, OpenLine::Wedge(id));
            }
            "Ottava" => {
                let line = node.attribute("id").unwrap_or_default().to_string();
                staff.open.insert(line, OpenLine::Octave((bar, at), self.octaves_of(node)));
            }
            "Volta" => self.read_ending(bar, node),
            "Spanner" => self.read_line(staff, (bar, at), node),
            "MeasureRepeat" => {
                let size = value(node, "subtype").and_then(|s| s.parse().ok()).unwrap_or(1);
                staff.repeats.push((bar, size));
                state.at = length;
            }
            "RepeatMeasure" => {
                staff.repeats.push((bar, 1));
                state.at = length;
            }
            "Breath" => self.losses.add("breath marks"),
            "Harmony" => self.losses.add("chord symbols"),
            "FretDiagram" => self.losses.add("fretboard diagrams"),
            "FiguredBass" => self.losses.add("figured bass"),
            "Pedal" => self.losses.add("pedal marks"),
            "Trill" => self.losses.add("ornaments"),
            "TextLine" => self.losses.add("lines with text"),
            "HarpPedalDiagram" | "StringTunings" | "Capo" | "TremoloBar" | "Symbol" | "Image"
            | "Ambitus" => self.losses.add("diagrams, pictures and special signs"),
            _ => {}
        }
    }

    fn read_barline(&mut self, staff: &mut StaffReader, bar: usize, at: i64, node: Node) {
        let fermata = children(node, "Articulation")
            .any(|a| value(a, "subtype").is_some_and(|s| s.to_lowercase().contains("fermata")));
        staff.bars[bar].fermata_at_end |= fermata;
        let style = match value(node, "subtype").unwrap_or("normal") {
            "double" | "1" => "light-light",
            "end" | "5" => "light-heavy",
            "dashed" | "broken" | "4" => "dashed",
            "dotted" => "dotted",
            "heavy" => "heavy",
            "double-heavy" => "heavy-heavy",
            "reverse-end" => "heavy-light",
            _ => return,
        };
        if at >= self.piece.bars[bar].length {
            staff.bars[bar].closing = Some(style);
        } else if at > 0 {
            self.losses.add("barlines inside a bar");
        }
    }

    // ---- Lines -----------------------------------------------------------------------------

    /// A line of MuseScore 3 or 4, which is written at both of its ends.
    fn read_line(&mut self, staff: &mut StaffReader, place: Place, node: Node) {
        let Some(next) = child(node, "next") else { return };
        let end = moved(place, child(next, "location"));
        let kind = node.attribute("type").unwrap_or_default();
        self.read_line_between(staff, kind, child(node, kind), place, end);
    }

    fn read_line_between(
        &mut self,
        staff: &mut StaffReader,
        kind: &str,
        line: Option<Node>,
        place: Place,
        end: Place,
    ) {
        if place.0 >= staff.bars.len() {
            return;
        }
        match kind {
            "HairPin" => {
                let id = line.map(|line| self.start_wedge(staff, place, line));
                self.end_line(staff, id.map(OpenLine::Wedge), end);
            }
            "Ottava" => {
                let octaves = line.map_or(0, |line| self.octaves_of(line));
                staff.octave_lines.push((place, end, octaves));
            }
            "Volta" => {
                if let Some(line) = line {
                    self.read_ending(place.0, line);
                }
            }
            "Pedal" => self.losses.add("pedal marks"),
            "Trill" | "Vibrato" => self.losses.add("ornaments"),
            "GradualTempoChange" => {
                let text = line.and_then(|l| child(l, "beginText")).map(plain_text).unwrap_or_default();
                let named = line.and_then(|l| value(l, "tempoChangeType")).unwrap_or_default();
                let text = if text.is_empty() { named.to_string() } else { text };
                if !text.is_empty() {
                    staff.bars[place.0].marks.push((place.1, Mark::Words { text, below: false }));
                }
                self.losses.add("gradual tempo changes (now only words)");
            }
            "TextLine" | "BoxLine" => {
                let text = line.and_then(|l| child(l, "beginText")).map(plain_text).unwrap_or_default();
                if !text.is_empty() {
                    let below = line.is_some_and(|l| value(l, "placement") == Some("below"));
                    staff.bars[place.0].marks.push((place.1, Mark::Words { text, below }));
                }
                self.losses.add("lines with text");
            }
            "LetRing" | "PalmMute" | "WhammyBar" | "HammerOnPullOff" | "Rasgueado" | "HarmonicMark"
            | "PickScrape" => self.losses.add("guitar techniques"),
            _ => {}
        }
    }

    fn start_wedge(&mut self, staff: &mut StaffReader, (bar, at): Place, node: Node) -> usize {
        let id = self.next_wedge;
        self.next_wedge += 1;
        let crescendo = !matches!(value(node, "subtype"), Some("1" | "3"));
        staff.bars[bar].marks.push((at, Mark::WedgeStart { id, crescendo }));
        id
    }

    /// Ends a hairpin or an octave line.
    fn end_line(&mut self, staff: &mut StaffReader, line: Option<OpenLine>, (bar, at): Place) {
        match line {
            Some(OpenLine::Wedge(id)) => {
                // Up to a barline means up to the end of the bar before it.
                let to_barline = at <= 0 && bar > 0;
                let bar = if to_barline { bar - 1 } else { bar };
                let Some(info) = self.piece.bars.get(bar) else { return };
                staff.wedge_ends.push((bar, if to_barline { info.length } else { at }, id));
            }
            Some(OpenLine::Octave(start, octaves)) => staff.octave_lines.push((start, (bar, at), octaves)),
            None => {}
        }
    }

    fn octaves_of(&mut self, node: Node) -> i32 {
        self.losses.add("octave lines (the notes are now written where they sound)");
        match value(node, "subtype").unwrap_or_default() {
            "0" | "8va" => 1,
            "1" | "8vb" => -1,
            "2" | "15ma" => 2,
            "3" | "15mb" => -2,
            "4" | "22ma" => 3,
            "5" | "22mb" => -3,
            _ => 0,
        }
    }

    fn read_ending(&mut self, bar: usize, node: Node) {
        let numbers: String = value(node, "endings").unwrap_or_default().split_whitespace().collect();
        if !numbers.is_empty() {
            self.piece.bars[bar].ending = Some(numbers);
        }
    }

    // ---- Notes -----------------------------------------------------------------------------

    fn read_rest(
        &mut self,
        staff: &mut StaffReader,
        bar: usize,
        voice: usize,
        state: &mut VoiceState,
        ratio: (i64, i64),
        node: Node,
    ) {
        let mut event = self.timed(staff, state.at, ratio, node);
        if value(node, "durationType") == Some("measure") {
            event.length = "";
            event.ticks = child(node, "duration").and_then(length_of).unwrap_or(self.piece.bars[bar].length);
        }
        event.hidden = value(node, "visible") == Some("0");
        event.fermata = std::mem::take(&mut state.fermata) || has_old_fermata(node);
        if child(node, "Lyrics").is_some() {
            self.losses.add("lyrics on rests");
        }
        state.at += event.ticks;
        staff.bars[bar].voices[voice].push(event);
    }

    /// The written and real length of a note or rest.
    fn timed(&mut self, staff: &StaffReader, onset: i64, ratio: (i64, i64), node: Node) -> Event {
        let (actual, normal) = reduced(ratio.0 * staff.stretch.0, ratio.1 * staff.stretch.1);
        let mut length = value(node, "durationType")
            .and_then(|name| LENGTHS.iter().position(|(known, _)| *known == name))
            .unwrap_or(LENGTHS.len() - 1);
        let dots = value(node, "dots").and_then(|d| d.parse::<usize>().ok()).unwrap_or(0).min(4);
        let dotted = |length: usize| {
            let plain = LENGTHS[length].1;
            2 * plain - (plain >> dots)
        };
        // Both notes of a tremolo are written as long as the two together.
        if let Some(real) = child(node, "duration").and_then(length_of) {
            if real * 2 == dotted(length) && length + 1 < LENGTHS.len() {
                length += 1;
            }
        }
        Event {
            onset,
            ticks: dotted(length) * normal / actual,
            length: LENGTHS[length].0,
            dots,
            ratio: (actual, normal),
            ..Event::default()
        }
    }

    fn read_chord(
        &mut self,
        staff: &mut StaffReader,
        bar: usize,
        voice: usize,
        state: &mut VoiceState,
        ratio: (i64, i64),
        node: Node,
    ) {
        let grace = node.children().find_map(|n| match n.tag_name().name() {
            "acciaccatura" | "appoggiatura" | "grace4" | "grace16" | "grace32" => Some(false),
            "grace8after" | "grace16after" | "grace32after" => Some(true),
            _ => None,
        });
        if child(node, "acciaccatura").is_some() {
            self.losses.add("slashes through grace notes");
        }
        let mut event = self.timed(staff, state.at, ratio, node);
        event.grace = grace.is_some();
        if event.grace {
            event.ticks = 0;
        }
        event.beam = match value(node, "BeamMode").unwrap_or_default() {
            "begin" => BeamMode::Break,
            "mid" | "end" => BeamMode::Join,
            "no" => BeamMode::Flag,
            _ => BeamMode::Auto,
        };
        event.stem = match value(node, "StemDirection").unwrap_or_default() {
            "up" => StemMode::Up,
            "down" => StemMode::Down,
            _ => StemMode::Auto,
        };
        if !event.grace {
            event.fermata = std::mem::take(&mut state.fermata) || has_old_fermata(node);
        }
        if value(node, "staffMove").is_some_and(|m| m != "0") {
            self.losses.add("notes moved to another staff (now on their own)");
        }
        let notes: Vec<Node> = children(node, "Note").collect();
        let is_small = |n: &Node| value(*n, "small") == Some("1");
        let silent = notes.iter().any(|n| value(*n, "play") == Some("0"));
        match is_small(&node) || notes.iter().any(is_small) {
            _ if event.grace => {}
            true if silent => event.cue = true,
            true => self.losses.add("small notes"),
            false if silent => self.losses.add("notes that are not played"),
            false => {}
        }
        event.notes = notes.iter().map(|n| self.read_note(staff, *n)).collect();
        self.read_chord_marks(staff, (bar, state.at), voice, &mut event, node);

        match grace {
            Some(false) => state.before.push(event),
            Some(true) => state.after.push(event),
            None => {
                let events = &mut staff.bars[bar].voices[voice];
                events.append(&mut state.before);
                state.at += event.ticks;
                events.push(event);
                let end = state.at;
                events.extend(state.after.drain(..).map(|e| Event { onset: end, ..e }));
            }
        }
    }

    /// Articulations, lyrics and slurs.
    fn read_chord_marks(
        &mut self,
        staff: &StaffReader,
        place: Place,
        voice: usize,
        event: &mut Event,
        node: Node,
    ) {
        if let Some(id) = value(node, "eid") {
            let name = |(start, end): &(&str, &str)| format!("{start}-{end}");
            event.slur_starts.extend(self.slurs.iter().filter(|(start, _)| *start == id).map(name));
            event.slur_ends.extend(self.slurs.iter().filter(|(_, end)| *end == id).map(name));
        }
        for other in node.children().filter(Node::is_element) {
            match other.tag_name().name() {
                "Articulation" => {
                    let name = value(other, "subtype").unwrap_or_default();
                    if !name.to_lowercase().contains("fermata") {
                        let known = articulations_of(name);
                        if known.is_empty() {
                            self.losses.add(if is_ornament(name) {
                                "ornaments"
                            } else {
                                "bowing, mute and other playing signs"
                            });
                        }
                        event.articulations.extend(known);
                    }
                }
                "Lyrics" => {
                    let text = child(other, "text").map(plain_text).unwrap_or_default();
                    let verse = value(other, "no").and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
                    let syllabic = match value(other, "syllabic") {
                        Some("begin") => "begin",
                        Some("middle") => "middle",
                        Some("end") => "end",
                        _ => "single",
                    };
                    if !text.is_empty() {
                        event.lyrics.push(Syllable { verse: verse + 1, text, syllabic });
                    }
                }
                // MuseScore 2: both ends have the slur's number.
                "Slur" => {
                    let id = other.attribute("id").unwrap_or_default().to_string();
                    match other.attribute("type") {
                        Some("start") => event.slur_starts.push(id),
                        _ => event.slur_ends.push(id),
                    }
                }
                "Spanner" if other.attribute("type") == Some("Slur") => {
                    let here = (staff.index, voice, place);
                    let towards = |end: &str| {
                        let location = child(child(other, end)?, "location");
                        let steps = |name| {
                            let text = location.and_then(|l| value(l, name));
                            text.and_then(|t| t.parse::<i64>().ok()).unwrap_or(0)
                        };
                        let staff = staff.index as i64 + steps("staves");
                        Some((staff, voice as i64 + steps("voices"), moved(place, location)))
                    };
                    // Named after the places of both ends, which each end knows.
                    if let Some(end) = towards("next") {
                        event.slur_starts.push(format!("{here:?}-{end:?}"));
                    }
                    if let Some(start) = towards("prev") {
                        event.slur_ends.push(format!("{start:?}-{here:?}"));
                    }
                }
                "Arpeggio" => self.losses.add("arpeggios"),
                "Tremolo" | "TremoloSingleChord" | "TremoloTwoChord" => self.losses.add("tremolos"),
                "Ornament" => self.losses.add("ornaments"),
                "ChordLine" => self.losses.add("falls, doits and slides"),
                "Tapping" => self.losses.add("guitar techniques"),
                _ => {}
            }
        }
    }

    fn read_note(&mut self, staff: &StaffReader, node: Node) -> Note {
        for other in node.children().filter(Node::is_element) {
            match other.tag_name().name() {
                "head" if !matches!(plain_text(other).as_str(), "" | "0" | "normal") => {
                    self.losses.add("special noteheads")
                }
                "Fingering" => self.losses.add("fingerings"),
                "Bend" | "GuitarBend" => self.losses.add("guitar techniques"),
                "ChordLine" => self.losses.add("falls, doits and slides"),
                "Glissando" => self.losses.add("glissandos and slides"),
                "LaissezVib" | "PartialTie" => self.losses.add("ties that lead to no note"),
                "visible" if plain_text(other) == "0" => self.losses.add("hidden notes (now visible)"),
                "Spanner" if child(other, "next").is_some() => match other.attribute("type") {
                    Some("Glissando") => self.losses.add("glissandos and slides"),
                    Some("GuitarBend") => self.losses.add("guitar techniques"),
                    _ => {}
                },
                _ => {}
            }
        }
        let number = |name| value(node, name).and_then(|n| n.parse::<i32>().ok());
        let tie = value(node, "eid").is_some_and(|id| self.tied.contains(id))
            || child(node, "Tie").is_some_and(|t| child(t, "startElement").is_none())
            || children(node, "Spanner")
                .any(|s| s.attribute("type") == Some("Tie") && child(s, "next").is_some());
        let sounding = number("pitch").unwrap_or(60);
        let accidental = child(node, "Accidental").and_then(|a| value(a, "subtype")).and_then(|name| {
            let known = accidental_named(name);
            if known.is_none() {
                self.losses.add("quarter-tone and other special accidentals");
            }
            known
        });

        if let Some(drums) = &staff.drums {
            // The top line, F5, is line 0, and they go down from there.
            let line = number("fixedLine").or_else(|| drums.get(&sounding).copied()).unwrap_or(4);
            self.losses.add("which drum each note plays");
            return Note { step: 5 * 7 + 3 - line, alter: 0, accidental: None, tie, unpitched: true };
        }
        // Spelled on the circle of fifths, where C is 14.
        let concert = number("tpc").unwrap_or(14);
        let fifths = if self.concert { concert } else { number("tpc2").unwrap_or(concert) };
        let letter = [3, 0, 4, 1, 5, 2, 6][(fifths + 1).rem_euclid(7) as usize];
        let alter = (fifths + 1).div_euclid(7) - 2;
        let written = sounding - staff.transposition;
        let natural = written - alter;
        Note { step: natural.div_euclid(12) * 7 - 7 + letter, alter, accidental, tie, unpitched: false }
    }
}

// ---- Values ----------------------------------------------------------------------------------

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.has_tag_name(name))
}

fn children<'a: 'i, 'i>(node: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(move |n| n.has_tag_name(name))
}

/// The trimmed text of a child, if there is one.
fn value<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(node, name).map(|n| n.text().unwrap_or_default().trim())
}

/// The bars of a staff. A rest over several bars is written in addition to the bars it stands for.
fn bars_of<'a: 'i, 'i>(staff: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    children(staff, "Measure").filter(|m| child(*m, "multiMeasureRest").is_none())
}

/// Text without its formatting, with signs as characters.
fn plain_text(node: Node) -> String {
    let mut out = String::new();
    for part in node.descendants().filter(Node::is_text) {
        let text = part.text().unwrap_or_default();
        if part.parent().is_some_and(|p| p.has_tag_name("sym")) {
            out.push_str(match text.trim() {
                "accidentalFlat" => "\u{266d}",
                "accidentalSharp" => "\u{266f}",
                "accidentalNatural" => "\u{266e}",
                "space" => " ",
                _ => "",
            });
        } else {
            // Signs of music fonts mean nothing in a text font.
            out.extend(text.chars().filter(|c| !('\u{e000}'..='\u{f8ff}').contains(c)));
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The words of a tempo mark, without "♩ = 120", which is written from its number.
fn tempo_words(node: Node) -> String {
    let is_note = |c: char| {
        ('\u{e000}'..='\u{f8ff}').contains(&c) || ('\u{1d100}'..='\u{1d1ff}').contains(&c) || "♩♪♫♬".contains(c)
    };
    let mut before = String::new();
    for part in node.descendants().filter(Node::is_text) {
        let text = part.text().unwrap_or_default();
        let is_sign = part.parent().is_some_and(|p| p.has_tag_name("sym"));
        if is_sign && text.trim().starts_with("met") {
            break;
        }
        if let Some(end) = text.find(|c| is_note(c) || c == '=') {
            before.push_str(&text[..end]);
            break;
        }
        if !is_sign {
            before.push_str(text);
        }
    }
    let words = before.split_whitespace().collect::<Vec<_>>().join(" ");
    words.trim_end_matches(|c: char| c.is_whitespace() || "([".contains(c)).to_string()
}

/// A fraction of a whole note, such as `3/4`.
fn fraction(text: &str) -> Option<i64> {
    let (above, below) = text.trim().split_once('/')?;
    let (above, below): (i64, i64) = (above.trim().parse().ok()?, below.trim().parse().ok()?);
    (below > 0 && above.abs() < 10_000).then(|| WHOLE * above / below)
}

/// A `<duration>`: `3/4` as text, or as attributes in MuseScore 2.
fn length_of(node: Node) -> Option<i64> {
    let old = || Some(format!("{}/{}", node.attribute("z")?, node.attribute("n")?));
    fraction(&old().unwrap_or_else(|| plain_text(node))).filter(|t| *t > 0)
}

/// The place that a `<location>` leads to.
fn moved((bar, at): Place, location: Option<Node>) -> Place {
    let bars = location.and_then(|l| value(l, "measures")).and_then(|m| m.parse::<i64>().ok());
    let time = location.and_then(|l| value(l, "fractions")).and_then(fraction);
    ((bar as i64 + bars.unwrap_or(0)).max(0) as usize, at + time.unwrap_or(0))
}

fn time_of(node: Node) -> Option<(u32, u32)> {
    let number = |name| value(node, name)?.parse::<u32>().ok().filter(|n| (1..=255).contains(n));
    Some((number("sigN")?, number("sigD")?))
}

/// How many beats a staff with its own time signature has in the time of how many others.
fn stretch_of(sign: Node) -> (i64, i64) {
    let number = |name| value(sign, name).and_then(|n| n.parse().ok()).filter(|n| (1..=1000).contains(n));
    (number("stretchN").unwrap_or(1), number("stretchD").unwrap_or(1))
}

fn tuplet_ratio(node: Node) -> (i64, i64) {
    let number = |name| value(node, name).and_then(|n| n.parse::<i64>().ok());
    let valid = |n: &i64| (1..=1000).contains(n);
    (
        number("actualNotes").filter(valid).unwrap_or(1),
        number("normalNotes").filter(valid).unwrap_or(1),
    )
}

fn reduced(a: i64, b: i64) -> (i64, i64) {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    // Plain tuplets keep their own numbers, such as 6 in the time of 4.
    if b == 0 || a == b { (1, 1) } else if a.max(b) > 100 { (a / x, b / x) } else { (a, b) }
}

fn chromatic(instrument: Option<Node>) -> i32 {
    let semitones = instrument.and_then(|i| value(i, "transposeChromatic")?.parse().ok());
    semitones.unwrap_or(0)
}

fn clef_named(name: &str) -> Clef {
    let name = name.to_lowercase();
    if name.starts_with("perc") {
        return Clef { sign: "percussion", line: 3, octave: 0 };
    }
    // Guitars sound an octave lower than written.
    if name.starts_with("tab") {
        return Clef { octave: -1, ..Clef::TREBLE };
    }
    let octave = [("8va", 1), ("8vb", -1), ("15ma", 2), ("15mb", -2), ("22ma", 3), ("22mb", -3)]
        .into_iter()
        .find(|(sign, _)| name.contains(sign))
        .map_or(0, |(_, octave)| octave);
    let (sign, usual) = match name.chars().next() {
        Some('f') => ("F", 4),
        Some('c') => ("C", 3),
        _ => ("G", 2),
    };
    let line = name.chars().nth(1).and_then(|c| c.to_digit(10)).filter(|line| (1..=5).contains(line));
    let is_octave = name[1..].starts_with("15");
    Clef { sign, line: line.filter(|_| !is_octave).unwrap_or(usual) as u8, octave }
}

/// Moves the fourth voice into a place that is free in the same bar. The app has three voices on a
/// staff, and few scores have four at the same time. Where one does, all stay as they are.
fn use_three_voices(bars: &mut [Bar]) {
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

fn has_clef_at_start(bar: &Bar) -> bool {
    bar.marks.iter().any(|(at, mark)| *at == 0 && matches!(mark, Mark::Clef(_)))
}

/// The usual order of signs at one place.
fn mark_order(mark: &Mark) -> u8 {
    match mark {
        Mark::Clef(_) => 0,
        Mark::Key(_) => 1,
        Mark::Time { .. } => 2,
        Mark::WedgeEnd { .. } => 3,
        _ => 4,
    }
}

fn is_below(node: Node) -> bool {
    match value(node, "placement") {
        Some(placement) => placement == "below",
        None => {
            let style = value(node, "style").unwrap_or_default().to_lowercase();
            let height = child(node, "pos").and_then(|p| p.attribute("y")?.parse::<f32>().ok());
            // Counted from the top line, in staff spaces
            height.map_or(node.has_tag_name("Expression") || style == "expression", |y| y > 4.0)
        }
    }
}

fn is_dynamic(name: &str) -> bool {
    matches!(
        name,
        "pppppp" | "ppppp" | "pppp" | "ppp" | "pp" | "p" | "mp" | "mf" | "f" | "ff" | "fff" | "ffff"
            | "fffff" | "ffffff" | "sf" | "sfz" | "sff" | "sffz" | "sfp" | "sfpp" | "fp" | "rf" | "rfz"
            | "fz" | "pf" | "n"
    )
}

/// Where a jump leads and how far the music then goes.
fn jump_of(node: Node) -> Option<FlowMark> {
    let target = value(node, "jumpTo").unwrap_or_default().to_lowercase();
    let until = value(node, "playUntil").unwrap_or_default().to_lowercase();
    let pick = |plain, fine, coda| match () {
        _ if until.contains("coda") => coda,
        _ if until.contains("fine") => fine,
        _ => plain,
    };
    if target == "start" {
        Some(pick(FlowMark::DaCapo, FlowMark::DaCapoAlFine, FlowMark::DaCapoAlCoda))
    } else if target.contains("segno") {
        Some(pick(FlowMark::DalSegno, FlowMark::DalSegnoAlFine, FlowMark::DalSegnoAlCoda))
    } else {
        None
    }
}

/// MuseScore 2 has fermatas among the articulations.
fn has_old_fermata(node: Node) -> bool {
    let is_fermata = |a: Node| value(a, "subtype").is_some_and(|s| s.to_lowercase().contains("fermata"));
    children(node, "Articulation").any(is_fermata)
}

fn is_ornament(name: &str) -> bool {
    let name = name.to_lowercase();
    ["ornament", "mordent", "prall", "turn", "trill", "schleifer"].iter().any(|n| name.contains(n))
}

/// The articulations in a sign, such as an accent with a dot.
fn articulations_of(name: &str) -> Vec<&'static str> {
    // MuseScore 2 calls an accent "sforzato".
    let name = if name == "sforzato" { "accent".to_string() } else { name.to_lowercase() };
    let known = [
        ("staccatissimo", "staccatissimo"),
        ("staccato", "staccato"),
        ("tenuto", "tenuto"),
        ("portato", "detached-legato"),
        ("accent", "accent"),
        ("marcato", "strong-accent"),
    ];
    known.into_iter().filter(|(sign, _)| name.contains(sign)).map(|(_, name)| name).collect()
}

fn accidental_named(name: &str) -> Option<&'static str> {
    Some(match name {
        "accidentalSharp" | "sharp" => "sharp",
        "accidentalFlat" | "flat" => "flat",
        "accidentalNatural" | "natural" => "natural",
        "accidentalDoubleSharp" | "double sharp" | "accidentalSharpSharp" => "double-sharp",
        "accidentalDoubleFlat" | "double flat" => "flat-flat",
        "accidentalNaturalFlat" => "natural-flat",
        "accidentalNaturalSharp" => "natural-sharp",
        _ => return None,
    })
}
