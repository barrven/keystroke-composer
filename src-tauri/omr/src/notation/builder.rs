//! Lays the symbols of a part out into measures. Ported from homr's `music_xml/builder.py`.

use super::model::{BeamState, Measure, Note, Part, Sign, Tremolo};
use super::timing::{groups_of, measure_lengths, time_signature_of, Group};
use crate::symbol::{Length, Syllable, Symbol, WedgeEnd, EMPTY, NONE};

pub fn build(voice: &[Symbol], has_two_staves: bool) -> Part {
    let groups = groups_of(voice);
    let lengths = measure_lengths(&groups);
    let mut builder = Builder {
        division: lengths.division,
        measure_length: lengths.leading,
        after_time: lengths.after_time.into_iter(),
        part: Part {
            name: String::new(),
            sound: None,
            has_two_staves,
            measures: Vec::new(),
            divisions: lengths.division / 4,
        },
        measure: Measure::default(),
        time: 0,
        volta: 1,
        last_volta: None,
        clef_octaves: [0; 2],
        shift_octaves: [0; 2],
        rest_measures: 0,
    };
    for group in &groups {
        builder.time = builder.divisions(group.start, 0);
        builder.add(group);
    }
    let Builder { mut measure, mut part, .. } = {
        builder.finish();
        builder
    };
    if part.measures.is_empty() {
        part.measures.push(std::mem::take(&mut measure));
    }
    // A lower staff that starts later still needs its clef from the start.
    let is_lower_clef = |sign: &&(i64, Sign)| matches!(sign.1, Sign::Clef { staff: 2, .. });
    let clefs = part.measures.iter().enumerate();
    let first_lower = clefs.flat_map(|(i, m)| m.signs.iter().map(move |s| (i, s))).find(|(_, s)| is_lower_clef(s));
    if let Some((1.., (_, clef))) = first_lower {
        let clef = clef.clone();
        part.measures[0].signs.push((0, clef));
    }
    let first = &mut part.measures[0].signs;
    if !first.iter().any(|(_, sign)| matches!(sign, Sign::Time(..))) {
        let (beats, beat_type) = time_signature_of("timeSignature/4", lengths.leading);
        first.push((0, Sign::Time(beats, beat_type)));
    }
    part
}

struct Builder {
    division: i64,
    measure_length: Length,
    after_time: std::vec::IntoIter<Length>,
    part: Part,
    measure: Measure,
    /// Of the current group, in divisions.
    time: i64,
    volta: usize,
    /// The measure in which the last volta bracket ended.
    last_volta: Option<usize>,
    clef_octaves: [i32; 2],
    shift_octaves: [i32; 2],
    /// Measures that a multi-measure rest still covers.
    rest_measures: usize,
}

fn staff_of(symbol: &Symbol) -> usize {
    1 + symbol.is_lower() as usize
}

impl Builder {
    fn divisions(&self, length: Length, least: i64) -> i64 {
        (length * self.division).to_integer().max(least)
    }

    fn sign(&mut self, sign: Sign) {
        self.measure.signs.push((self.time, sign));
    }

