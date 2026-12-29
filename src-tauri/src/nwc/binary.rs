//! Reader for the binary `.nwc` object stream (NoteWorthy Composer 1.55 to 2.05).
//!
//! The format is undocumented. This layout was worked out from the descriptions in the nwc2xml
//! and nwc-viewer projects and checked against real files of each accepted version; see
//! `STATUS.md` for what that covers. All integers are little-endian, and vertical positions are
//! stored with the opposite sign to `.nwctxt` (positive is down).

use super::decode_text;
use super::records::Record;

pub const MAGIC: &[u8] = b"[NoteWorthy ArtWare]\0\0\0[NoteWorthy Composer]\0";

// The high byte is the major version, the low byte the two decimals: 0x014B is 1.75.
const V155: u16 = 0x0137;
const V170: u16 = 0x0146;
const V175: u16 = 0x014B;
const V200: u16 = 0x0200;
const V201: u16 = 0x0201;
const V205: u16 = 0x0205;

const DURATIONS: [&str; 7] = ["Whole", "Half", "4th", "8th", "16th", "32nd", "64th"];
const ENDING_BARS: [&str; 5] = [
    "Section Close",
    "Master Repeat Close",
    "Single",
    "Double",
    "Open (hidden)",
];

type Result<T> = std::result::Result<T, String>;

pub fn parse(bytes: &[u8]) -> Result<Vec<Record>> {
    let mut r = Reader { bytes, at: MAGIC.len(), version: 0 };
    let version = r.u16()?;
    if ![V155, V170, V175, V200, V201, V205].contains(&version) {
        return Err(format!(
            "NoteWorthy {}.{:02} files can't be opened yet. Saving the song as .nwctxt in NoteWorthy Composer will work.",
            version >> 8,
            version & 0xFF
        ));
    }
    r.version = version;
    r.song()
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    version: u16,
}

