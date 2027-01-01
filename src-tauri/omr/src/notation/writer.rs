//! Writes the score as MusicXML. Ported from homr's `music_xml/writer.py`.

use std::fmt::Write;

use super::model::{Barline, Measure, Note, Part, Sign, Tremolo};
use crate::symbol::{TremoloSide, WedgeEnd};
use crate::words::Heading;

pub fn write(parts: &[Part], heading: &Heading) -> String {
    let mut xml = Xml::default();
    xml.text.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    xml.within("score-partwise version=\"4.0\"", |xml| {
        if let Some(title) = &heading.title {
            xml.within("work", |xml| xml.leaf("work-title", title));
        }
        xml.within("identification", |xml| {
            for (role, name) in [("composer", &heading.composer), ("lyricist", &heading.lyricist)] {
                if let Some(name) = name {
                    xml.leaf(&format!("creator type=\"{role}\""), name);
                }
            }
        });
        xml.within("part-list", |xml| {
            for (i, part) in parts.iter().enumerate() {
                let id = i + 1;
                xml.within(&format!("score-part id=\"P{id}\""), |xml| {
                    xml.leaf("part-name", &part.name);
                    if let Some(sound) = part.sound {
                        xml.within(&format!("score-instrument id=\"P{id}-I1\""), |xml| {
                            xml.leaf("instrument-name", &part.name)
                        });
                        xml.within(&format!("midi-instrument id=\"P{id}-I1\""), |xml| {
                            if sound.is_drums {
                                xml.leaf("midi-channel", 10);
                            }
                            xml.leaf("midi-program", sound.program + 1);
                        });
                    }
                });
            }
        });
        for (i, part) in parts.iter().enumerate() {
            xml.within(&format!("part id=\"P{}\"", i + 1), |xml| {
                for (number, measure) in part.measures.iter().enumerate() {
                    let header = (number == 0).then_some(part);
                    xml.within(&format!("measure number=\"{}\"", number + 1), |xml| {
                        MeasureWriter { xml, cursor: 0, header }.write(measure)
                    });
                }
            });
        }
    });
    xml.text
}

#[derive(Default)]
struct Xml {
    text: String,
}

impl Xml {
    /// An element with others in it. `tag` can have attributes.
    fn within(&mut self, tag: &str, write: impl FnOnce(&mut Self)) {
        let _ = write!(self.text, "<{tag}>");
        write(self);
        let _ = writeln!(self.text, "</{}>", tag.split(' ').next().unwrap_or_default());
    }

    fn leaf(&mut self, tag: &str, content: impl ToString) {
        let content = content.to_string();
        let escaped = content.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let _ = write!(self.text, "<{tag}>{escaped}</{}>", tag.split(' ').next().unwrap_or_default());
    }

    fn empty(&mut self, tag: &str) {
        let _ = write!(self.text, "<{tag}/>");
    }
}

/// Writes one voice after the other, each in the order of time, with a backup to the start of the
/// measure before the next one and a forward over gaps. Keys and times go into the first voice at
/// their time, clefs and dynamics into a voice of their staff where a note starts or ends then.
struct MeasureWriter<'a> {
    xml: &'a mut Xml,
    cursor: i64,
    /// The part, for its first measure.
    header: Option<&'a Part>,
}