    fn add(&mut self, group: &Group) {
        for symbol in &group.symbols {
            if let Some(mark) = &symbol.mark {
                self.sign(Sign::Mark { staff: staff_of(symbol), text: mark.clone() });
            }
            for words in &symbol.words {
                self.sign(Sign::Words { staff: staff_of(symbol), words: words.clone() });
            }
            // One that ends before the next starts comes first.
            for &end in &symbol.wedges {
                let length = if end == WedgeEnd::Stop { self.divisions(symbol.length(), 0) } else { 0 };
                self.measure.signs.push((self.time + length, Sign::Wedge { staff: staff_of(symbol), end }));
            }
        }
        let rhythm = group.rhythm();
        if group.is_multirest() {
            self.add_multirest(rhythm);
        } else if group.is_notes() {
            for symbols in group.by_position() {
                self.add_notes(&symbols, group.start);
            }
        } else if rhythm == "measureRest" {
            for symbol in &group.symbols {
                let rest = self.measure_rest(staff_of(symbol));
                self.measure.notes.push(rest);
            }
        } else if rhythm == "newline" {
            // An octave line ends with its staff, the next staff repeats it if it goes on.
            self.stop_octave_lines(self.time);
        } else if rhythm.starts_with("clef") {
            group.symbols.iter().filter(|s| s.is_clef()).for_each(|s| self.add_clef(s));
        } else if let Some(fifths) = rhythm.strip_prefix("keySignature_") {
            self.sign(Sign::Key(fifths.parse().unwrap_or(0)));
        } else if rhythm.starts_with("timeSignature") {
            self.measure_length = self.after_time.next().unwrap_or(self.measure_length);
            let (beats, beat_type) = time_signature_of(rhythm, self.measure_length);
            self.measure_length = Length::new(beats, beat_type);
            self.sign(Sign::Time(beats, beat_type));
        } else if group.is_barline() {
            self.add_barline(rhythm);
        } else if rhythm.starts_with("volta") {
            self.add_volta(rhythm);
        } else {
            for symbol in &group.symbols {
                if symbol.rhythm.starts_with("octaveShift") {
                    self.add_octave_line(symbol);
                } else {
                    self.add_dynamics(symbol);
                }
            }
        }
    }

    fn finish(&mut self) {
        if !self.measure.notes.is_empty() {
            let end = self.measure.end();
            self.stop_octave_lines(end);
            self.close_measure();
        }
    }

    fn close_measure(&mut self) {
        self.mark_whole_measure_rests();
        self.part.measures.push(std::mem::take(&mut self.measure));
        for _ in 0..std::mem::take(&mut self.rest_measures) {
            let mut filler = Measure { is_filler: true, ..Measure::default() };
            filler.notes = self.measure_rests();
            self.part.measures.push(filler);
        }
    }

    /// The measure that a barline ends: the current one, or the last if this has no notes.
    fn measure_before(&mut self) -> Option<&mut Measure> {
        if self.measure.notes.is_empty() {
            self.part.measures.last_mut()
        } else {
            Some(&mut self.measure)
        }
    }

    fn add_multirest(&mut self, rhythm: &str) {
        let digits = rhythm.trim_matches(|c: char| !c.is_ascii_digit());
        let count: usize = digits.parse().unwrap_or(0);
        if count > 0 && !self.measure.has_multirest {
            self.measure.has_multirest = true;
            let rests = self.measure_rests();
            self.measure.notes.extend(rests);
            self.rest_measures = count - 1;
        }
    }

    fn add_clef(&mut self, symbol: &Symbol) {
        let mut name = symbol.rhythm.trim_start_matches("clef_").chars();
        let (Some(sign), Some(line)) = (name.next(), name.next()) else {
            return;
        };
        let octaves = match name.as_str() {
            "_8vb" => -1,
            "_8va" => 1,
            _ => 0,
        };
        let staff = staff_of(symbol);
        self.clef_octaves[staff - 1] = octaves;
        if line.is_ascii_digit() {
            self.sign(Sign::Clef { staff, sign, line, octaves });
        }
    }

    /// Barlines and repeats. A sign that ends a measure goes to its right barline and closes it.
    /// If the measure has no notes yet, because the sign is at the start of a line or right after
    /// another one, it belongs to the measure before. The first measure stays even without notes:
    /// it is a pickup in which this part has nothing, and dropping it would shift the part.
    fn add_barline(&mut self, rhythm: &str) {
        let is_empty = self.measure.notes.is_empty();
        if rhythm == "repeatStart" {
            if !is_empty {
                self.close_measure();
            }
            self.measure.left.repeat = Some("forward");
            return;
        }
        let is_pickup = rhythm.contains("barline") && self.part.measures.is_empty();
        let ending = if is_pickup { Some(&mut self.measure) } else { self.measure_before() };
        if let Some(measure) = ending {
            match rhythm {
                "repeatEnd" | "repeatEndStart" => measure.right.repeat = Some("backward"),
                "doublebarline" => measure.right.style = Some("light-light"),
                "bolddoublebarline" => measure.right.style = Some("light-heavy"),
                _ => {}
            }
        }
        if is_pickup || !is_empty {
            self.close_measure();
        }
        if rhythm == "repeatEndStart" {
            self.measure.left.repeat = Some("forward");
        }
    }