impl Reader<'_> {
    fn take(&mut self, count: usize) -> Result<&[u8]> {
        let end = self.at.checked_add(count).filter(|&e| e <= self.bytes.len());
        let end = end.ok_or("The NoteWorthy file ends unexpectedly.")?;
        let taken = &self.bytes[self.at..end];
        self.at = end;
        Ok(taken)
    }

    fn skip(&mut self, count: usize) -> Result<()> {
        self.take(count).map(|_| ())
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn i8(&mut self) -> Result<i8> {
        Ok(self.u8()? as i8)
    }

    fn u16(&mut self) -> Result<u16> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn i16(&mut self) -> Result<i16> {
        Ok(self.u16()? as i16)
    }

    fn string(&mut self) -> Result<String> {
        self.string_until(|b| b == 0)
    }

    fn string_until(&mut self, is_end: fn(u8) -> bool) -> Result<String> {
        let len = self.bytes[self.at..].iter().position(|&b| is_end(b));
        let len = len.ok_or("The NoteWorthy file ends unexpectedly.")?;
        let text = decode_text(self.take(len)?);
        self.skip(1)?;
        Ok(text)
    }

    fn song(&mut self) -> Result<Vec<Record>> {
        self.skip(4)?;
        self.string()?; // registered user
        self.string()?;
        self.skip(10)?;

        let mut info = Record::new("SongInfo")
            .with("Title", self.string()?)
            .with("Author", self.string()?);
        if self.version >= V200 {
            info = info.with("Lyricist", self.string()?);
        }
        info = info
            .with("Copyright1", self.string()?)
            .with("Copyright2", self.string()?)
            .with("Comments", self.string()?);

        self.skip(11)?; // system and bar number options
        for _ in 0..4 {
            self.string_until(|b| b == 0 || b.is_ascii_whitespace())?; // margins
        }
        self.skip(3)?;
        let visible_staves = self.take(32)?.to_vec(); // one bit per staff
        self.skip(1)?; // allow layering

        // Some 2.x files leave out the notation typeface, and the staff count that follows the
        // fonts sits behind a varying amount of padding. Nothing in the header tells which, so
        // take the first reading in which every staff is well-formed.
        let after_layering = self.at;
        let has_typeface: &[bool] = if self.version >= V200 { &[true, false] } else { &[false] };
        let paddings: &[usize] = match self.version {
            V205.. => &[14],
            V200.. => &[1, 0],
            _ => &[0],
        };
        let mut first_error = None;
        for &typeface in has_typeface {
            for &padding in paddings {
                self.at = after_layering;
                match self.staves(typeface, padding, &visible_staves) {
                    Ok(staves) => {
                        let mut records = vec![info];
                        records.extend(staves);
                        return Ok(records);
                    }
                    Err(e) => first_error = first_error.or(Some(e)),
                }
            }
        }
        Err(first_error.unwrap_or_default())
    }

    fn staves(&mut self, typeface: bool, padding: usize, visible: &[u8]) -> Result<Vec<Record>> {
        if typeface {
            self.string()?;
        }
        self.skip(2)?; // staff height
        let fonts = if self.version <= V170 { 10 } else { 12 };
        for _ in 0..fonts {
            self.font()?;
        }
        // Some 1.70 files have all 12 fonts; otherwise the title page flag (0 or 0xFF) is next.
        if self.version == V170 && !matches!(self.bytes.get(self.at), Some(0 | 0xFF)) {
            self.font()?;
            self.font()?;
        }
        self.skip(4 + padding)?; // title page, staff labels, first page number
        let count = self.u16()? as usize;
        if count == 0 || count > visible.len() * 8 {
            return Err(self.damaged());
        }
        let mut records = Vec::new();
        for i in 0..count {
            let is_visible = visible[i / 8] & (1 << (i % 8)) != 0;
            self.staff(is_visible, &mut records)?;
        }
        if self.at != self.bytes.len() {
            return Err(self.damaged());
        }
        Ok(records)
    }

    fn damaged(&self) -> String {
        format!(
            "The NoteWorthy file has content that could not be understood (at byte {}).",
            self.at
        )
    }

    fn font(&mut self) -> Result<()> {
        self.string()?;
        self.skip(4)
    }

    fn staff(&mut self, visible: bool, out: &mut Vec<Record>) -> Result<()> {
        let mut staff = Record::new("AddStaff").with("Name", self.string()?);
        if self.version >= V200 {
            staff = staff.with("Label", self.string()?);
            self.string()?; // instrument name
            if self.version >= V205 {
                self.string()?;
            }
        }
        self.string()?; // group
        out.push(staff);

        let ending_bar = self.u8()? as usize;
        let muted = self.u8()? & 1 != 0;
        self.skip(1)?;
        let channel = self.u8()?;
        self.skip(7)?;
        let patch = self.u8()?.saturating_sub(1); // stored one higher than the text form
        self.skip(1)?;
        if self.version >= V200 {
            self.skip(8)?; // velocity of each dynamic
        }
        self.skip(6)?; // staff style and vertical size
        let lines = if self.version >= V175 { self.u8()? } else { 5 };
        let layered = self.u16()? & 1 != 0;
        let transposition = self.i16()?;
        let volume = self.i16()?;
        let pan = self.i16()?;
        // Color, plus one or two unknown bytes
        self.skip(if self.version >= V170 { 3 } else { 2 })?;
        let lyric_lines = match self.u16()? {
            0xCDCD => 0, // uninitialized in some 1.55 files
            n @ 0..=8 => n,
            _ => return Err(self.damaged()),
        };

        let ending_bar = ENDING_BARS.get(ending_bar).ok_or_else(|| self.damaged())?;
        let yes_no = |yes| if yes { "Y" } else { "N" };
        out.push(
            Record::new("StaffProperties")
                .with("EndingBar", ending_bar)
                .with("Visible", yes_no(visible))
                .with("Lines", lines)
                .with("Layer", yes_no(layered))
                .with("Muted", yes_no(muted))
                .with("Volume", volume)
                .with("StereoPan", pan)
                .with("Channel", channel as u16 + 1),
        );
        out.push(
            Record::new("StaffInstrument")
                .with("Patch", patch)
                .with("Trans", transposition),
        );

        if lyric_lines > 0 {
            self.skip(4)?; // placement and offset
            for i in 1..=lyric_lines {
                let block = self.u16()? as usize;
                if block > 0 {
                    self.skip(2)?;
                    // Two unknown bytes, then syllables that each end in a zero byte
                    let syllables = self.take(block)?.get(2..).unwrap_or_default();
                    let syllables = syllables.split(|&b| b == 0).take_while(|s| !s.is_empty());
                    let text: Vec<String> = syllables.map(decode_text).collect();
                    out.push(Record::new(&format!("Lyric{i}")).with("Text", text.join(" ")));
                }
            }
            self.skip(2)?;
        }

        self.skip(2)?;
        // The stored count is two higher than the number of objects.
        let count = self.u16()?.saturating_sub(2);
        for _ in 0..count {
            let object = self.object()?;
            out.push(object);
        }
        Ok(())
    }

    fn object(&mut self) -> Result<Record> {
        let kind = self.u16()?;
        // From 1.70 every object starts with its color and visibility.
        let visibility = if self.version >= V170 { self.u8()? & 0x07 } else { 0 };
        let record = match kind {
            0 => self.clef()?,
            1 => self.key()?,
            2 => self.bar()?,
            3 => self.ending()?,
            4 => self.instrument()?,
            5 => self.time_signature()?,
            6 => self.tempo()?,
            7 => self.dynamic()?,
            8 => self.note()?.into_record("Note"),
            9 => self.rest()?.into_record("Rest"),
            10 => self.chord()?,
            11 => self.pedal()?,
            12 => self.flow()?,
            13 => self.midi_controller()?,
            14 => self.tempo_variance()?,
            15 => self.dynamic_variance()?,
            16 => self.performance_style()?,
            17 => self.text()?,
            18 => self.rest_chord()?,
            20 if self.version >= V205 => {
                self.skip(4)?;
                Record::new("Spacer")
            }
            _ => return Err(self.damaged()),
        };
        Ok(if visibility == 3 {
            record.with("Visibility", "Never")
        } else {
            record
        })
    }

    fn named(&self, names: &[&'static str], index: usize) -> Result<&'static str> {
        names.get(index).copied().ok_or_else(|| self.damaged())
    }

    fn clef(&mut self) -> Result<Record> {
        let kind = self.u16()? as usize;
        let shift = self.u16()?;
        let kind = self.named(&["Treble", "Bass", "Alto", "Tenor", "Percussion"], kind)?;
        let clef = Record::new("Clef").with("Type", kind);
        Ok(match shift {
            0 => clef,
            1 => clef.with("OctaveShift", "Octave Up"),
            2 => clef.with("OctaveShift", "Octave Down"),
            _ => return Err(self.damaged()),
        })
    }

    fn key(&mut self) -> Result<Record> {
        // One bit per letter, A in the lowest bit
        let flats = self.u8()?;
        self.skip(1)?;
        let sharps = self.u8()?;
        self.skip(7)?;
        if self.version >= V205 {
            self.skip(2)?; // tonic
        }
        let mut names = Vec::new();
        for (bits, sign) in [(flats, 'b'), (sharps, '#')] {
            for (i, letter) in ('A'..='G').enumerate() {
                if bits & (1 << i) != 0 {
                    names.push(format!("{letter}{sign}"));
                }
            }
        }
        let signature = if names.is_empty() { "C".to_string() } else { names.join(",") };
        Ok(Record::new("Key").with("Signature", signature))
    }

    fn bar(&mut self) -> Result<Record> {
        let style = self.u8()?;
        let starts_line = style & 0x80 != 0;
        let style = style as usize & 0x1F; // the higher bits are flags
        let repeat = self.u8()?;
        const STYLES: [&str; 11] = [
            "Single",
            "Double",
            "BrokenSingle",
            "BrokenDouble",
            "SectionOpen",
            "SectionClose",
            "LocalRepeatOpen",
            "LocalRepeatClose",
            "MasterRepeatOpen",
            "MasterRepeatClose",
            "Transparent",
        ];
        // The two broken styles were inserted in 2.05, moving the later ones up.
        let index = if self.version < V205 && style >= 2 { style + 2 } else { style };
        let style = self.named(&STYLES, index)?;
        let bar = Record::new("Bar").with("Style", style);
        let bar = if starts_line { bar.with("SysBreak", "Y") } else { bar };
        Ok(if style == "LocalRepeatClose" { bar.with("Repeat", repeat) } else { bar })
    }

    fn ending(&mut self) -> Result<Record> {
        let endings = self.u8()?; // one bit per number, then the default ending
        self.skip(if self.version >= V205 { 4 } else { 1 })?;
        let mut names: Vec<_> =
            (0..7).filter(|i| endings & (1 << i) != 0).map(|i| (i + 1).to_string()).collect();
        if endings & 0x80 != 0 {
            names.push("D".to_string());
        }
        Ok(Record::new("Ending").with("Endings", names.join(",")))
    }

    fn instrument(&mut self) -> Result<Record> {
        self.skip(if self.version >= V170 { 8 } else { 6 })?;
        if self.version >= V200 {
            self.string()?;
            self.skip(9)?;
        }
        Ok(Record::new("Instrument"))
    }

    fn time_signature(&mut self) -> Result<Record> {
        let beats = self.u16()?;
        let value = self.u16()?;
        let style = self.u16()?;
        if value > 5 {
            return Err(self.damaged());
        }
        let signature = match style {
            1 => "Common".to_string(),
            2 => "AllaBreve".to_string(),
            _ => format!("{beats}/{}", 1 << value),
        };
        Ok(Record::new("TimeSig").with("Signature", signature))
    }

    fn tempo(&mut self) -> Result<Record> {
        self.skip(2)?;
        let tempo = self.u16()?;
        let base = self.u8()? as usize;
        if self.version < V170 {
            self.skip(2)?;
        }
        let text = self.string()?;
        const BASES: [&str; 6] = [
            "Eighth",
            "Eighth Dotted",
            "Quarter",
            "Quarter Dotted",
            "Half",
            "Half Dotted",
        ];
        Ok(Record::new("Tempo")
            .with("Base", self.named(&BASES, base)?)
            .with("Tempo", tempo)
            .with("Text", text))
    }

    fn dynamic(&mut self) -> Result<Record> {
        let style = if self.version >= V170 {
            self.skip(2)?;
            self.u8()?
        } else {
            let style = self.u8()? & 0x07;
            self.skip(1)?;
            style
        };
        self.skip(4)?;
        const STYLES: [&str; 8] = ["ppp", "pp", "p", "mp", "mf", "f", "ff", "fff"];
        let dynamic =
            Record::new("Dynamic").with("Style", self.named(&STYLES, style as usize & 0x1F)?);
        // 0x20 and 0x40: custom note velocity and MIDI volume
        Ok(if style & 0x60 != 0 { dynamic.with("Opts", "Velocity") } else { dynamic })
    }

    fn note(&mut self) -> Result<Timed> {
        let mut note = self.timed()?;
        let pos = self.i8()?;
        let flags = self.u8()?;
        if self.version <= V170 {
            self.skip(2)?;
        }
        if self.version >= V200 && flags & 0x40 != 0 {
            self.skip(1)?; // stem length
        }
        let accidental = match flags & 0x07 {
            0 => "#",
            1 => "b",
            2 => "n",
            3 => "x",
            4 => "v",
            _ => "",
        };
        let tie = if note.tied { "^" } else { "" };
        note.pos = Some(format!("{accidental}{}{tie}", -(pos as i32)));
        if self.version >= V200 && flags & 0x10 != 0 {
            note.opts.push("Muted");
        }
        Ok(note)
    }

    fn rest(&mut self) -> Result<Timed> {
        let rest = self.timed()?;
        self.skip(2)?; // vertical offset
        Ok(rest)
    }

    /// Rhythm and marks shared by notes, chords and rests.
    fn timed(&mut self) -> Result<Timed> {
        let modern = self.version >= V200;
        let d = self.take(6)?;
        let (base, beams, more, marks, links) = (d[0] & 0x0F, d[2], d[3], d[4], d[5]);
        let mut dur = vec![self.named(&DURATIONS, base as usize)?];
        let mut flag = |set: bool, name| {
            if set {
                dur.push(name);
            }
        };
        flag(marks & 0x01 != 0, "DblDotted");
        flag(marks & 0x05 == 0x04, "Dotted");
        flag(beams & 0x0C != 0, "Triplet");
        flag(marks & 0x02 != 0, "Staccato");
        flag(marks & 0x20 != 0, "Accent");
        flag(links & 0x04 != 0, "Tenuto");
        flag(links & 0x20 != 0, "Grace");
        flag(matches!(links & 0x03, 1 | 3), "Slur"); // 1 begins, 3 continues, 2 ends
        let mut opts = Vec::new();
        match beams & 0x03 {
            1 => opts.push("Beam=First"),
            2 => opts.push("Beam"),
            3 => opts.push("Beam=End"),
            _ => {}
        }
        match beams & 0x30 {
            0x10 => opts.push("Stem=Up"),
            0x20 => opts.push("Stem=Down"),
            _ => {}
        }
        // Older versions leave unrelated bits set here.
        if modern {
            flag(links & 0x08 != 0, "Marcato");
            flag(more & 0x10 != 0, "Staccatissimo");
            if marks & 0x40 != 0 {
                opts.push("Crescendo");
            }
            if marks & 0x80 != 0 {
                opts.push("Diminuendo");
            }
        }
        Ok(Timed {
            dur: dur.join(","),
            pos: None,
            tied: marks & 0x10 != 0,
            opts,
        })
    }

    fn chord(&mut self) -> Result<Record> {
        let mut chord = self.chord_header()?;
        let mut voices = self.chord_notes(&mut chord)?;
        // `Stem` goes with the first part, and the other one points the other way.
        let stem = |opts: &[&'static str]| opts.iter().copied().find(|o| o.starts_with("Stem="));
        if let ([a, b], Some(up)) = (&voices[..], stem(&chord.opts)) {
            if stem(&a.opts) != Some(up) && stem(&b.opts) == Some(up) {
                voices.swap(0, 1);
            }
        }
        let mut record = Record::new("Chord").with("Opts", chord.opts.join(","));
        for (part, suffix) in voices.into_iter().zip(["", "2"]) {
            record = record
                .with(&format!("Dur{suffix}"), part.dur)
                .with(&format!("Pos{suffix}"), part.pos.unwrap_or_default());
        }
        Ok(record)
    }

    fn chord_header(&mut self) -> Result<Timed> {
        let chord = self.timed()?;
        self.skip(1)?;
        let flags = self.u8()?;
        if self.version <= V170 {
            self.skip(4)?;
        }
        if self.version >= V200 && flags & 0x40 != 0 {
            self.skip(1)?; // stem length
        }
        Ok(chord)
    }

    fn rest_chord(&mut self) -> Result<Record> {
        let mut rest = self.rest()?;
        let voices = self.chord_notes(&mut rest)?;
        let mut record = Record::new("RestChord").with("Dur", &rest.dur);
        // A rest chord has a single note voice.
        if let Some(part) = voices.first() {
            let pos: Vec<_> = voices.iter().filter_map(|part| part.pos.as_deref()).collect();
            record = record.with("Dur2", &part.dur).with("Pos2", pos.join(","));
        }
        Ok(record.with("Opts", rest.opts.join(",")))
    }

    /// The noteheads of a chord grouped by rhythm.
    fn chord_notes(&mut self, parent: &mut Timed) -> Result<Vec<Timed>> {
        let count = self.u16()?;
        let mut voices: Vec<Timed> = Vec::new();
        for _ in 0..count {
            let kind = self.u16()?;
            if self.version >= V170 {
                self.skip(1)?;
            }
            if kind == 10 {
                // A rest chord holds its notes in a nested chord when there are several.
                self.chord_header()?;
                voices.extend(self.chord_notes(parent)?);
                continue;
            }
            if kind != 8 {
                return Err(self.damaged());
            }
            let note = self.note()?;
            for &opt in &note.opts {
                // Two parts can have their stems both ways; only one kind of each option is used.
                let kind = opt.split('=').next();
                if !parent.opts.iter().any(|o| o.split('=').next() == kind) {
                    parent.opts.push(opt);
                }
            }
            match voices.iter_mut().find(|part| part.dur == note.dur) {
                Some(Timed { pos: Some(positions), .. }) => {
                    positions.push(',');
                    positions.push_str(note.pos.as_deref().unwrap_or_default());
                }
                _ => voices.push(note),
            }
        }
        Ok(voices)
    }

    fn pedal(&mut self) -> Result<Record> {
        self.skip(if self.version >= V170 { 3 } else { 4 })?;
        Ok(Record::new("SustainPedal"))
    }

    fn flow(&mut self) -> Result<Record> {
        if self.version >= V170 {
            self.skip(2)?;
        }
        const STYLES: [&str; 10] = [
            "Coda", "Segno", "Fine", "ToCoda", "DaCapo", "DCalCoda", "DCalFine", "DalSegno",
            "DSalCoda", "DSalFine",
        ];
        let style = self.u16()? as usize;
        Ok(Record::new("Flow").with("Style", self.named(&STYLES, style)?))
    }

    fn midi_controller(&mut self) -> Result<Record> {
        self.skip(if self.version >= V170 { 34 } else { 32 })?;
        Ok(Record::new("MPC"))
    }

    fn tempo_variance(&mut self) -> Result<Record> {
        let style = if self.version >= V170 {
            self.skip(2)?;
            let style = self.u8()?;
            self.skip(1)?;
            style
        } else {
            let style = self.u8()? & 0x0F;
            self.skip(3)?;
            style
        };
        const STYLES: [&str; 9] = [
            "Breath Mark",
            "Fermata",
            "Accelerando",
            "Allargando",
            "Rallentando",
            "Ritardando",
            "Ritenuto",
            "Rubato",
            "Stringendo",
        ];
        Ok(Record::new("TempoVariance").with("Style", self.named(&STYLES, style as usize)?))
    }

    fn dynamic_variance(&mut self) -> Result<Record> {
        let style = if self.version >= V170 {
            self.skip(2)?;
            self.u8()?
        } else {
            let style = self.u8()? & 0x0F;
            self.skip(1)?;
            style
        };
        const STYLES: [&str; 5] =
            ["Crescendo", "Decrescendo", "Diminuendo", "Rinforzando", "Sforzando"];
        Ok(Record::new("DynamicVariance").with("Style", self.named(&STYLES, style as usize)?))
    }

    fn performance_style(&mut self) -> Result<Record> {
        let style = if self.version >= V170 {
            self.skip(2)?;
            self.u8()?
        } else {
            let style = self.u8()? & 0x1F;
            self.skip(1)?;
            style
        };
        const STYLES: [&str; 23] = [
            "Ad Libitum",
            "Animato",
            "Cantabile",
            "Con brio",
            "Dolce",
            "Espressivo",
            "Grazioso",
            "Legato",
            "Maestoso",
            "Marcato",
            "Meno mosso",
            "Poco a poco",
            "Più mosso",
            "Semplice",
            "Simile",
            "Solo",
            "Sostenuto",
            "Sotto Voce",
            "Staccato",
            "Subito",
            "Tenuto",
            "Tutti",
            "Volta Subito",
        ];
        Ok(Record::new("PerformanceStyle").with("Style", self.named(&STYLES, style as usize)?))
    }

    fn text(&mut self) -> Result<Record> {
        self.skip(if self.version >= V170 { 3 } else { 2 })?;
        Ok(Record::new("Text").with("Text", self.string()?))
    }
}

/// A note or rest whose `Dur` and `Opts` are already in `.nwctxt` form.
struct Timed {
    dur: String,
    pos: Option<String>,
    tied: bool,
    opts: Vec<&'static str>,
}

impl Timed {
    fn into_record(self, kind: &str) -> Record {
        let record = Record::new(kind)
            .with("Dur", self.dur)
            .with("Opts", self.opts.join(","));
        match self.pos {
            Some(pos) => record.with("Pos", pos),
            None => record,
        }
    }
}