enum Item<'a> {
    Signs(i64, Vec<&'a Sign>),
    Note(&'a Note),
}

impl MeasureWriter<'_> {
    fn write(mut self, measure: &Measure) {
        self.barline("left", &measure.left);
        for voice in voices(measure) {
            self.move_to(0);
            for item in voice {
                match item {
                    Item::Signs(time, signs) => {
                        self.move_to(time);
                        self.signs(&signs);
                    }
                    Item::Note(note) => {
                        if !note.is_chord {
                            self.move_to(note.start);
                            self.cursor = note.end();
                        }
                        write_note(self.xml, note);
                    }
                }
            }
        }
        self.move_to(self.cursor.max(measure.end()));
        self.barline("right", &measure.right);
    }

    fn move_to(&mut self, time: i64) {
        let (tag, distance) = match time - self.cursor {
            0 => return,
            d if d < 0 => ("backup", -d),
            d => ("forward", d),
        };
        self.xml.within(tag, |xml| xml.leaf("duration", distance));
        self.cursor = time;
    }

    fn signs(&mut self, signs: &[&Sign]) {
        let header = self.header.take();
        let is_attribute = |s: &&&Sign| matches!(s, Sign::Clef { .. } | Sign::Key(_) | Sign::Time(..));
        if header.is_some() || signs.iter().any(|s| is_attribute(&s)) {
            self.xml.within("attributes", |xml| {
                if let Some(part) = header {
                    xml.leaf("divisions", part.divisions);
                }
                for sign in signs {
                    if let Sign::Key(fifths) = sign {
                        xml.within("key", |xml| xml.leaf("fifths", fifths));
                    }
                }
                for sign in signs {
                    if let Sign::Time(beats, beat_type) = sign {
                        xml.within("time", |xml| {
                            xml.leaf("beats", beats);
                            xml.leaf("beat-type", beat_type);
                        });
                    }
                }
                if header.is_some_and(|part| part.has_two_staves) {
                    xml.leaf("staves", 2);
                    xml.leaf("part-symbol", "brace");
                }
                for wanted in [1, 2] {
                    for sign in signs {
                        let Sign::Clef { staff, sign, line, octaves } = sign else {
                            continue;
                        };
                        if *staff == wanted {
                            xml.within(&format!("clef number=\"{staff}\""), |xml| {
                                xml.leaf("sign", sign);
                                xml.leaf("line", line);
                                if *octaves != 0 {
                                    xml.leaf("clef-octave-change", octaves);
                                }
                            });
                        }
                    }
                }
                let semitones = header.and_then(|part| part.sound).map_or(0, |sound| sound.semitones);
                if semitones != 0 {
                    write_transposition(xml, semitones);
                }
            });
        }
        for sign in signs {
            self.direction(sign);
        }
    }

    fn direction(&mut self, sign: &Sign) {
        let (staff, above) = match sign {
            Sign::Dynamics { staff, .. } | Sign::Wedge { staff, .. } => (staff, false),
            Sign::Words { staff, words } => (staff, words.is_above),
            Sign::Mark { staff, .. } => (staff, true),
            Sign::OctaveShift { staff, kind } => (staff, *kind != "up"),
            _ => return,
        };
        let placement = if above { "above" } else { "below" };
        self.xml.within(&format!("direction placement=\"{placement}\""), |xml| {
            if let Sign::Words { words, .. } = sign {
                if !words.text.is_empty() {
                    xml.within("direction-type", |xml| xml.leaf("words", &words.text));
                }
                if let Some(beats) = words.tempo {
                    xml.within("direction-type", |xml| {
                        xml.within("metronome", |xml| {
                            xml.leaf("beat-unit", "quarter");
                            xml.leaf("per-minute", beats);
                        });
                    });
                }
                xml.leaf("staff", staff);
                return;
            }
            xml.within("direction-type", |xml| match sign {
                Sign::Dynamics { mark, .. } => xml.within("dynamics", |xml| xml.empty(mark)),
                Sign::Mark { text, .. } => xml.leaf("rehearsal", text),
                Sign::Wedge { end, .. } => {
                    let kind = match end {
                        WedgeEnd::Crescendo => "crescendo",
                        WedgeEnd::Diminuendo => "diminuendo",
                        WedgeEnd::Stop => "stop",
                    };
                    xml.empty(&format!("wedge type=\"{kind}\" number=\"{staff}\""))
                }
                Sign::OctaveShift { kind, .. } => {
                    xml.empty(&format!("octave-shift type=\"{kind}\" size=\"8\" number=\"{staff}\""))
                }
                _ => {}
            });
            xml.leaf("staff", staff);
        });
    }

    fn barline(&mut self, location: &str, barline: &Barline) {
        if barline.style.is_none() && barline.ending.is_none() && barline.repeat.is_none() {
            return;
        }
        self.xml.within(&format!("barline location=\"{location}\""), |xml| {
            if let Some(style) = barline.style {
                xml.leaf("bar-style", style);
            }
            if let Some((kind, number)) = barline.ending {
                xml.empty(&format!("ending number=\"{number}\" type=\"{kind}\""));
            }
            if let Some(direction) = barline.repeat {
                xml.empty(&format!("repeat direction=\"{direction}\""));
            }
        });
    }
}