    fn add_volta(&mut self, rhythm: &str) {
        let index = self.part.measures.len();
        if rhythm == "voltaStart" {
            let follows = self.last_volta.is_some_and(|last| last + 1 == index);
            self.volta = if follows { self.volta + 1 } else { 1 };
            self.measure.left.ending = Some(("start", self.volta));
            return;
        }
        // The end comes after the barline of the bracket's last measure.
        let kind = if rhythm == "voltaStop" { "stop" } else { "discontinue" };
        let volta = self.volta;
        let is_closed = self.measure.notes.is_empty();
        if let Some(measure) = self.measure_before() {
            measure.right.ending = Some((kind, volta));
            self.last_volta = Some(if is_closed { index - 1 } else { index });
        }
    }

    fn add_dynamics(&mut self, symbol: &Symbol) {
        let staff = staff_of(symbol);
        if let Some(mark) = symbol.rhythm.strip_prefix("dynamic_").filter(|m| *m != "empty") {
            self.sign(Sign::Dynamics { staff, mark: mark.to_string() });
        }
    }

    fn add_octave_line(&mut self, symbol: &Symbol) {
        let staff = staff_of(symbol);
        if std::mem::take(&mut self.shift_octaves[staff - 1]) != 0 {
            self.sign(Sign::OctaveShift { staff, kind: "stop" });
        }
        // MusicXML names the direction in which the notes are printed: 8va is down.
        let (octaves, kind) = match symbol.rhythm.as_str() {
            "octaveShift_8va" => (1, "down"),
            "octaveShift_8vb" => (-1, "up"),
            _ => return,
        };
        self.shift_octaves[staff - 1] = octaves;
        self.sign(Sign::OctaveShift { staff, kind });
    }

    fn stop_octave_lines(&mut self, time: i64) {
        for (i, octaves) in std::mem::take(&mut self.shift_octaves).into_iter().enumerate() {
            if octaves != 0 {
                self.measure.signs.push((time, Sign::OctaveShift { staff: i + 1, kind: "stop" }));
            }
        }
    }

    /// A rest that fills the measure, for example in a staff that is hidden in a system.
    fn measure_rest(&self, staff: usize) -> Note {
        Note {
            staff,
            voice: 1,
            is_measure_rest: true,
            duration: self.divisions(self.measure_length, 1),
            ..Note::default()
        }
    }

    fn measure_rests(&self) -> Vec<Note> {
        (1..=1 + self.part.has_two_staves as usize).map(|staff| self.measure_rest(staff)).collect()
    }

    /// A rest which is as long as the measure and alone in its position fills the measure. A whole
    /// rest alone in its staff does so in any meter.
    fn mark_whole_measure_rests(&mut self) {
        let length = self.divisions(self.measure_length, 1);
        let count = |f: &dyn Fn(&&Note) -> bool| {
            self.measure.notes.iter().filter(|n| !n.is_grace).filter(f).count()
        };
        let fills: Vec<bool> = (self.measure.notes.iter())
            .map(|rest| {
                let is_whole = rest.kern == Some(1) && rest.dots == 0;
                let on_staff = count(&|n| n.staff == rest.staff);
                let in_position =
                    count(&|n| n.staff == rest.staff && n.position == rest.position);
                rest.is_rest()
                    && !rest.is_grace
                    && rest.tuplet.is_none()
                    && ((is_whole && on_staff == 1) || (rest.duration == length && in_position == 1))
            })
            .collect();
        for (rest, _) in self.measure.notes.iter_mut().zip(fills).filter(|(_, fills)| *fills) {
            rest.is_measure_rest = true;
            rest.start = 0;
            rest.duration = length;
        }
    }

