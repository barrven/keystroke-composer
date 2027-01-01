//! Finale files from version 2014 on (`.musx`).
//!
//! Such a file is a zip file with one scrambled and packed XML document in it. The XML holds
//! Finale's own tables: each record has a tag and one or two numbers (here its *key*). Measures,
//! staves and expressions are in `others`, what belongs to a note or to a staff in a measure is in
//! `details`, and the notes are in `entries`, each with the number of the next one. Text is in
//! `texts`. Records with a `part` are changes for a printed part; they are left out.
//!
//! Time is in EDUs, 1024 to a quarter note. Pitch is a distance in steps from the keynote, and an
//! alteration on top of the key signature, both before transposition.
//!
//! The format isn't documented. What is known here about it comes from two open source projects
//! with the MIT license: musxdom (© Robert Patterson) and musx2mxl (© joris-vaneyghen), from which
//! the unscrambling and the instrument table (`finale_instruments.txt`) are derived. Their license is
//! in `FINALE_LICENSES.txt`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Cursor, Read};

use flate2::read::GzDecoder;
use roxmltree::{Document, Node};

use super::piece::{
    is_dynamic, mark_order, reduced, use_three_voices, Bar, BarInfo, Clef, Event, Group, Losses, Mark,
    Note, Part, Piece, Staff, Syllable, LENGTHS, QUARTER,
};
use super::{child, children, read_entry, value, Zip, MAX_UNPACKED_BYTES};
use crate::jumps::FlowMark;
use crate::model::StemMode;

const QUARTER_EDUS: i64 = 1024;
const WHOLE_EDUS: i64 = 4 * QUARTER_EDUS;
/// Stands for "to the end" in lists of measures and staves.
const LAST: usize = 32767;

pub(super) fn read(bytes: &[u8], losses: &mut Losses) -> Result<Piece, String> {
    let mut zip = Zip::new(Cursor::new(bytes)).map_err(|_| "This is not a Finale file".to_string())?;
    let mut data = read_entry(&mut zip, "score.dat")?;
    unscramble(&mut data);
    let mut xml = Vec::new();
    GzDecoder::new(data.as_slice())
        .take(MAX_UNPACKED_BYTES + 1)
        .read_to_end(&mut xml)
        .map_err(|_| "This Finale file is damaged".to_string())?;
    if xml.len() as u64 > MAX_UNPACKED_BYTES {
        return Err("The file is too large to open".to_string());
    }
    read_xml(&String::from_utf8_lossy(&xml), losses)
}

/// Undoes the scrambling of `score.dat`: each byte is combined with one of a fixed sequence of
/// random numbers, which starts again every 128 KiB.
pub(super) fn unscramble(data: &mut [u8]) {
    for chunk in data.chunks_mut(0x20000) {
        let mut state: u32 = 0x2800_6d45;
        for byte in chunk {
            state = state.wrapping_mul(0x41c6_4e6d).wrapping_add(0x3039);
            let upper = state >> 16;
            *byte ^= (upper + upper / 255) as u8;
        }
    }
}

pub(super) fn read_xml(text: &str, losses: &mut Losses) -> Result<Piece, String> {
    let doc = Document::parse(text.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("Not a readable Finale file: {e}"))?;
    let root = doc.root_element();
    if !root.has_tag_name("finale") {
        return Err("This is not a Finale file".to_string());
    }
    let reader = Reader::new(root, losses);
    if reader.staves.is_empty() || reader.bar_count() == 0 {
        return Err("This Finale file has no score in it".to_string());
    }
    Ok(reader.read())
}

/// A bar, and a time in it.
type Place = (usize, i64);

type Key = (usize, usize);