/// How far a part sounds from its notes.
fn write_transposition(xml: &mut Xml, semitones: i32) {
    const STEPS: [i32; 12] = [0, 1, 1, 2, 2, 3, 3, 4, 5, 5, 6, 6];
    let (octaves, chromatic) = (semitones / 12, semitones % 12);
    xml.within("transpose", |xml| {
        xml.leaf("diatonic", STEPS[chromatic.unsigned_abs() as usize] * chromatic.signum());
        xml.leaf("chromatic", chromatic);
        if octaves != 0 {
            xml.leaf("octave-change", octaves);
        }
    });
}

/// What to write for each voice, in order.
fn voices(measure: &Measure) -> Vec<Vec<Item<'_>>> {
    let mut numbers: Vec<usize> = measure.notes.iter().map(|n| n.voice).collect();
    numbers.sort();
    numbers.dedup();
    if numbers.is_empty() {
        numbers.push(1);
    }
    let mut signs: Vec<Vec<(i64, Vec<&Sign>)>> = vec![Vec::new(); numbers.len()];
    for (time, sign) in &measure.signs {
        let voice = sign.staff().map_or(0, |staff| {
            let on_staff = || measure.notes.iter().filter(move |n| n.staff == staff);
            let then = on_staff().filter(|n| *time > 0 && (n.start == *time || n.end() == *time));
            let voice = then.map(|n| n.voice).min().or(on_staff().map(|n| n.voice).min());
            voice.and_then(|v| numbers.iter().position(|n| *n == v)).unwrap_or(0)
        });
        match signs[voice].iter_mut().find(|(t, _)| t == time) {
            Some((_, group)) => group.push(sign),
            None => signs[voice].push((*time, vec![sign])),
        }
    }
    let mut result: Vec<Vec<Item>> = Vec::new();
    for (number, mut signs) in numbers.into_iter().zip(signs) {
        signs.sort_by_key(|(time, _)| *time);
        let mut notes: Vec<&Note> = measure.notes.iter().filter(|n| n.voice == number).collect();
        // Stable, so grace notes stay before their note and the notes of a chord together.
        notes.sort_by_key(|n| n.start);
        let mut signs = signs.into_iter().peekable();
        let mut voice = Vec::new();
        for note in notes {
            while let Some((time, group)) = signs.next_if(|(time, _)| *time <= note.start) {
                voice.push(Item::Signs(time, group));
            }
            voice.push(Item::Note(note));
        }
        voice.extend(signs.map(|(time, group)| Item::Signs(time, group)));
        result.push(voice);
    }
    result
}