    /// The notes of one position: a chord for each length, the lowest note first, then rests.
    fn add_notes(&mut self, symbols: &[Symbol], start: Length) {
        let start = self.divisions(start, 0);
        let mut lengths: Vec<Length> = symbols.iter().map(Symbol::length).collect();
        lengths.sort();
        lengths.dedup();
        for (layer, length) in lengths.into_iter().enumerate() {
            let same = symbols.iter().filter(|s| s.length() == length);
            let (mut notes, rests): (Vec<_>, Vec<_>) =
                same.partition(|s| s.pitch != EMPTY && s.pitch != NONE);
            notes.sort_by_key(|s| pitch_of(s).map(|(step, _, octave)| (octave, "CDEFGAB".find(step))));
            let lyrics: Vec<Syllable> = notes.iter().flat_map(|s| s.lyrics.clone()).collect();
            for (i, symbol) in notes.into_iter().enumerate() {
                let mut note = self.note(symbol, layer, start);
                if i == 0 {
                    note.lyrics.clone_from(&lyrics);
                }
                self.measure.notes.push(Note { is_chord: i > 0, ..note });
            }
            // A grace note without a pitch would be a rest that takes no time.
            if let Some(rest) = rests.first().filter(|_| length > Length::from(0)) {
                let rest = self.note(rest, layer, start);
                self.measure.notes.push(rest);
            }
        }
    }

    fn note(&self, symbol: &Symbol, layer: usize, start: i64) -> Note {
        let staff = staff_of(symbol);
        let value = symbol.value();
        let is_grace = symbol.is_grace();
        let has = |name: &str| symbol.slur.split('_').any(|part| part == name);
        let mut note = Note {
            staff,
            voice: super::voices::voice_number(staff, layer),
            is_grace,
            is_cue: symbol.is_cue,
            start,
            duration: if is_grace { 0 } else { self.divisions(value.length, 1) },
            kern: Some(value.kern.max(1)),
            dots: value.dots,
            tuplet: Some(value.tuplet).filter(|t| *t != (1, 1)),
            position: symbol.position.clone(),
            slur_start: has("slurStart"),
            slur_stop: has("slurStop"),
            ..Note::default()
        };
        if let Some((step, alter, octave)) = pitch_of(symbol) {
            let octaves = self.clef_octaves[staff - 1] + self.shift_octaves[staff - 1];
            note.pitch = Some((step, alter, octave + octaves));
            note.beam_state = if has("beamStart") {
                Some(BeamState::Begin)
            } else if has("beamContinue") {
                Some(BeamState::Continue)
            } else if has("beamStop") {
                Some(BeamState::End)
            } else {
                None
            };
        }
        for mark in symbol.articulation.split('_') {
            match mark {
                "accentStrong" => note.marks.push("strong-accent"),
                "breathMark" => note.marks.push("breath-mark"),
                "trill" => note.marks.push("trill-mark"),
                "turn" => note.marks.push("inverted-turn"),
                "tremolo" => note.tremolo = Some(Tremolo::Single),
                mark => {
                    let known =
                        ["fermata", "arpeggiate", "accent", "mordent", "staccato", "staccatissimo", "tenuto"];
                    note.marks.extend(known.iter().find(|k| **k == mark));
                }
            }
        }
        if let (Some(_), Some(side)) = (note.tremolo, symbol.tremolo) {
            note.tremolo = Some(Tremolo::Between(side));
        }
        note
    }
}

fn pitch_of(symbol: &Symbol) -> Option<(char, i32, i32)> {
    let mut chars = symbol.pitch.chars();
    let step = chars.next().filter(char::is_ascii_uppercase)?;
    let octave = chars.as_str().parse().ok()?;
    let alter = match symbol.lift.as_str() {
        "#" => 1,
        "##" => 2,
        "b" => -1,
        "bb" => -2,
        _ => 0,
    };
    Some((step, alter, octave))
}