struct Reader<'a, 'l> {
    root: Node<'a, 'a>,
    records: HashMap<&'a str, BTreeMap<Key, Vec<Node<'a, 'a>>>>,
    entries: HashMap<usize, Node<'a, 'a>>,
    /// Raw texts by kind and number.
    texts: HashMap<(&'a str, usize), &'a str>,
    fonts: HashMap<usize, &'a str>,
    clefs: HashMap<usize, Clef>,
    syllables: HashMap<(&'a str, usize), Vec<Syllable>>,
    verses: Vec<(&'a str, usize)>,
    /// Finale's numbers of the staves, from the top.
    staves: Vec<usize>,
    bars: Vec<BarTimes>,
    /// Where each entry went: staff, bar, voice and place in the voice.
    places: HashMap<usize, (usize, usize, usize, usize)>,
    /// What a pickup bar leaves out at its start, in ticks.
    left_out: i64,
    losses: &'l mut Losses,
}

/// The time signature and key of a measure.
#[derive(Debug, Clone, Copy, Default)]
struct BarTimes {
    /// In EDUs
    length: i64,
    shown: (u32, u32, Option<&'static str>),
    key: KeySignature,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct KeySignature {
    fifths: i32,
    minor: bool,
}

impl KeySignature {
    /// The keynote, in steps above C.
    fn keynote(self) -> i32 {
        (4 * self.fifths + if self.minor { 5 } else { 0 }).rem_euclid(7)
    }

    /// What the key signature does to a step.
    fn alteration(self, step: i32) -> i32 {
        // Sharps come in the order F C G D A E B.
        let place = [1, 3, 5, 0, 2, 4, 6][step.rem_euclid(7) as usize];
        (self.fifths + 6 - place).div_euclid(7)
    }
}

/// How the notes of a staff are written, compared to what they sound like.
#[derive(Debug, Clone, Copy, Default)]
struct Transposition {
    /// Steps up
    steps: i32,
    /// Semitones up
    semitones: i32,
    /// How many fifths the key signature goes up. `None` if it stays.
    fifths: Option<i32>,
    /// Seven sharps become five flats, and the other way around.
    simplify: bool,
}

struct StaffInfo<'a> {
    index: usize,
    number: usize,
    spec: Option<Node<'a, 'a>>,
    transposition: Transposition,
    has_key: bool,
    own_time: bool,
    drums: Option<HashMap<usize, i32>>,
    fixed_clef: Option<Clef>,
}

/// A tuplet that is open, in units of 1/`QUARTER` EDU.
struct Tuplet {
    left: i64,
    /// Written and real length
    ratio: (i64, i64),
    /// The same as numbers of notes, such as 6 in the time of 4
    counts: (i64, i64),
}

/// One of the two lines of notes that a layer can have.
#[derive(Default)]
struct Line {
    /// In units of 1/`QUARTER` EDU
    at: i64,
    tuplets: Vec<Tuplet>,
    events: Vec<(usize, Event)>,
    breaks: Vec<bool>,
}

fn number<T: std::str::FromStr>(node: Node, name: &str) -> Option<T> {
    value(node, name)?.parse().ok()
}

fn has(node: Node, name: &str) -> bool {
    child(node, name).is_some()
}

/// EDUs as ticks
fn ticks(edus: i64) -> i64 {
    edus.clamp(-1 << 24, 1 << 24) * QUARTER / QUARTER_EDUS
}

impl<'a, 'l> Reader<'a, 'l> {
    fn new(root: Node<'a, 'a>, losses: &'l mut Losses) -> Self {
        let mut records: HashMap<&str, BTreeMap<Key, Vec<Node>>> = HashMap::new();
        for section in ["others", "details"].into_iter().filter_map(|name| child(root, name)) {
            for node in section.children().filter(Node::is_element) {
                if node.attribute("part").is_some_and(|part| part != "0") {
                    continue;
                }
                let of = |name: &str| node.attribute(name).and_then(|n| n.parse::<usize>().ok());
                let first = of("cmper").or_else(|| of("cmper1")).or_else(|| of("entnum"));
                let key = (first.unwrap_or(0), of("cmper2").unwrap_or(0));
                records.entry(node.tag_name().name()).or_default().entry(key).or_default().push(node);
            }
        }
        for list in records.values_mut().flat_map(|by_key| by_key.values_mut()) {
            list.sort_by_key(|n| n.attribute("inci").and_then(|i| i.parse::<usize>().ok()).unwrap_or(0));
        }
        let mut entries = HashMap::new();
        for node in child(root, "entries").into_iter().flat_map(|e| children(e, "entry")) {
            if let Some(number) = node.attribute("entnum").and_then(|n| n.parse().ok()) {
                entries.insert(number, node);
            }
        }
        let mut texts = HashMap::new();
        for node in child(root, "texts").into_iter().flat_map(|t| t.children()).filter(Node::is_element) {
            if let Some(number) = node.attribute("number").and_then(|n| n.parse().ok()) {
                texts.insert((node.tag_name().name(), number), node.text().unwrap_or_default());
            }
        }
        let mut reader = Self {
            root,
            records,
            entries,
            texts,
            fonts: HashMap::new(),
            clefs: HashMap::new(),
            syllables: HashMap::new(),
            verses: Vec::new(),
            staves: Vec::new(),
            bars: Vec::new(),
            places: HashMap::new(),
            left_out: 0,
            losses,
        };
        for (&(key, _), nodes) in reader.records.get("fontName").into_iter().flatten() {
            if let Some(name) = nodes.first().and_then(|n| value(*n, "name")) {
                reader.fonts.insert(key, name);
            }
        }
        // The first list of staves is for Scroll View, which has all of them.
        let listed = reader.all("instUsed", (0, 0)).iter().filter_map(|n| number(*n, "inst"));
        let mut seen = HashSet::new();
        reader.staves = listed.filter(|n| *n != LAST && seen.insert(*n)).collect();
        if reader.staves.is_empty() {
            let specs = reader.records.get("staffSpec").into_iter().flat_map(|s| s.keys());
            reader.staves = specs.map(|(number, _)| *number).filter(|n| *n < LAST).collect();
        }
        reader.read_clefs();
        reader
    }

    fn all(&self, tag: &str, key: Key) -> &[Node<'a, 'a>] {
        self.records.get(tag).and_then(|r| r.get(&key)).map_or(&[], Vec::as_slice)
    }

    fn one(&self, tag: &str, key: Key) -> Option<Node<'a, 'a>> {
        self.all(tag, key).first().copied()
    }

    /// All records with this tag, in the order of their keys.
    fn every(&self, tag: &str) -> Vec<(Key, Node<'a, 'a>)> {
        let by_key = self.records.get(tag).into_iter().flatten();
        by_key.flat_map(|(key, nodes)| nodes.iter().map(|n| (*key, *n))).collect()
    }

    fn option(&self, group: &str, name: &str) -> Option<Node<'a, 'a>> {
        child(child(child(self.root, "options")?, group)?, name)
    }

    fn bar_count(&self) -> usize {
        // Without gaps, from 1
        let bars = self.records.get("measSpec");
        (1..).take_while(|n| bars.is_some_and(|b| b.contains_key(&(*n, 0)))).count()
    }

    fn read(mut self) -> Piece {
        let mut piece = Piece::default();
        self.read_credits(&mut piece);
        self.read_bars(&mut piece);
        self.read_syllables();

        let infos: Vec<StaffInfo> = (0..self.staves.len()).map(|i| self.staff_info(i)).collect();
        let mut staves: Vec<Vec<Bar>> = infos.iter().map(|info| self.read_staff(info)).collect();
        self.fit_bars(&mut piece, &mut staves);
        self.read_lines(&mut staves);
        self.read_expressions(&piece, &mut staves);
        self.read_text_repeats(&mut piece, &mut staves);
        self.count_losses();
        for staff in &mut staves {
            for bar in staff.iter_mut() {
                bar.marks.sort_by_key(|(at, mark)| (*at, mark_order(mark)));
            }
            use_three_voices(staff);
        }
        self.read_parts(&mut piece, &infos, staves);
        piece
    }

    fn read_credits(&mut self, piece: &mut Piece) {
        let infos = child(self.root, "texts").into_iter().flat_map(|t| children(t, "fileInfo"));
        for node in infos {
            let text = node.text().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
            match node.attribute("type").unwrap_or_default() {
                "title" => piece.title = text,
                "composer" => piece.composer = text,
                "lyricist" => piece.lyricist = text,
                "arranger" => piece.arranger = text,
                "copyright" => piece.copyright = text,
                "subtitle" if !text.is_empty() => {
                    self.losses.add("subtitles and other text at the top");
                }
                _ => {}
            }
        }
        for (_, node) in self.every("pageTextAssign") {
            let block = number(node, "block").and_then(|b| self.one("textBlock", (b, 0)));
            let raw = block.and_then(|b| self.texts.get(&("block", number(b, "textID")?)).copied());
            // What only repeats the title and such is kept.
            let words = raw.map(|raw| self.plain(raw)).unwrap_or_default();
            if words.chars().any(char::is_alphanumeric) {
                self.losses.add("subtitles and other text at the top");
            }
        }
    }

    // ---- Measures --------------------------------------------------------------------------

    fn read_bars(&mut self, piece: &mut Piece) {
        let common = self.option("timeSignatureOptions", "timeSigDoAbrvCommon").is_some();
        let cut = self.option("timeSignatureOptions", "timeSigDoAbrvCut").is_some();
        for bar in 1..=self.bar_count() {
            let Some(spec) = self.one("measSpec", (bar, 0)) else { break };
            let (beats, unit, length) = self.time_of(spec, "beats", "divbeat", ("altNumTsig", "altDenTsig"));
            let symbol = match (beats, unit) {
                (4, 4) if common => Some("common"),
                (2, 2) if cut => Some("cut"),
                _ => None,
            };
            let mut shown = (beats, unit, symbol);
            if has(spec, "useDisplayTimesig") {
                let alternatives = ("displayAltNumTsig", "displayAltDenTsig");
                let (beats, unit, _) = self.time_of(spec, "dispBeats", "dispDivbeat", alternatives);
                let symbol = match (beats, unit) {
                    (4, 4) if has(spec, "abbrvTime") => Some("common"),
                    (2, 2) if has(spec, "abbrvTime") => Some("cut"),
                    _ => None,
                };
                shown = (beats, unit, symbol);
            }
            let key = self.key_of(child(spec, "keySig"));
            self.bars.push(BarTimes { length, shown, key });

            let mut info = BarInfo {
                length: ticks(length),
                new_line: bar > 1 && (has(spec, "lineBreak") || has(spec, "pageBreak")),
                repeat_start: has(spec, "forRepBar"),
                ..BarInfo::default()
            };
            if has(spec, "bacRepBar") {
                let times = self.one("repeatBack", (bar, 0)).and_then(|r| number::<u32>(r, "actuate"));
                info.repeat_end = Some(times.filter(|t| (2..100).contains(t)).unwrap_or(2));
            }
            if has(spec, "barEnding") {
                let passes = self.one("repeatPassList", (bar, 0)).into_iter();
                let mut passes: Vec<u32> = passes
                    .flat_map(|list| children(list, "act"))
                    .filter_map(|n| n.text()?.trim().parse().ok())
                    .collect();
                if passes.is_empty() {
                    let follows = piece.bars.last().is_some_and(|b: &BarInfo| b.repeat_end.is_some());
                    passes.push(if follows { 2 } else { 1 });
                }
                let passes: Vec<String> = passes.iter().map(u32::to_string).collect();
                info.ending = Some(passes.join(","));
            }
            piece.bars.push(info);
        }
    }

    /// Beats, beat unit, and the length in EDUs.
    fn time_of(
        &mut self,
        node: Node<'a, 'a>,
        beats: &str,
        unit: &str,
        (upper, lower): (&str, &str),
    ) -> (u32, u32, i64) {
        let beats = number::<i64>(node, beats).unwrap_or(4);
        let unit = number::<i64>(node, unit).unwrap_or(QUARTER_EDUS);
        // Composite signatures, such as 3+2 over 8, have lists for both numbers.
        let groups = |tag: &str, item: &'static str, of: i64, usual: i64| -> Vec<Vec<i64>> {
            let list = usize::try_from(of).ok().and_then(|of| self.one(tag, (of, 0)));
            let mut groups: Vec<Vec<i64>> = Vec::new();
            for item in list.into_iter().flat_map(|l| children(l, item)) {
                if has(item, "startGroup") || groups.is_empty() {
                    groups.push(Vec::new());
                }
                let count = number::<i64>(item, "integer").unwrap_or(0);
                if has(item, "fraction") {
                    continue;
                }
                if let Some(group) = groups.last_mut() {
                    group.push(count);
                }
            }
            if groups.is_empty() { vec![vec![usual]] } else { groups }
        };
        let uppers = if has(node, upper) { groups("timeUpper", "tudata", beats, 4) } else { vec![vec![beats]] };
        let lowers =
            if has(node, lower) { groups("timeLower", "tldata", unit, QUARTER_EDUS) } else { vec![vec![unit]] };
        let valid = |n: &i64| (1..=WHOLE_EDUS * 16).contains(n);
        let mut total = 0;
        let mut smallest = WHOLE_EDUS;
        for (i, upper) in uppers.iter().enumerate() {
            let Some(lower) = lowers.get(i).or(lowers.last()) else { continue };
            total += upper.iter().sum::<i64>().clamp(0, 1000) * lower.iter().filter(|n| valid(n)).sum::<i64>();
            for unit in lower.iter().filter(|n| valid(n)) {
                // A dotted quarter counts eighths.
                smallest = smallest.min(1 << unit.trailing_zeros());
            }
        }
        if total <= 0 {
            return (4, 4, WHOLE_EDUS);
        }
        let smallest = smallest.min(1 << total.trailing_zeros()).clamp(1, WHOLE_EDUS);
        // Nothing shorter than a 64th can be the beat.
        if smallest < WHOLE_EDUS / 64 {
            self.losses.add("unusual time signatures");
            return (((total * 64 / WHOLE_EDUS).max(1)) as u32, 64, total);
        }
        ((total / smallest) as u32, (WHOLE_EDUS / smallest) as u32, total)
    }

    fn key_of(&mut self, node: Option<Node<'a, 'a>>) -> KeySignature {
        let key: u32 = node.and_then(|n| number(n, "key")).unwrap_or(0);
        // Above are the keys that someone made, with a table for each.
        if key >= 0x200 {
            self.losses.add("custom key signatures");
            if key >= 0x4000 {
                return KeySignature::default();
            }
        }
        let fifths = i32::from((key & 0xff) as u8 as i8).clamp(-24, 24);
        KeySignature { fifths, minor: key >> 8 == 1 }
    }

    // ---- Staves ----------------------------------------------------------------------------

    fn read_clefs(&mut self) {
        let list = child(self.root, "options").and_then(|o| child(o, "clefOptions"));
        for node in list.into_iter().flat_map(|l| children(l, "clefDef")) {
            let Some(index) = node.attribute("index").and_then(|n| n.parse().ok()) else { continue };
            let shape: u32 = number(node, "clefChar").unwrap_or(0);
            if matches!(shape, 139 | 214 | 57449..=57452) {
                self.clefs.insert(index, Clef { sign: "percussion", line: 3, octave: 0 });
                continue;
            }
            if has(node, "isShape") {
                continue;
            }
            // Both count from the top line down: where the sign is, and where middle C is.
            let sign_at = number::<i32>(node, "clefYDisp").unwrap_or(0);
            let middle_c = number::<i32>(node, "adjust").unwrap_or(0);
            let (sign, usual) = match (middle_c - sign_at).rem_euclid(7) {
                3 => ("G", sign_at - 4),
                4 => ("F", sign_at + 4),
                0 => ("C", sign_at),
                _ => continue,
            };
            let line = ((8 + sign_at).div_euclid(2) + 1).clamp(1, 5) as u8;
            let octave = ((usual - middle_c).div_euclid(7)).clamp(-3, 3);
            self.clefs.insert(index, Clef { sign, line, octave });
        }
    }

    fn clef(&self, index: usize) -> Clef {
        self.clefs.get(&index).copied().unwrap_or(Clef::TREBLE)
    }

    fn staff_info(&mut self, index: usize) -> StaffInfo<'a> {
        let staff = self.staves[index];
        let spec = self.one("staffSpec", (staff, 0));
        let style = spec.and_then(|s| value(s, "notationStyle")).unwrap_or("standard");
        let mut drums = None;
        if style == "percussion" {
            self.losses.add("which drum each note plays");
            let map = self.one("drumStaff", (staff, 0)).and_then(|d| number(d, "whichDrumLib")).unwrap_or(0);
            let heights = self.all("percussionNoteInfo", (map, 0)).iter().map(|info| {
                let kind = number(*info, "percNoteType").unwrap_or(0);
                (kind, number(*info, "harmLev").unwrap_or(0))
            });
            drums = Some(heights.collect());
        }
        let transposition = spec.and_then(|s| child(s, "transposition"));
        let to_clef = transposition.is_some_and(|t| has(t, "setToClef"));
        let fixed_clef = match style {
            "tab" | "tablature" => {
                self.losses.add("tablature (now ordinary notes)");
                Some(Clef { octave: -1, ..Clef::TREBLE })
            }
            _ => spec.filter(|_| to_clef).and_then(|s| number(s, "transposedClef")).map(|c| self.clef(c)),
        };
        StaffInfo {
            index,
            number: staff,
            spec,
            transposition: transposition.map(read_transposition).unwrap_or_default(),
            has_key: !spec.is_some_and(|s| has(s, "noKey")) && drums.is_none(),
            own_time: spec.is_some_and(|s| has(s, "floatTime") || has(s, "floatKeys")),
            drums,
            fixed_clef,
        }
    }

    fn read_staff(&mut self, info: &StaffInfo<'a>) -> Vec<Bar> {
        let mut bars = Vec::new();
        let first = info.spec.and_then(|s| number(s, "defaultClef")).unwrap_or(0);
        let mut clef = info.fixed_clef.unwrap_or_else(|| self.clef(first));
        let (mut shown_clef, mut shown_key, mut shown_time) = (None, None, None);
        for index in 0..self.bars.len() {
            let mut bar = Bar::default();
            let times = self.bars[index];
            let own = self.one("floats", (info.number, index + 1)).filter(|_| info.own_time);
            let mut stretch = (1, 1);
            if let Some(own) = own.filter(|o| has(*o, "hasTime")) {
                let (_, _, length) = self.time_of(own, "beats", "divBeat", ("altNumTsig", "altDenTsig"));
                if length != times.length {
                    self.losses.add("time signatures that only one staff has");
                    stretch = (times.length, length);
                }
            }
            let mut key = times.key;
            if let Some(own) = own.filter(|o| has(*o, "hasKey")) {
                key = self.key_of(child(own, "keySig"));
            }
            if !info.has_key {
                key = KeySignature::default();
            }

            let hold = self.one("gfhold", (info.number, index + 1));
            if let (Some(hold), None) = (hold, info.fixed_clef) {
                let changes: Vec<(i64, usize)> = match number(hold, "clefListID") {
                    Some(list) => self
                        .all("clefEnum", (list, 0))
                        .iter()
                        .map(|c| (number(*c, "xEduPos").unwrap_or(0), number(*c, "clef").unwrap_or(0)))
                        .collect(),
                    None => number(hold, "clefID").map(|c| (0, c)).into_iter().collect(),
                };
                for (at, new) in changes {
                    clef = self.clef(new);
                    if at > 0 && shown_clef.is_none() {
                        shown_clef = Some(self.clef(first));
                        bar.marks.push((0, Mark::Clef(self.clef(first))));
                    }
                    if shown_clef != Some(clef) {
                        shown_clef = Some(clef);
                        bar.marks.push((ticks(at), Mark::Clef(clef)));
                    }
                }
            }
            if shown_clef.is_none() {
                shown_clef = Some(clef);
                bar.marks.push((0, Mark::Clef(clef)));
            }
            let (written, respelled) = info.transposition.written_key(key);
            if shown_key != Some(written.fifths) {
                shown_key = Some(written.fifths);
                bar.marks.push((0, Mark::Key(written.fifths)));
            }
            if shown_time != Some(times.shown) {
                shown_time = Some(times.shown);
                let (beats, unit, symbol) = times.shown;
                bar.marks.push((0, Mark::Time { beats, unit, symbol }));
            }
            if let Some(hold) = hold {
                let pitch = Pitches { info, key, written, respelled };
                self.read_layers(&pitch, index, hold, stretch, &mut bar);
            }
            bar.closing = self.one("measSpec", (index + 1, 0)).and_then(|s| match value(s, "barline")? {
                "double" => Some("light-light"),
                "final" => Some("light-heavy"),
                "solid" => Some("heavy"),
                "dash" => Some("dashed"),
                _ => None,
            });
            bars.push(bar);
        }
        bars
    }

    /// Reads the up to four layers of a staff in one bar. Each can have two lines of notes.
    fn read_layers(
        &mut self,
        pitch: &Pitches<'_, 'a>,
        index: usize,
        hold: Node<'a, 'a>,
        stretch: (i64, i64),
        bar: &mut Bar,
    ) {
        let mut main = Vec::new();
        let mut extra = Vec::new();
        for (layer, name) in ["frame1", "frame2", "frame3", "frame4"].into_iter().enumerate() {
            let Some(frame) = number(hold, name).filter(|n| *n != 0) else { continue };
            let [first, second] = self.read_frame(pitch, index, frame, stretch);
            if !first.is_empty() {
                main.push((layer, first));
            }
            if !second.is_empty() {
                extra.push((layer, second));
            }
        }
        for (layer, events) in main.into_iter().chain(extra) {
            let free = |v: &usize| bar.voices[*v].is_empty();
            let Some(voice) = Some(layer).filter(free).or_else(|| (0..4).find(free)) else {
                self.losses.add("notes in a fifth voice");
                continue;
            };
            for (place, (entry, event)) in events.into_iter().enumerate() {
                if entry != 0 {
                    self.places.insert(entry, (pitch.info.index, index, voice, place));
                }
                bar.voices[voice].push(event);
            }
        }
    }

    /// Reads one layer of a bar.
    fn read_frame(
        &mut self,
        pitch: &Pitches<'_, 'a>,
        bar: usize,
        frame: usize,
        stretch: (i64, i64),
    ) -> [Vec<(usize, Event)>; 2] {
        // A frame can have a second record, which only says that it starts later.
        let records = self.all("frameSpec", (frame, 0));
        let notes = records.iter().find(|r| has(**r, "startEntry"));
        let Some(first) = notes.and_then(|n| number::<usize>(*n, "startEntry")) else { return Default::default() };
        let last = notes.and_then(|n| number::<usize>(*n, "endEntry")).unwrap_or(first);
        let start: i64 = records.iter().find_map(|r| number(*r, "startTime")).unwrap_or(0);
        // The space at the start of a pickup bar isn't counted if the bar itself is short.
        let is_short = self.option("miscOptions", "pickupValue").is_some_and(|p| p.text() != Some("0"));
        let start = if bar == 0 && is_short { 0 } else { start.clamp(0, 1 << 20) * QUARTER };

        let mut lines = [Line { at: start, ..Line::default() }, Line { at: start, ..Line::default() }];
        let mut launched = start;
        let mut after_second = false;
        let mut number_of = first;
        let mut seen = HashSet::new();
        while let Some(entry) = self.entries.get(&number_of).copied() {
            if !seen.insert(number_of) {
                break;
            }
            let second = has(entry, "v2");
            if second && !after_second {
                lines[1].at = launched;
                lines[1].tuplets.clear();
            }
            after_second = second;
            if !second {
                launched = lines[0].at;
            }
            self.read_note_entry(pitch, number_of, entry, stretch, &mut lines[usize::from(second)]);
            if number_of == last {
                break;
            }
            number_of = entry.attribute("next").and_then(|n| n.parse().ok()).unwrap_or(0);
        }
        let [mut main, mut second] = lines;
        // A lone whole rest is a rest of a whole bar, whatever the time signature.
        if let ([(_, event)], true) = (main.events.as_mut_slice(), second.events.is_empty()) {
            if event.notes.is_empty() && event.length == "whole" && event.dots == 0 && start == 0 {
                event.length = "";
                event.ratio = (1, 1);
            }
        }
        draw_beams(&mut main);
        draw_beams(&mut second);
        [main.events, second.events]
    }

    fn read_note_entry(
        &mut self,
        pitch: &Pitches<'_, 'a>,
        entnum: usize,
        entry: Node<'a, 'a>,
        stretch: (i64, i64),
        line: &mut Line,
    ) {
        let shown: i64 = number(entry, "dura").filter(|d| (1..1 << 17).contains(d)).unwrap_or(QUARTER_EDUS);
        let grace = has(entry, "graceNote");
        let longest = 1i64 << shown.ilog2();
        let dots = shown.count_ones() as usize - 1;
        let mut length = LENGTHS.iter().find(|(_, l)| *l == ticks(longest)).map_or("512th", |(name, _)| *name);
        if longest > 8 * WHOLE_EDUS {
            length = "maxima";
        }

        // Tuplets that start here, with the widest first.
        if has(entry, "tupletStart") || !self.all("tupletDef", (entnum, 0)).is_empty() {
            let mut starting: Vec<Tuplet> = Vec::new();
            for node in self.all("tupletDef", (entnum, 0)) {
                let of = |name, most| number::<i64>(*node, name).unwrap_or(0).clamp(0, most);
                let (count, unit) = (of("symbolicNum", 1 << 10), of("symbolicDur", 1 << 16));
                let (written, real) = (count * unit, of("refNum", 1 << 10) * of("refDur", 1 << 16));
                if written == 0 {
                    continue;
                }
                let ratio = lowest(written, real);
                let counts = if real > 0 && real % unit == 0 { (count, real / unit) } else { ratio };
                starting.push(Tuplet { left: written * QUARTER, ratio, counts });
            }
            starting.sort_by_key(|t| std::cmp::Reverse(t.left));
            line.tuplets.append(&mut starting);
        }
        let mut takes = shown * QUARTER;
        let mut ratio = (1i64, 1i64);
        if !grace {
            for tuplet in line.tuplets.iter_mut().rev() {
                tuplet.left -= takes;
                let (written, real) = tuplet.ratio;
                takes = (i128::from(takes) * i128::from(real) / i128::from(written.max(1))) as i64;
                ratio = (ratio.0.saturating_mul(tuplet.counts.0), ratio.1.saturating_mul(tuplet.counts.1));
            }
            while line.tuplets.last().is_some_and(|t| t.left <= 0) {
                line.tuplets.pop();
            }
        }
        let (start, end) = (line.at, line.at + if grace { 0 } else { takes });
        line.at = end;
        let real = |at: i64| {
            let at = i128::from(at) * i128::from(stretch.0) / i128::from(stretch.1.max(1));
            ((at + i128::from(QUARTER_EDUS / 2)) / i128::from(QUARTER_EDUS)) as i64
        };
        let (onset, end) = (real(start), real(end));
        if !grace && end <= onset {
            // A trick to draw beams over barlines, for example
            if has(entry, "isNote") && !has(entry, "noPlayback") {
                self.losses.add("notes that take no time");
            }
            return;
        }
        let (longer, shorter) = lowest(stretch.1, stretch.0);
        let ratio = reduced(ratio.0.saturating_mul(longer), ratio.1.saturating_mul(shorter));

        // A trick for tremolos: notes that simply take half or double their time
        let (actual, normal) = lowest(ratio.0, ratio.1);
        let halves = actual.trailing_zeros() as i32 - normal.trailing_zeros() as i32;
        let mut ratio = ratio;
        if actual != normal && actual.count_ones() == 1 && normal.count_ones() == 1 {
            let place = LENGTHS.iter().position(|(name, _)| *name == length).unwrap_or(0) as i32 + halves;
            if let Some((name, _)) = usize::try_from(place).ok().and_then(|p| LENGTHS.get(p)) {
                (length, ratio) = (name, (1, 1));
            }
        }

        let is_note = has(entry, "isNote");
        let hidden = has(entry, "ignore");
        if has(entry, "dummy") || (grace && !is_note) {
            return;
        }
        let mut event = Event {
            onset,
            ticks: if grace { 0 } else { end - onset },
            length,
            dots,
            ratio: if grace { (1, 1) } else { ratio },
            grace,
            hidden: hidden && !is_note,
            ..Event::default()
        };
        if has(entry, "freezeStem") && is_note {
            event.stem = if has(entry, "upStem") { StemMode::Up } else { StemMode::Down };
        }
        if is_note {
            if hidden {
                self.losses.add("hidden notes (now visible)");
            }
            if has(entry, "slashGrace") && !grace {
                self.losses.add("slashes through grace notes");
            }
            let notes: Vec<Node> = children(entry, "note").collect();
            for note in notes {
                event.notes.push(self.read_note(pitch, entnum, note));
            }
            let mut seen = HashSet::new();
            event.notes.retain(|n| seen.insert((n.step, n.alter)));
            let small = self.one("entrySize", (entnum, 0)).and_then(|s| number::<i32>(s, "percent"));
            if small.is_some_and(|p| p < 100) && !grace {
                if has(entry, "noPlayback") {
                    event.cue = true;
                } else {
                    self.losses.add("small notes");
                }
            } else if has(entry, "noPlayback") {
                self.losses.add("notes that are not played");
            }
            if has(entry, "crossStaff") {
                self.losses.add("notes moved to another staff (now on their own)");
            }
        }
        self.read_articulations(entnum, &mut event);
        self.read_lyrics(entnum, &mut event);
        line.breaks.push(has(entry, "beam"));
        line.events.push((entnum, event));
    }

    fn read_note(&mut self, pitch: &Pitches<'_, 'a>, entnum: usize, node: Node<'a, 'a>) -> Note {
        let id: usize = node.attribute("id").and_then(|i| i.parse().ok()).unwrap_or(0);
        let level = number::<i32>(node, "harmLev").unwrap_or(0).clamp(-60, 60);
        let alter = number::<i32>(node, "harmAlt").unwrap_or(0).clamp(-4, 4);
        let tie = has(node, "tieStart");
        if let Some(heights) = &pitch.info.drums {
            let codes = self.all("percussionNoteCode", (entnum, 0)).iter();
            let mut codes = codes.filter(|c| number::<usize>(**c, "noteID") == Some(id));
            let height = codes.find_map(|c| heights.get(&number(*c, "noteCode")?)).copied();
            return Note { step: 28 + height.unwrap_or(level), tie, unpitched: true, ..Note::default() };
        }
        let mut note = pitch.write(level, alter);
        note.tie = tie;
        let altered = self.all("noteAlter", (entnum, 0)).iter().copied();
        let altered = altered.filter(|a| number::<usize>(*a, "noteID") == Some(id)).collect::<Vec<_>>();
        for alteration in altered {
            if has(alteration, "enharmonic") {
                respell(&mut note, alter > 0);
            }
            if has(alteration, "altNhead") {
                self.losses.add("special noteheads");
            }
        }
        if has(node, "freezeAcci") && has(node, "showAcci") {
            note.accidental = match note.alter {
                -2 => Some("flat-flat"),
                -1 => Some("flat"),
                0 => Some("natural"),
                1 => Some("sharp"),
                2 => Some("double-sharp"),
                _ => None,
            };
        }
        note
    }

    fn read_articulations(&mut self, entnum: usize, event: &mut Event) {
        for assigned in self.all("articAssign", (entnum, 0)).to_vec() {
            if has(assigned, "hide") {
                continue;
            }
            let definition = number(assigned, "articDef").and_then(|d| self.one("articDef", (d, 0)));
            let Some(definition) = definition.filter(|d| !has(*d, "noPrint")) else { continue };
            let sign: u32 = number(definition, "charMain").unwrap_or(0);
            let font = self.fonts.get(&number(definition, "fontMain").unwrap_or(0)).copied();
            let signs: &[&str] = match sign {
                _ if has(definition, "mainIsShape") => &[],
                48..=57 => {
                    self.losses.add("fingerings");
                    continue;
                }
                _ if sign < 0xe000 && !font.is_none_or(is_music_font) => &[],
                46 | 0xe4a2..=0xe4a3 => &["staccato"],
                45 | 95 | 0xe4a4..=0xe4a5 => &["tenuto"],
                62 | 0xe4a0..=0xe4a1 => &["accent"],
                94 | 118 | 0xe4ac..=0xe4ad => &["strong-accent"],
                171 | 0xe4a6..=0xe4ab => &["staccatissimo"],
                60 | 248 | 0xe4b2..=0xe4b3 => &["detached-legato"],
                223 | 249 | 0xe4b0..=0xe4b1 => &["accent", "staccato"],
                137 | 138 | 0xe4b4..=0xe4b5 => &["accent", "tenuto"],
                172 | 0xe4ae..=0xe4af => &["strong-accent", "staccato"],
                0xe4bc..=0xe4bd => &["strong-accent", "tenuto"],
                85 | 117 | 0xe4c0..=0xe4cd => {
                    event.fermata = true;
                    continue;
                }
                _ => &[],
            };
            if signs.is_empty() {
                self.losses.add(match sign {
                    33 | 64 | 190 | 0xe220..=0xe22f => "tremolos",
                    34 | 44 | 0xe4ce..=0xe4d5 => "breath marks",
                    77 | 84 | 109 | 126 | 217 | 0xe560..=0xe5b9 | 0xf5b2..=0xf5b4 => "ornaments",
                    0xe630..=0xe63f | 0xe670..=0xe67b => "arpeggios",
                    _ => "bowing, mute and other playing signs",
                });
            }
            for sign in signs {
                if !event.articulations.contains(sign) {
                    event.articulations.push(sign);
                }
            }
        }
    }

    // ---- Lyrics ----------------------------------------------------------------------------

    /// Each verse is one text, which the notes count syllables in.
    fn read_syllables(&mut self) {
        let joined = self.option("lyricOptions", "useSmartWordExtensions").is_some();
        let mut numbers: Vec<(&str, usize)> = Vec::new();
        for (tag, kind) in [("lyrDataVerse", "verse"), ("lyrDataChorus", "chorus"), ("lyrDataSection", "section")] {
            let used = self.every(tag).into_iter().filter_map(|(_, n)| number(n, "lyricNumber"));
            let mut used: Vec<usize> = used.collect();
            used.sort_unstable();
            used.dedup();
            numbers.extend(used.into_iter().map(|n| (kind, n)));
        }
        for (verse, key) in numbers.iter().enumerate() {
            let text: String =
                self.texts.get(key).map(|raw| self.segments(raw)).unwrap_or_default().into_iter().map(|s| s.1).collect();
            let mut list: Vec<Syllable> = Vec::new();
            let mut hyphen = false;
            let mut syllable = String::new();
            for c in text.chars().chain([' ']) {
                let splits = c == '-' || c.is_whitespace() || c == '\u{1}' || c == '\u{6}' || (joined && c == '_');
                if !splits {
                    syllable.push(c);
                    continue;
                }
                if !syllable.is_empty() {
                    let syllabic = if hyphen { "end" } else { "single" };
                    list.push(Syllable { verse: verse + 1, text: std::mem::take(&mut syllable), syllabic });
                    hyphen = false;
                }
                if let (true, false, Some(last)) = (c == '-', hyphen, list.last_mut()) {
                    last.syllabic = if last.syllabic == "end" { "middle" } else { "begin" };
                    hyphen = true;
                }
            }
            self.syllables.insert(*key, list);
        }
        self.verses = numbers;
    }

    fn read_lyrics(&mut self, entnum: usize, event: &mut Event) {
        for (tag, kind) in [("lyrDataVerse", "verse"), ("lyrDataChorus", "chorus"), ("lyrDataSection", "section")] {
            for node in self.all(tag, (entnum, 0)).to_vec() {
                let key = (kind, number(node, "lyricNumber").unwrap_or(1));
                let place = number::<usize>(node, "syll").unwrap_or(0).checked_sub(1);
                let syllable = place.and_then(|p| self.syllables.get(&key)?.get(p)).cloned();
                if let Some(syllable) = syllable {
                    if !event.lyrics.iter().any(|l| l.verse == syllable.verse) {
                        event.lyrics.push(syllable);
                    }
                }
            }
        }
        event.lyrics.sort_by_key(|l| l.verse);
    }

    // ---- After all notes are known -----------------------------------------------------------

    /// Makes bars as long as their music, and fills those that have none.
    fn fit_bars(&mut self, piece: &mut Piece, staves: &mut [Vec<Bar>]) {
        for (index, info) in piece.bars.iter_mut().enumerate() {
            let is_bar_rest = |e: &Event| e.length.is_empty();
            let events = |staves: &[Vec<Bar>]| -> Vec<(i64, i64)> {
                let bars = staves.iter().filter_map(|s| s.get(index));
                let events = bars.flat_map(|b| b.voices.iter().flatten()).filter(|e| !is_bar_rest(e));
                events.map(|e| (e.onset, e.onset + e.ticks)).collect()
            };
            let timed = events(staves);
            let first = timed.iter().map(|(start, _)| *start).min().unwrap_or(0);
            // Old pickup bars are as long as the others, and their music starts late.
            if index == 0 && first > 0 && first < info.length {
                self.left_out = first;
                info.length -= first;
                for event in staves.iter_mut().filter_map(|s| s.first_mut()).flat_map(|b| b.voices.iter_mut().flatten()) {
                    event.onset = (event.onset - first).max(0);
                }
            }
            let end = timed.iter().map(|(_, end)| *end - self.left_out_of(index)).max().unwrap_or(0);
            // Not for a difference that only comes from rounding.
            if end > info.length + QUARTER / 128 {
                self.losses.add("bars with more notes than fit in (now longer)");
                info.length = end;
            }
            for bar in staves.iter_mut().filter_map(|s| s.get_mut(index)) {
                if bar.voices.iter().all(Vec::is_empty) {
                    bar.voices[0].push(Event { ratio: (1, 1), ..Event::default() });
                }
                for event in bar.voices.iter_mut().flatten() {
                    if event.length.is_empty() {
                        event.ticks = info.length;
                    } else {
                        event.ticks = event.ticks.min((info.length - event.onset).max(0));
                    }
                }
            }
        }
    }

    fn left_out_of(&self, bar: usize) -> i64 {
        if bar == 0 { self.left_out } else { 0 }
    }

    /// A time in a bar, from Finale's EDUs.
    fn place(&self, bar: usize, edus: i64) -> i64 {
        (ticks(edus) - self.left_out_of(bar)).max(0)
    }

    /// Slurs, hairpins and octave lines.
    fn read_lines(&mut self, staves: &mut [Vec<Bar>]) {
        let mut octave_lines: Vec<(usize, Place, Place, i32)> = Vec::new();
        for ((id, _), node) in self.every("smartShape") {
            if has(node, "hidden") {
                continue;
            }
            let end_of = |name| child(node, name).and_then(|t| child(t, "endPt"));
            let (Some(from), Some(to)) = (end_of("startTermSeg"), end_of("endTermSeg")) else { continue };
            let kind = value(node, "shapeType").unwrap_or("slurDown");
            let entry_of = |end: Node| number::<usize>(end, "entryNum").filter(|e| *e != 0);
            if kind.to_lowercase().contains("slur") {
                let (Some(from), Some(to)) = (entry_of(from), entry_of(to)) else {
                    self.losses.add("slurs that don't start and end at a note");
                    continue;
                };
                if from == to {
                    self.losses.add("slurs at a single note");
                    continue;
                }
                let (Some(&a), Some(&b)) = (self.places.get(&from), self.places.get(&to)) else { continue };
                let (a, b) = if (a.1, event_at(staves, a).map(|e| e.onset)) > (b.1, event_at(staves, b).map(|e| e.onset)) {
                    (b, a)
                } else {
                    (a, b)
                };
                let name = (id + 1).to_string();
                if a.0 != b.0 {
                    self.losses.add("slurs that go to another voice or staff");
                    continue;
                }
                if let Some(event) = event_at(staves, a) {
                    event.slur_starts.push(name.clone());
                }
                if let Some(event) = event_at(staves, b) {
                    event.slur_ends.push(name);
                }
                continue;
            }
            let octaves = match kind {
                "octaveUp" => 1,
                "octaveDown" => -1,
                "twoOctaveUp" => 2,
                "twoOctaveDown" => -2,
                "cresc" | "decresc" => 0,
                "wordExt" | "hyphen" => continue,
                "trill" | "trillExt" => {
                    self.losses.add("ornaments");
                    continue;
                }
                "glissando" | "tabSlide" => {
                    self.losses.add("glissandos and slides");
                    continue;
                }
                _ => {
                    self.losses.add("lines with text");
                    continue;
                }
            };
            let mut point = |end: Node| -> Option<(usize, Place)> {
                if let Some(&place) = entry_of(end).and_then(|e| self.places.get(&e)) {
                    return Some((place.0, (place.1, event_at(staves, place)?.onset)));
                }
                let staff = number::<usize>(end, "inst")?;
                let staff = self.staves.iter().position(|s| *s == staff)?;
                let bar = number::<usize>(end, "meas")?.checked_sub(1).filter(|b| *b < self.bars.len())?;
                Some((staff, (bar, self.place(bar, number(end, "edu").unwrap_or(0)))))
            };
            let (Some((staff, from)), Some((_, to))) = (point(from), point(to)) else { continue };
            if octaves != 0 {
                octave_lines.push((staff, from, to, octaves));
                continue;
            }
            // Up to a barline means up to the end of the bar before it.
            let to = if to.1 == 0 && to.0 > from.0 { (to.0 - 1, i64::MAX) } else { to };
            if to <= from {
                continue;
            }
            staves[staff][from.0].marks.push((from.1, Mark::WedgeStart { id: id + 1, crescendo: kind == "cresc" }));
            staves[staff][to.0].marks.push((to.1, Mark::WedgeEnd { id: id + 1 }));
        }
        for (staff, from, to, octaves) in octave_lines {
            self.losses.add("octave lines (the notes are now written where they sound)");
            for (i, bar) in staves[staff].iter_mut().enumerate() {
                for event in bar.voices.iter_mut().flatten() {
                    if (from..=to).contains(&(i, event.onset)) {
                        event.notes.iter_mut().filter(|n| !n.unpitched).for_each(|n| n.step += 7 * octaves);
                    }
                }
            }
        }
    }

    // ---- Text ------------------------------------------------------------------------------

    fn read_expressions(&mut self, piece: &Piece, staves: &mut [Vec<Bar>]) {
        let mut rehearsals: HashMap<usize, (usize, usize)> = HashMap::new();
        let mut once: HashSet<(usize, i64, String)> = HashSet::new();
        for ((bar, _), node) in self.every("measExprAssign") {
            let Some(bar) = bar.checked_sub(1).filter(|b| *b < piece.bars.len()) else { continue };
            if value(node, "showStaffList") == Some("partOnly") {
                continue;
            }
            let assigned = number::<i32>(node, "staffAssign").unwrap_or(-1);
            let staff = match assigned {
                -2 => Some(staves.len() - 1),
                ..=0 => Some(0),
                _ => self.staves.iter().position(|s| *s as i32 == assigned),
            };
            let Some(staff) = staff else { continue };
            let hidden = has(node, "hidden");
            let at = self.place(bar, number(node, "horzEduOff").unwrap_or(0)).min(piece.bars[bar].length);
            let Some(id) = number::<usize>(node, "textExprID").filter(|id| *id != 0) else {
                if !hidden {
                    self.losses.add("diagrams, pictures and special signs");
                }
                continue;
            };
            let Some(definition) = self.one("textExprDef", (id, 0)) else { continue };
            let category = number(definition, "categoryID").and_then(|c| self.one("markingsCategory", (c, 0)));
            let kind = category.and_then(|c| value(c, "categoryType")).unwrap_or("misc");
            let block = number(definition, "textIDKey").and_then(|k| self.one("textBlock", (k, 0)));
            let raw = block.and_then(|b| self.texts.get(&("expression", number(b, "textID")?)).copied());
            let raw = raw.unwrap_or_default();
            let amount = number::<i64>(definition, "value").unwrap_or(0);

            let style = value(definition, "rehearsalMarkStyle").filter(|s| *s != "none");
            if let Some(style) = style {
                let offset = number(node, "rehearsalMarkOffset").filter(|o: &usize| *o > 0);
                let entry = rehearsals.entry(id).or_insert((LAST + 1, 0));
                if entry.0 != bar {
                    *entry = (bar, offset.unwrap_or(entry.1 + 1));
                }
                let count = if style == "measNum" { bar + 1 } else { entry.1 };
                let raw = raw.replace("^rehearsal()", &rehearsal_text(style, count));
                let text = self.plain(&raw);
                if !text.is_empty() && !hidden && once.insert((bar, at, text.clone())) {
                    staves[0][bar].marks.push((at, Mark::Rehearsal(text)));
                }
                continue;
            }

            let raw = raw.replace("^value()", &amount.to_string());
            let segments = self.segments(&raw);
            let has_music = segments.iter().any(|(music, text)| *music && !text.trim().is_empty());
            let words = self.plain(&raw);
            let beat = number::<f64>(definition, "auxdata1").unwrap_or(1024.0) / QUARTER_EDUS as f64;
            let set = (value(definition, "playType") == Some("time")).then_some(amount as f64 * beat);
            let speed = set.or_else(|| metronome(&segments)).filter(|s| (5.0..=1000.0).contains(s));
            if let Some(quarters_per_minute) = speed {
                if once.insert((bar, at, String::new())) {
                    let words = tempo_words(&segments);
                    // Words such as "rit." that come with a speed don't show a number.
                    let shows = segments.iter().any(|(_, text)| text.contains('='));
                    if !shows && !words.is_empty() && !hidden {
                        staves[0][bar].marks.push((at, Mark::Words { text: words.clone(), below: false }));
                    }
                    let hidden = hidden || !shows;
                    let words = if hidden { String::new() } else { words };
                    staves[0][bar].marks.push((at, Mark::Tempo { quarters_per_minute, words, hidden }));
                }
                continue;
            }
            if hidden {
                if kind == "dynamics" {
                    self.losses.add("hidden dynamics");
                }
                continue;
            }
            let style_at = if has(definition, "useCategoryPos") { category } else { None };
            let below = match style_at {
                Some(category) => value(category, "vertAlign"),
                None => value(definition, "vertMeasExprAlign"),
            };
            let below = below.is_some_and(|b| b.to_lowercase().starts_with("below")) || kind == "dynamics";
            let is_fermata = |c: char| matches!(c, '\u{e4c0}'..='\u{e4cd}' | 'U');
            if segments.iter().any(|(music, text)| *music && text.trim().starts_with(is_fermata)) {
                let bar = &mut staves[staff][bar];
                match bar.voices.iter_mut().flatten().find(|e| e.onset == at && !e.grace) {
                    Some(event) => event.fermata = true,
                    None => bar.fermata_at_end = true,
                }
                continue;
            }
            let marks = &mut staves[staff][bar].marks;
            if let Some((before, name, after)) = split_dynamic(&segments, kind == "dynamics") {
                let text = |text| Mark::Words { text, below: true };
                marks.extend(Some(before).filter(|t| !t.is_empty()).map(|t| (at, text(t))));
                marks.push((at, Mark::Dynamic(name)));
                marks.extend(Some(after).filter(|t| !t.is_empty()).map(|t| (at, text(t))));
            } else if !words.is_empty() && (!has_music || words.chars().any(char::is_alphanumeric)) {
                let everywhere = matches!(kind, "tempoMarks" | "tempoAlts");
                if !everywhere || once.insert((bar, at, words.clone())) {
                    marks.push((at, Mark::Words { text: words, below }));
                }
            } else if has_music {
                self.losses.add("diagrams, pictures and special signs");
            }
        }
        let has_tempo = staves[0][0].marks.iter().any(|(at, m)| *at == 0 && matches!(m, Mark::Tempo { .. }));
        let speed = self.option("playbackOptions", "beatsPerMinute").and_then(|b| b.text()?.trim().parse::<f64>().ok());
        let beat = self.option("playbackOptions", "edusPerBeat").and_then(|b| b.text()?.trim().parse::<f64>().ok());
        if let (false, Some(speed)) = (has_tempo, speed) {
            let quarters_per_minute = speed * beat.unwrap_or(1024.0) / QUARTER_EDUS as f64;
            if (5.0..=1000.0).contains(&quarters_per_minute) {
                let tempo = Mark::Tempo { quarters_per_minute, words: String::new(), hidden: true };
                staves[0][0].marks.push((0, tempo));
            }
        }
    }

    /// "D.C. al Fine", segno signs and the like.
    fn read_text_repeats(&mut self, piece: &mut Piece, staves: &mut [Vec<Bar>]) {
        for ((bar, _), node) in self.every("textRepeatAssign") {
            let Some(bar) = bar.checked_sub(1).filter(|b| *b < piece.bars.len()) else { continue };
            let text = number(node, "repnum").and_then(|r| self.one("textRepeatText", (r, 0)));
            let text = text.and_then(|t| value(t, "rptText")).unwrap_or_default();
            if has(node, "hidden") || text.is_empty() {
                continue;
            }
            let is_sign = |c: char| matches!(c, '%' | '\u{e047}' | '\u{e04a}');
            let is_coda = |c: char| matches!(c, '\u{de}' | '\u{fb01}' | '\u{e048}' | '\u{e049}');
            let bare: String = text.chars().filter(|c| !is_sign(*c) && !is_coda(*c) && *c != '#').collect();
            let bare = bare.split_whitespace().collect::<Vec<_>>().join(" ");
            let has_words = bare.chars().any(char::is_alphabetic);
            let named = if text.contains(is_coda) && !bare.to_lowercase().contains("coda") {
                format!("{bare} Coda")
            } else if text.contains(is_sign) && !has_words {
                "Segno".to_string()
            } else {
                bare.clone()
            };
            match FlowMark::from_words(&named) {
                Some(mark) => {
                    let at = if mark.is_target() { 0 } else { piece.bars[bar].length };
                    piece.bars[bar].flow.push((at, mark));
                }
                None if has_words => {
                    staves[0][bar].marks.push((0, Mark::Words { text: bare, below: false }));
                }
                None => self.losses.add("diagrams, pictures and special signs"),
            }
        }
    }

    /// Splits a text into pieces in a music font (`true`) and in other fonts, without commands.
    fn segments(&self, raw: &str) -> Vec<(bool, String)> {
        let mut out: Vec<(bool, String)> = vec![(false, String::new())];
        let mut rest = raw;
        while let Some(at) = rest.find('^') {
            push_text(&mut out, &rest[..at]);
            rest = &rest[at + 1..];
            if let Some(after) = rest.strip_prefix('^') {
                push_text(&mut out, "^");
                rest = after;
                continue;
            }
            let name_end = rest.find(|c: char| !c.is_ascii_alphanumeric()).unwrap_or(rest.len());
            let name = &rest[..name_end];
            rest = &rest[name_end..];
            let mut inside = "";
            if rest.starts_with('(') {
                let end = rest.find(')').unwrap_or(rest.len());
                inside = &rest[1..end.max(1)];
                rest = rest.get(end + 1..).unwrap_or("");
            }
            let font = inside.split(',').next().unwrap_or_default().trim();
            let by_number = |n: &str| n.parse().ok().and_then(|n: usize| self.fonts.get(&n).copied());
            let font = by_number(font.trim_start_matches("Font")).unwrap_or(font);
            let music = match name {
                // In the music font of its category, whatever that is
                "fontMus" => font.is_empty() || font.starts_with("Font") || is_sign_font(font),
                "fontTxt" | "fontNum" | "font" | "fontid" => is_music_font(font),
                "flat" | "sharp" | "natural" => {
                    push_text(&mut out, ["\u{266d}", "\u{266f}", "\u{266e}"][match name {
                        "flat" => 0,
                        "sharp" => 1,
                        _ => 2,
                    }]);
                    continue;
                }
                _ => continue,
            };
            out.push((music, String::new()));
        }
        push_text(&mut out, rest);
        out.retain(|(_, text)| !text.is_empty());
        out
    }

    /// The words of a text, without signs of music fonts.
    fn plain(&self, raw: &str) -> String {
        let words: String = self.segments(raw).into_iter().filter(|(music, _)| !music).map(|(_, t)| t).collect();
        tidy(&words)
    }

    fn count_losses(&mut self) {
        for _ in self.every("chordAssign") {
            self.losses.add("chord symbols");
        }
        for _ in self.every("measTextAssign") {
            self.losses.add("text that isn't tied to a note");
        }
        for (_, assigned) in self.every("staffStyleAssign") {
            let style = number(assigned, "style").and_then(|s| self.one("staffStyle", (s, 0)));
            let Some(style) = style else { continue };
            let changes = |name| child(style, "mask").is_some_and(|m| has(m, name)) && has(style, name);
            if changes("transposition") {
                self.losses.add("changes of instrument");
            }
            if changes("altNotation") {
                self.losses.add("slashes and signs for repeated bars");
            }
        }
        let scales = self.records.get("keyFormat").into_iter().flatten().flat_map(|(_, n)| n);
        if scales.filter_map(|n| number::<i32>(*n, "semitones")).any(|s| s != 12) {
            self.losses.add("scales with other than 12 notes");
        }
    }

    // ---- Parts -----------------------------------------------------------------------------

    fn read_parts(&mut self, piece: &mut Piece, infos: &[StaffInfo<'a>], staves: Vec<Vec<Bar>>) {
        let position = |number: usize| self.staves.iter().position(|s| *s == number);
        let uuid = |i: usize| infos[i].spec.and_then(|s| value(s, "instUuid")).unwrap_or_default();
        let mut brackets = Vec::new();
        for (_, node) in self.every("staffGroup") {
            if node.attribute("cmper1").is_some_and(|c| c != "0") || number::<usize>(node, "startMeas").unwrap_or(1) > 1 {
                continue;
            }
            let end = |name| number(node, name).and_then(position);
            let (Some(a), Some(b)) = (end("startInst"), end("endInst")) else { continue };
            let bracket: i32 = child(node, "bracket").and_then(|b| number(b, "id")).unwrap_or(0);
            let name = self.name_of(number(node, "fullID"));
            let joined = value(node, "groupBarlineStyle") == Some("group");
            brackets.push((a.min(b), a.max(b), bracket, joined, name));
        }

        // Which staves are of one instrument: the first one of each, and how many there are.
        let mut size = vec![1; staves.len()];
        let same = |first: usize, last: usize| {
            let (a, b) = (&infos[first], &infos[last]);
            a.transposition.semitones == b.transposition.semitones && a.drums.is_some() == b.drums.is_some()
        };
        let mut joined = vec![false; staves.len()];
        let listed = self.every("multiStaffInstGroup").into_iter().filter_map(|(_, node)| {
            let numbers = ["staffNum1", "staffNum2", "staffNum3"].into_iter().filter_map(|n| number(node, n));
            let places: Vec<usize> = numbers.filter_map(position).collect();
            Some((*places.iter().min()?, *places.iter().max()?, places.len()))
        });
        let listed: Vec<(usize, usize)> =
            listed.filter(|(a, b, count)| b - a + 1 == *count).map(|(a, b, _)| (a, b)).collect();
        let braced = brackets.iter().filter(|(a, b, bracket, ..)| {
            *bracket == 3 && (1..=2).contains(&(b - a)) && (*a..=*b).all(|i| uuid(i) == uuid(*a))
        });
        let braced: Vec<(usize, usize)> = braced.map(|(a, b, ..)| (*a, *b)).collect();
        for (a, b) in listed.into_iter().chain(braced) {
            if a < b && !joined[a..=b].contains(&true) && (a..=b).all(|i| same(a, i)) {
                size[a] = b - a + 1;
                joined[a..=b].fill(true);
            }
        }

        let mut part_of = vec![0; staves.len()];
        let mut firsts = Vec::new();
        let mut next = 0;
        let mut staves = staves.into_iter();
        while next < infos.len() {
            let count = size[next];
            let info = &infos[next];
            part_of[next..next + count].fill(piece.parts.len());
            let group = brackets.iter().find(|(a, b, ..)| count > 1 && (*a, *b) == (next, next + count - 1));
            let own = self.name_of(info.spec.and_then(|s| number(s, "fullName")));
            let name = group.map(|(.., name)| name.clone()).filter(|n| !n.is_empty()).unwrap_or(own);
            firsts.push(next);
            piece.parts.push(Part {
                name,
                program: program_of(uuid(next)),
                drums: info.drums.is_some(),
                transposition: -info.transposition.semitones,
                staves: staves.by_ref().take(count).map(|bars| Staff { bars }).collect(),
                ..Part::default()
            });
            next += count;
        }
        self.number_names(piece, &firsts, infos);

        for (a, b, bracket, joined_barlines, _) in brackets {
            let (first, last) = (part_of[a], part_of[b]);
            let symbol = match bracket {
                2 | 6 => "bracket",
                3 => "brace",
                8 => "square",
                _ if joined_barlines => "line",
                _ => continue,
            };
            if first < last {
                piece.groups.push(Group { first, last, symbol, joined_barlines });
            }
        }
    }

    /// Finale can number instruments with the same name by itself.
    fn number_names(&self, piece: &mut Piece, firsts: &[usize], infos: &[StaffInfo<'a>]) {
        let key = |part: &Part, staff: usize| {
            let spec = infos[staff].spec?;
            let numbered = has(spec, "useAutoNum") && !part.name.is_empty();
            numbered.then(|| (part.name.clone(), value(spec, "instUuid").unwrap_or_default()))
        };
        let keys: Vec<_> = piece.parts.iter().zip(firsts).map(|(part, staff)| key(part, *staff)).collect();
        for (index, part) in piece.parts.iter_mut().enumerate() {
            if keys[index].is_none() || keys.iter().filter(|k| **k == keys[index]).count() < 2 {
                continue;
            }
            let count = keys[..=index].iter().filter(|k| **k == keys[index]).count();
            let style = infos[firsts[index]].spec.and_then(|s| value(s, "autoNum")).unwrap_or("arabicSuffix");
            part.name = match style {
                "romanSuffix" => format!("{} {}", part.name, roman(count)),
                "arabicPrefix" => format!("{count}. {}", part.name),
                "alphaSuffix" => format!("{} {}", part.name, letters(count)),
                _ => format!("{} {count}", part.name),
            };
        }
    }

    fn name_of(&self, block: Option<usize>) -> String {
        let block = block.and_then(|b| self.one("textBlock", (b, 0)));
        let raw = block.and_then(|b| self.texts.get(&("block", number(b, "textID")?)).copied());
        self.plain(raw.unwrap_or_default())
    }
}

/// What turns a pitch of an entry into a written note.
struct Pitches<'i, 'a> {
    info: &'i StaffInfo<'a>,
    key: KeySignature,
    written: KeySignature,
    /// Steps that the notes move because the key was simplified.
    respelled: i32,
}

impl Pitches<'_, '_> {
    fn write(&self, level: i32, alter: i32) -> Note {
        let transposition = &self.info.transposition;
        // Steps from C0
        let sounding = 28 + self.key.keynote() + level;
        let step = sounding + transposition.steps;
        if transposition.fifths.is_some() {
            let step = step + self.respelled;
            return Note { step, alter: alter + self.written.alteration(step), ..Note::default() };
        }
        let semitones = semitones_of(sounding) + self.key.alteration(sounding) + alter + transposition.semitones;
        Note { step, alter: semitones - semitones_of(step), ..Note::default() }
    }
}

impl Transposition {
    /// The key signature as written, and how many steps the notes move if it was simplified.
    fn written_key(&self, key: KeySignature) -> (KeySignature, i32) {
        let adjust = self.fifths.unwrap_or(0);
        let most = if adjust != 0 && self.simplify { 6 } else { 7 };
        let mut fifths = key.fifths + adjust;
        let mut steps = 0;
        while fifths.abs() > most {
            (fifths, steps) = (fifths - 12 * fifths.signum(), steps + fifths.signum());
        }
        (KeySignature { fifths, ..key }, steps)
    }
}

fn read_transposition(node: Node) -> Transposition {
    if let Some(chromatic) = child(node, "chromatic") {
        let steps: i32 = number(chromatic, "diatonic").unwrap_or(0).clamp(-28, 28);
        let alteration: i32 = number(chromatic, "alteration").unwrap_or(0).clamp(-4, 4);
        let semitones = semitones_of(steps) + alteration;
        return Transposition { steps, semitones, fifths: None, simplify: false };
    }
    let Some(key) = child(node, "keysig") else { return Transposition::default() };
    let steps: i32 = number(key, "interval").unwrap_or(0).clamp(-28, 28);
    let fifths: i32 = number(key, "adjust").unwrap_or(0).clamp(-11, 11);
    // A fifth is 4 steps and 7 semitones, an octave 7 and 12.
    let octaves = (f64::from(steps - 4 * fifths) / 7.0).round() as i32;
    let semitones = 7 * fifths + 12 * octaves;
    Transposition { steps, semitones, fifths: Some(fifths), simplify: !has(node, "noKeyOpt") }
}

/// Semitones from C to a plain note that is so many steps higher.
fn semitones_of(steps: i32) -> i32 {
    12 * steps.div_euclid(7) + [0, 2, 4, 5, 7, 9, 11][steps.rem_euclid(7) as usize]
}

/// Writes a note as its neighbor with the same sound.
fn respell(note: &mut Note, prefer_up: bool) {
    let sound = semitones_of(note.step) + note.alter;
    let neighbor = |by: i32| (note.step + by, sound - semitones_of(note.step + by));
    let (up, down) = (neighbor(1), neighbor(-1));
    let use_up = if up.1.abs() == down.1.abs() { prefer_up } else { up.1.abs() < down.1.abs() };
    (note.step, note.alter) = if use_up { up } else { down };
}

/// Says for each note of a line what its beam does. Notes join the one before them unless their
/// record says otherwise.
fn draw_beams(line: &mut Line) {
    let beamed = ["eighth", "16th", "32nd", "64th", "128th", "256th", "512th"];
    for grace in [false, true] {
        let mut groups: Vec<Vec<usize>> = Vec::new();
        let mut open = false;
        for (i, (_, event)) in line.events.iter().enumerate() {
            if event.grace != grace {
                // Grace notes don't end a beam of ordinary notes.
                open &= !grace;
                continue;
            }
            if !beamed.contains(&event.length) {
                open = false;
                continue;
            }
            if !open || line.breaks[i] {
                groups.push(Vec::new());
            }
            open = true;
            if let (Some(group), false) = (groups.last_mut(), event.notes.is_empty()) {
                group.push(i);
            }
        }
        for group in groups.iter().filter(|g| g.len() > 1) {
            for (place, i) in group.iter().enumerate() {
                line.events[*i].1.beam_drawn = Some(match place {
                    0 => "begin",
                    _ if place == group.len() - 1 => "end",
                    _ => "continue",
                });
            }
        }
    }
}

fn event_at(staves: &mut [Vec<Bar>], (staff, bar, voice, place): (usize, usize, usize, usize)) -> Option<&mut Event> {
    staves.get_mut(staff)?.get_mut(bar)?.voices[voice].get_mut(place)
}

fn lowest(a: i64, b: i64) -> (i64, i64) {
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    if a <= 0 || b <= 0 { (a.max(1), b.max(0)) } else { (a / x, b / x) }
}

fn push_text(out: &mut [(bool, String)], text: &str) {
    if let Some((_, last)) = out.last_mut() {
        last.push_str(text);
    }
}

fn tidy(words: &str) -> String {
    // Signs of music fonts mean nothing in a text font.
    let words: String = words.chars().filter(|c| !('\u{e000}'..='\u{f8ff}').contains(c)).collect();
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Fonts where letters are notes and signs. Some families have another font for their words.
fn is_music_font(name: &str) -> bool {
    is_sign_font(name) && !name.to_lowercase().contains("text")
}

fn is_sign_font(name: &str) -> bool {
    let name = name.to_lowercase();
    let known = [
        "maestro", "engraver", "petrucci", "jazz", "broadway copyist", "finale ash", "finale legacy", "sonata",
        "bravura", "petaluma", "leland", "november", "opus", "chaconne", "copyist", "seville", "finale numerics",
        "finale percussion", "finale engraver", "finale broadway",
    ];
    known.iter().any(|k| name.contains(k))
}

/// The letters that a sign for a dynamic stands for, in Finale's old fonts or in newer ones.
fn dynamic_letters(sign: char) -> Option<&'static str> {
    Some(match sign {
        'p' | '\u{e520}' => "p",
        'f' | '\u{e522}' => "f",
        'P' | '\u{e52c}' => "mp",
        'F' | '\u{e52d}' => "mf",
        'm' | '\u{e521}' => "m",
        's' | '\u{e524}' => "s",
        'z' | '\u{e525}' => "z",
        'r' | '\u{e523}' => "r",
        'n' | '\u{e526}' => "n",
        // As characters of the Mac, or as the same codes on Windows
        '\u{3c0}' | '\u{b9}' | '\u{e52b}' => "pp",
        '\u{220f}' | '\u{b8}' | '\u{e52a}' => "ppp",
        '\u{d8}' | '\u{af}' | '\u{e529}' => "pppp",
        '\u{e528}' => "ppppp",
        '\u{e527}' => "pppppp",
        '\u{192}' | '\u{c4}' | '\u{e52f}' => "ff",
        '\u{cf}' | '\u{ec}' | '\u{e530}' => "fff",
        '\u{ce}' | '\u{eb}' | '\u{e531}' => "ffff",
        '\u{e532}' => "fffff",
        '\u{e533}' => "ffffff",
        'S' | '\u{e536}' => "sf",
        '\u{c7}' | '\u{82}' | '\u{201a}' | '\u{e537}' => "sfp",
        '\u{2202}' | '\u{b6}' | '\u{e538}' => "sfpp",
        '\u{cd}' | '\u{ea}' | '\u{e534}' => "fp",
        '\u{df}' | '\u{a7}' | '\u{e539}' => "sfz",
        '\u{e7}' | '\u{8d}' | '\u{e53b}' => "sffz",
        'Z' | '\u{e535}' => "fz",
        '\u{e53c}' => "rf",
        '\u{e53d}' => "rfz",
        _ => return None,
    })
}

/// A dynamic in a text, and the words before and after it. Dynamics can also be in an ordinary
/// font, if the text is `named` one.
fn split_dynamic(segments: &[(bool, String)], named: bool) -> Option<(String, String, String)> {
    let words = |part: &[(bool, String)]| {
        tidy(&part.iter().filter(|(music, _)| !music).map(|(_, text)| text.as_str()).collect::<String>())
    };
    for (i, (_, text)) in segments.iter().enumerate().filter(|(_, (music, _))| *music) {
        let letters: Option<String> = text.trim().chars().map(dynamic_letters).collect();
        if let Some(name) = letters.filter(|l| is_dynamic(l)) {
            return Some((words(&segments[..i]), name, words(&segments[i + 1..])));
        }
    }
    let all = words(segments);
    let (first, rest) = all.split_once(' ').unwrap_or((&all, ""));
    (named && is_dynamic(first)).then(|| (String::new(), first.to_string(), rest.to_string()))
}

/// Quarter notes per minute, from a text like "♩ = 120".
fn metronome(segments: &[(bool, String)]) -> Option<f64> {
    let mut unit = None;
    let mut dotted = false;
    let mut equals = false;
    let mut digits = String::new();
    for (music, c) in segments.iter().flat_map(|(music, text)| text.chars().map(move |c| (*music, c))) {
        if equals {
            match c {
                '0'..='9' => digits.push(c),
                _ if digits.is_empty() => {}
                _ => break,
            }
            continue;
        }
        let length = match c {
            'w' if music => Some(4.0),
            'h' if music => Some(2.0),
            'q' if music => Some(1.0),
            'e' if music => Some(0.5),
            'x' if music => Some(0.25),
            '\u{eca2}' => Some(4.0),
            '\u{e1d3}' | '\u{eca3}' => Some(2.0),
            '\u{e1d5}' | '\u{eca5}' => Some(1.0),
            '\u{e1d7}' | '\u{eca7}' => Some(0.5),
            '\u{e1d9}' | '\u{eca9}' => Some(0.25),
            _ => None,
        };
        match c {
            _ if length.is_some() => unit = length,
            '.' | 'k' if music && unit.is_some() => dotted = true,
            '\u{e1e7}' | '\u{ecb7}' => dotted = true,
            '=' => equals = true,
            _ => {}
        }
    }
    let count: f64 = digits.parse().ok()?;
    Some(count * unit? * if dotted { 1.5 } else { 1.0 })
}

/// The words before "♩ = 120", which is written from its number.
fn tempo_words(segments: &[(bool, String)]) -> String {
    let mut words = String::new();
    for (music, text) in segments {
        if *music && !text.trim().is_empty() {
            break;
        }
        match text.find(|c: char| c == '=' || ('\u{e000}'..='\u{f8ff}').contains(&c)) {
            Some(end) => {
                words.push_str(&text[..end]);
                break;
            }
            None => words.push_str(text),
        }
    }
    // Some fonts for tempo marks have their notes in place of other signs.
    let words = tidy(&words);
    words.trim_end_matches(|c: char| !c.is_alphanumeric() && !".,!?)\"'".contains(c)).to_string()
}

fn rehearsal_text(style: &str, count: usize) -> String {
    match style {
        "letters" => letters(count),
        "lettersLc" => letters(count).to_lowercase(),
        "letNum" | "letNumLc" => {
            // A to Z, then A1 to Z1
            let (letter, round) = ((count.max(1) - 1) % 26 + 1, (count.max(1) - 1) / 26);
            let text = if round == 0 { letters(letter) } else { format!("{}{round}", letters(letter)) };
            if style == "letNumLc" { text.to_lowercase() } else { text }
        }
        _ => count.to_string(),
    }
}

/// A to Z, then AA to ZZ
fn letters(count: usize) -> String {
    let count = count.max(1) - 1;
    let letter = char::from(b'A' + (count % 26) as u8);
    letter.to_string().repeat((count / 26 + 1).min(4))
}

fn roman(count: usize) -> String {
    let signs = [(10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")];
    let mut left = count.min(99);
    let mut out = String::new();
    for (size, sign) in signs {
        while left >= size {
            out.push_str(sign);
            left -= size;
        }
    }
    out
}

/// The General MIDI program for Finale's id of an instrument.
fn program_of(uuid: &str) -> u8 {
    let Some(start) = uuid.get(..8) else { return 0 };
    let lines = include_str!("finale_instruments.txt").lines();
    let mut programs = lines.filter_map(|line| line.split_once(' '));
    programs.find(|(_, ids)| ids.split(' ').any(|id| id == start)).and_then(|(p, _)| p.parse().ok()).unwrap_or(0)
}