fn write_note(xml: &mut Xml, note: &Note) {
    xml.within(if note.is_hidden { "note print-object=\"no\"" } else { "note" }, |xml| {
        if note.is_grace {
            xml.empty("grace");
        }
        if note.is_cue {
            xml.empty("cue");
        }
        if note.is_chord {
            xml.empty("chord");
        }
        match note.pitch {
            None if note.is_measure_rest => xml.empty("rest measure=\"yes\""),
            None => xml.empty("rest"),
            Some((step, alter, octave)) => xml.within("pitch", |xml| {
                xml.leaf("step", step);
                if alter != 0 {
                    xml.leaf("alter", alter);
                }
                xml.leaf("octave", octave);
            }),
        }
        if !note.is_grace {
            xml.leaf("duration", note.duration);
        }
        let ties = [(note.tie_stop, "stop"), (note.tie_start, "start")];
        let ties = ties.into_iter().filter(|(is_tied, _)| *is_tied).map(|(_, kind)| kind);
        for kind in ties.clone() {
            xml.empty(&format!("tie type=\"{kind}\""));
        }
        xml.leaf("voice", note.voice);
        if let Some(kern) = note.kern {
            let name = match kern {
                0 | 1 => "whole",
                2 => "half",
                4 => "quarter",
                8 => "eighth",
                16 => "16th",
                32 => "32nd",
                64 => "64th",
                _ => "128th",
            };
            xml.leaf(if note.is_cue { "type size=\"cue\"" } else { "type" }, name);
        }
        (0..note.dots).for_each(|_| xml.empty("dot"));
        if let Some((actual, normal)) = note.tuplet {
            xml.within("time-modification", |xml| {
                xml.leaf("actual-notes", actual);
                xml.leaf("normal-notes", normal);
            });
        }
        xml.leaf("staff", note.staff);
        for (i, beam) in note.beams.iter().enumerate() {
            xml.leaf(&format!("beam number=\"{}\"", i + 1), beam);
        }

        write_notations(xml, note, ties);
        for syllable in &note.lyrics {
            let part = match (syllable.continues, syllable.goes_on) {
                (false, false) => "single",
                (false, true) => "begin",
                (true, true) => "middle",
                (true, false) => "end",
            };
            xml.within(&format!("lyric number=\"{}\"", syllable.verse), |xml| {
                xml.leaf("syllabic", part);
                xml.leaf("text", &syllable.text);
            });
        }
    });
}

fn write_notations(xml: &mut Xml, note: &Note, ties: impl Iterator<Item = &'static str>) {
    let slurs = [(note.slur_stop, "stop"), (note.slur_start, "start")];
    let is_ornament = |mark: &&&str| ["trill-mark", "inverted-turn"].contains(*mark);
    let is_direct = |mark: &&&str| ["fermata", "arpeggiate"].contains(*mark);
    let ornaments: Vec<_> = note.marks.iter().filter(is_ornament).collect();
    let direct: Vec<_> = note.marks.iter().filter(is_direct).collect();
    let articulations: Vec<_> =
        note.marks.iter().filter(|m| !is_ornament(m) && !is_direct(m)).collect();
    if note.marks.is_empty()
        && note.tremolo.is_none()
        && !(note.tie_start || note.tie_stop || note.slur_start || note.slur_stop)
    {
        return;
    }
    xml.within("notations", |xml| {
        for kind in ties {
            xml.empty(&format!("tied type=\"{kind}\""));
        }
        for (_, kind) in slurs.iter().filter(|(is_slurred, _)| *is_slurred) {
            xml.empty(&format!("slur type=\"{kind}\" number=\"{}\"", note.staff));
        }
        if !ornaments.is_empty() || note.tremolo.is_some() {
            xml.within("ornaments", |xml| {
                ornaments.iter().for_each(|mark| xml.empty(mark));
                if let Some(tremolo) = note.tremolo {
                    let kind = match tremolo {
                        Tremolo::Single => "single",
                        Tremolo::Between(TremoloSide::Start) => "start",
                        Tremolo::Between(TremoloSide::Stop) => "stop",
                    };
                    xml.leaf(&format!("tremolo type=\"{kind}\""), 3);
                }
            });
        }
        if !articulations.is_empty() {
            xml.within("articulations", |xml| articulations.iter().for_each(|m| xml.empty(m)));
        }
        direct.iter().for_each(|mark| xml.empty(mark));
    });
}
