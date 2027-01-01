use super::*;
use crate::endings::EndingPasses;
use crate::jumps::FlowMark;
use crate::lyrics::Lyric;
use crate::model::*;
use crate::texts::StaffText;
use crate::tuplets::Tuplet;

/// Small deterministic generator, so a failing score can be reproduced from its seed.
pub(crate) struct Rng(pub(crate) u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    /// Without using up a number, so that the scores of all seeds stay as they were.
    fn is_cue(&self) -> bool {
        (self.0 >> 20) % 5 == 0
    }

    fn pick<T: Copy>(&mut self, options: &[T]) -> T {
        options[self.below(options.len())]
    }

    fn duration(&mut self) -> Duration {
        use DurationBase::*;
        Duration {
            base: self.pick(&[Whole, Half, Quarter, Eighth, Sixteenth, ThirtySecond, SixtyFourth]),
            dots: self.below(3) as u8,
            tuplet: self.chance(30).then(|| self.pick(&[(3, 2), (3, 2), (5, 4), (7, 4), (4, 3), (6, 4), (9, 8), (2, 3)]))
                .and_then(|(actual, normal)| Tuplet::new(actual, normal)),
            fills_bar: None,
            bars: 1,
        }
    }

    fn beam(&mut self) -> BeamMode {
        use BeamMode::*;
        self.pick(&[Auto, Auto, Auto, Join, Break, Flag])
    }

    fn note(&mut self) -> NoteEvent {
        use Accidental::*;
        NoteEvent {
            pos: self.below(25) as i32 - 12,
            duration: self.duration(),
            accidental: self
                .chance(40)
                .then(|| self.pick(&[DoubleFlat, Flat, Natural, Sharp, DoubleSharp])),
            tie: self.chance(25),
            slur: self.chance(40),
            articulations: Articulations {
                staccato: self.chance(20),
                accent: self.chance(20),
                tenuto: self.chance(20),
            },
            beam: self.beam(),
            stem: self.pick(&[StemMode::Auto, StemMode::Auto, StemMode::Up, StemMode::Down]),
            grace: false,
            cue: false,
            lyrics: Vec::new(),
        }
    }

    fn lyrics(&mut self) -> Vec<Lyric> {
        let mut lyrics = Vec::new();
        for verse in 0..3 {
            if self.chance(20) {
                let text = self.pick(&["la", "1. A", " <b> ", "’Twas", "_"]).to_string();
                lyrics.push(Lyric { verse, text, hyphen: self.chance(40) });
            }
        }
        lyrics
    }

    fn item(&mut self) -> StaffItem {
        use BarlineType::*;
        use ClefType::*;
        use DynamicMarking::*;
        match self.below(25) {
            0 => StaffItem::Clef(self.pick(&[Treble, Bass, Alto, Tenor, Percussion])),
            1 => StaffItem::KeySignature(self.below(15) as i8 - 7),
            2 => StaffItem::TimeSignature {
                numerator: 1 + self.below(12) as u8,
                denominator: self.pick(&[1, 2, 4, 8, 16]),
            },
            3..=5 => StaffItem::Barline(self.pick(&[
                Single, Single, Double, RepeatStart, RepeatEnd, Final,
            ])),
            6..=11 => StaffItem::Note(NoteEvent { grace: self.chance(20), cue: self.is_cue(), lyrics: self.lyrics(), ..self.note() }),
            12..=14 => {
                let (grace, cue) = (self.chance(20), self.is_cue());
                let mut notes: Vec<NoteEvent> = Vec::new();
                while notes.len() < 2 + self.0 as usize % 2 {
                    let note = NoteEvent { grace, cue, ..self.note() };
                    if notes.iter().all(|n| n.pos != note.pos) {
                        notes.push(note);
                    }
                }
                notes.sort_by_key(|n| n.pos);
                notes[0].lyrics = self.lyrics();
                let mut chord = StaffItem::Chord(notes);
                chord.set_beam_mode(self.beam());
                chord.set_stem_mode(self.pick(&[StemMode::Auto, StemMode::Up, StemMode::Down]));
                chord
            }
            15 => StaffItem::Rest(self.duration()),
            16 => StaffItem::Space(self.duration()),
            // Hairpin ends need no matching start: deleting items can leave them on their own.
            17 => StaffItem::Dynamic(self.pick(&[
                Ppp, Pp, P, Mp, Mf, F, Ff, Fff, CrescendoStart, CrescendoEnd, DiminuendoStart,
                DiminuendoEnd,
            ])),
            18 => {
                let bpm = 1 + self.below(400) as u16;
                let words = ["", "", "Andante", "Fine", " a < b  & \"c\" "][usize::from(bpm % 5)];
                StaffItem::Tempo(TempoMark { bpm, words: words.to_string() })
            },
            19 => StaffItem::Ending(EndingPasses {
                numbers: self.below(256) as u8,
                after_jump: self.chance(20),
            }),
            20 => StaffItem::Fermata,
            22 => StaffItem::LineBreak,
            23 => StaffItem::Rehearsal(self.pick(&["A", "12", "Trio <&> 2"]).to_string()),
            21 => StaffItem::Flow(self.pick(&FlowMark::ALL)),
            _ => StaffItem::Text(StaffText {
                text: self.pick(&["", "dolce", " a < b & \"c\" > d ", "Zoë\n♭7", "]]>"]).to_string(),
                below: self.chance(50),
            }),
        }
    }

    fn add_voices(&mut self, score: &mut Score) {
        for index in (0..score.staves.len()).rev() {
            for voice in [Voice::Bottom, Voice::Middle] {
                if self.chance(40) {
                    let items = (0..self.below(40)).map(|_| self.item()).collect();
                    let staff = Staff { voice, items, ..score.staves[index].clone() };
                    score.staves.insert(index + 1, staff);
                }
            }
        }
    }

    fn join_staves(&mut self, score: &mut Score) {
        let mut joins = crate::staff_groups::joins(&score.staves);
        for join in &mut joins {
            *join = self.pick(&[StaffJoin::Apart, StaffJoin::Brace, StaffJoin::Bracket, StaffJoin::Choir]);
        }
        crate::staff_groups::even_out(&mut joins);
        crate::staff_groups::set_joins(&mut score.staves, &joins);
    }

    pub(crate) fn score(&mut self) -> Score {
        let mut score = Score::new_starter();
        score.metadata.title = self.pick(&["", "Étude <1> & \"2\"", "  spaced  "]).to_string();
        score.metadata.composer = self.pick(&["", "A. Composer"]).to_string();
        score.metadata.lyricist = self.pick(&["", "A. Poet"]).to_string();
        score.metadata.comments = self.pick(&["", "Two\nlines <&>"]).to_string();
        score.metadata.copyright = self.pick(&["", "© 2026"]).to_string();
        score.metadata.margin_left = self.below(1000) as f32 / 7.0;
        score.tempo_map.base_bpm = 1 + self.below(300) as u16;
        if self.chance(20) {
            score.tempo_map.changes.push(TempoChange {
                staff_index: 0,
                item_index: self.below(9),
                bpm: 90,
            });
        }
        for staff in &mut score.staves {
            staff.transposition = self.below(49) as i8 - 24;
            staff.instrument = MidiPatch {
                bank: self.below(16384) as u16,
                program: self.below(128) as u8,
                channel: self.below(16) as u8,
                volume: self.below(128) as u8,
                pan: self.below(128) as u8,
            };
            if self.chance(20) {
                staff.items.clear();
            }
            for _ in 0..self.below(40) {
                let item = self.item();
                staff.items.push(item);
            }
        }
        if self.chance(50) {
            self.add_voices(&mut score);
        }
        crate::rehearsal::settle(&mut score, &mut Default::default());
        crate::voices::sync(&mut score, &mut Default::default());
        self.join_staves(&mut score);
        score
    }
}

fn reopen(score: &Score) -> MusicXmlImport {
    import_musicxml(export_musicxml(score).as_bytes()).expect("our own file reopens")
}

#[test]
fn random_scores_survive_a_save_and_reopen() {
    std::thread::scope(|scope| {
        for lane in 0..4 {
            scope.spawn(move || {
                for seed in (lane..5000).step_by(4) {
                    let score = Rng(seed).score();
                    let back = reopen(&score);
                    assert_eq!(back.score, score, "seed {seed}\n{}", export_musicxml(&score));
                    assert!(back.unsupported.is_empty(), "seed {seed}: {:?}", back.unsupported);
                }
            });
        }
    });
}

#[test]
fn what_was_moved_by_hand_survives_a_save_and_reopen() {
    use crate::arrange::{Heading, HeadingMove, Move, Offset, Part};
    for seed in 0..300 {
        let mut rng = Rng(seed);
        let mut score = rng.score();
        let by = Offset { dx: -35, dy: 120 };
        score.metadata.heading_moves = vec![HeadingMove { heading: Heading::Title, by }];
        for staff in &mut score.staves {
            staff.layout.gap = 50;
            let parts = [Part::Mark, Part::Column, Part::Slur, Part::Wedge, Part::Syllable(1), Part::Line];
            let indices = (0..staff.items.len()).step_by(3);
            staff.layout.moves = indices.zip(parts).map(|(index, part)| Move { index, part, by }).collect();
        }
        let back = reopen(&score);
        assert_eq!(back.score, score, "seed {seed}");
        assert!(back.unsupported.is_empty());
        // Another program may have changed the notes.
        let other = export_musicxml(&score).replace(APP_NAME, "Something Else");
        let other = import_musicxml(other.as_bytes()).unwrap().score;
        assert!(!crate::arrange::is_arranged(&other));
        let json = crate::ksc::serialize_ksc(&score).unwrap();
        assert_eq!(crate::ksc::deserialize_ksc(&json).unwrap(), score);
    }
}

/// Writes sample files for checking against the official schema and other readers:
/// `KC_SAMPLE_DIR=/tmp/out cargo test write_samples -- --ignored`
#[test]
#[ignore]
fn write_samples() {
    let dir = std::env::var("KC_SAMPLE_DIR").expect("KC_SAMPLE_DIR");
    for seed in 0..200 {
        let path = format!("{dir}/{seed}.musicxml");
        std::fs::write(path, export_musicxml(&Rng(seed).score())).unwrap();
    }
}

/// Wraps measures in a one-part score from some other program.
fn foreign(measures: &str) -> MusicXmlImport {
    let xml = format!(
        r#"<?xml version="1.0"?><!DOCTYPE score-partwise PUBLIC "x" "y">
        <score-partwise><identification><encoding><software>Other</software></encoding>
        </identification><part-list><score-part id="P1"><part-name>Flute</part-name></score-part>
        </part-list><part id="P1">{measures}</part></score-partwise>"#
    );
    import_musicxml(xml.as_bytes()).expect("import")
}

fn note(pitch: &str, body: &str) -> String {
    let (step, octave) = pitch.split_at(1);
    let (duration, kind) = (2, "quarter");
    format!(
        "<note><pitch><step>{step}</step>{}<octave>{}</octave></pitch>\
         <duration>{duration}</duration>{body}<type>{kind}</type></note>",
        if octave.starts_with('#') { "<alter>1</alter>" } else { "" },
        octave.trim_start_matches('#'),
    )
}

const START: &str = "<attributes><divisions>2</divisions><key><fifths>0</fifths></key>\
    <time><beats>2</beats><beat-type>4</beat-type></time>\
    <clef><sign>G</sign><line>2</line></clef></attributes>";

fn notes(staff: &Staff) -> Vec<&NoteEvent> {
    staff
        .items
        .iter()
        .filter_map(|i| match i {
            StaffItem::Note(n) => Some(n),
            _ => None,
        })
        .collect()
}

#[test]
fn reads_another_programs_file() {
    let import = foreign(&format!(
        "<measure number=\"1\"><barline location=\"left\"><repeat direction=\"forward\"/></barline>\
         {START}{}{}</measure><measure number=\"2\"><note><rest measure=\"yes\"/>\
         <duration>4</duration></note><barline location=\"right\"><bar-style>light-heavy</bar-style>\
         <repeat direction=\"backward\"/></barline></measure>",
        note("B4", ""),
        note("A#4", ""),
    ));
    let staff = &import.score.staves[0];
    assert_eq!(staff.name, "Flute");
    let kinds: Vec<_> = staff.items.iter().collect();
    assert_eq!(kinds[0], &StaffItem::Clef(ClefType::Treble));
    assert_eq!(kinds[3], &StaffItem::Barline(BarlineType::RepeatStart));
    // The file leaves out the printed accidental, but the pitch must still sound sharp.
    assert_eq!(notes(staff)[1].accidental, Some(Accidental::Sharp));
    assert_eq!(notes(staff)[1].pos, -1);
    assert_eq!(kinds[6], &StaffItem::Barline(BarlineType::Single));
    assert_eq!(kinds[7], &StaffItem::Rest(crate::bar_rests::bar_rest((2, 4))));
    assert_eq!(kinds[8], &StaffItem::Barline(BarlineType::RepeatEnd));
}

#[test]
fn tied_accidentals_cross_the_barline() {
    let import = foreign(&format!(
        "<measure>{START}{}{}</measure><measure>{}{}</measure>",
        note("C5", ""),
        note("F#4", "<tie type=\"start\"/>"),
        note("F#4", "<tie type=\"stop\"/>"),
        note("F4", ""),
    ));
    let accidentals: Vec<_> = notes(&import.score.staves[0]).iter().map(|n| n.accidental).collect();
    assert_eq!(accidentals, [None, Some(Accidental::Sharp), None, None]);
}

#[test]
fn second_voice_stays_on_the_staff_and_second_staff_becomes_one() {
    let import = foreign(&format!(
        "<measure>{START}{}{}<backup><duration>4</duration></backup>\
         <forward><duration>2</duration></forward>{}\
         <backup><duration>4</duration></backup>{}</measure>",
        note("C5", "<voice>1</voice>"),
        note("D5", "<voice>1</voice>"),
        note("E4", "<voice>2</voice>"),
        note("C3", "<voice>5</voice>").replace("</note>", "<staff>2</staff></note>"),
    ));
    let staves = &import.score.staves;
    let names: Vec<_> = staves.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Flute", "Flute", "Flute (staff 2)"]);
    let voices: Vec<_> = staves.iter().map(|s| s.voice).collect();
    assert_eq!(voices, [Voice::Top, Voice::Bottom, Voice::Top]);
    // Voice 2 enters on beat 2, so a rest fills beat 1.
    let quarter = StaffItem::Rest(Duration::default());
    assert_eq!(staves[1].items[3], quarter);
    assert!(matches!(staves[1].items[4], StaffItem::Note(_)));
    assert_eq!(staves[2].items.iter().filter(|i| **i == quarter).count(), 1);
}

#[test]
fn names_what_it_cannot_keep() {
    let import = foreign(&format!(
        "<measure>{START}{}<note><grace slash=\"yes\"/><pitch><step>C</step><octave>4</octave></pitch></note>\
         <note><rest/><duration>2</duration><lyric><text>la</text></lyric></note>\
         <harmony/></measure>",
        note("C5", ""),
    ));
    assert_eq!(import.unsupported, ["slashes through grace notes", "lyrics on rests", "chord symbols"]);
}

#[test]
fn cue_notes_stay_cue_notes() {
    let cue = note("C5", "").replacen("<note>", "<note><cue/>", 1);
    let import = foreign(&format!("<measure>{START}{cue}{}</measure>", note("B4", "")));
    assert!(import.unsupported.is_empty(), "{:?}", import.unsupported);
    let cues: Vec<_> = notes(&import.score.staves[0]).iter().map(|n| n.cue).collect();
    assert_eq!(cues, [true, false]);
}

#[test]
fn grace_notes_take_no_time() {
    let grace = "<note><grace/><pitch><step>C</step><octave>5</octave></pitch><type>16th</type>\
        </note>";
    let import = foreign(&format!("<measure>{START}{grace}{}{}</measure>", note("B4", ""), note("A4", "")));
    assert!(import.unsupported.is_empty());
    let staff = &import.score.staves[0];
    let graces: Vec<_> = notes(staff).iter().map(|n| n.grace).collect();
    assert_eq!(graces, [true, false, false]);
    assert_eq!(notes(staff)[0].duration.base, DurationBase::Sixteenth);
    assert!(crate::spacing::miscounted_bars(staff).is_empty());
}

#[test]
fn reads_and_writes_endings() {
    let import = foreign(&format!(
        "<measure>{START}{}{}</measure>\
         <measure><barline location=\"left\"><ending number=\"1, 2\" type=\"start\"/></barline>{}\
         <barline location=\"right\"><ending number=\"1, 2\" type=\"stop\"/>\
         <repeat direction=\"backward\"/></barline></measure>\
         <measure><barline location=\"left\"><ending number=\"3\" type=\"start\"/></barline>{}\
         </measure>",
        note("B4", ""),
        note("A4", ""),
        note("G4", ""),
        note("F4", ""),
    ));
    assert!(import.unsupported.is_empty(), "{:?}", import.unsupported);
    let items = &import.score.staves[0].items;
    let endings = items.iter().enumerate().filter_map(|(i, item)| match item {
        StaffItem::Ending(passes) => Some((i, passes.list())),
        _ => None,
    });
    let endings: Vec<_> = endings.collect();
    assert_eq!(endings, [(6, "1, 2".to_string()), (9, "3".to_string())]);

    let xml = export_musicxml(&import.score);
    for kind in ["start", "stop"] {
        assert!(xml.contains(&format!("<ending number=\"1, 2\" type=\"{kind}\"/>")));
    }
    assert!(xml.contains("<ending number=\"3\" type=\"discontinue\"/>"));
}

#[test]
fn reads_and_writes_fermatas_and_jumps() {
    let direction = |inside: &str, sound: &str| {
        format!("<direction><direction-type>{inside}</direction-type>{sound}</direction>")
    };
    let import = foreign(&format!(
        "<measure>{START}{}{}{}</measure>\
         <measure>{}{}<note><rest/><duration>2</duration><type>quarter</type><notations><fermata/>\
         </notations></note><barline location=\"right\"><bar-style>light-heavy</bar-style><fermata/>\
         </barline></measure>",
        direction("<segno/>", "<sound segno=\"1\"/>"),
        note("B4", "<notations><fermata type=\"upright\"/></notations>"),
        note("A4", ""),
        // At the start of the bar, but meant for its end
        direction("<words>D.S. al Fine</words>", "<sound dalsegno=\"1\"/>"),
        note("G4", ""),
    ));
    assert!(import.unsupported.is_empty(), "{:?}", import.unsupported);
    let items = &import.score.staves[0].items;
    assert_eq!(items[3], StaffItem::Flow(FlowMark::Segno));
    assert_eq!(items[5], StaffItem::Fermata);
    let end = [
        StaffItem::Rest(Duration::default()),
        StaffItem::Fermata,
        StaffItem::Flow(FlowMark::DalSegnoAlFine),
        StaffItem::Barline(BarlineType::Final),
        StaffItem::Fermata,
    ];
    assert_eq!(items[9..], end);

    let xml = export_musicxml(&import.score);
    assert_eq!(xml.matches("<fermata/>").count(), 3);
    assert!(xml.contains("<sound dalsegno=\"segno\"/>") && !xml.contains("keystroke-composer fermata"));

    // Words alone are enough, and older saves of ours have only those
    let words = foreign(&format!("<measure>{START}{}{}</measure>", note("B4", ""), direction("<words>Da Capo al Coda</words>", "")));
    assert!(words.score.staves[0].items.contains(&StaffItem::Flow(FlowMark::DaCapoAlCoda)));
    let mut old = Score::new_starter();
    old.staves[0].items.push(StaffItem::Text(StaffText::above("Fine")));
    // Typed as text, it stays one.
    assert_eq!(reopen(&old).score, old);
    let before = export_musicxml(&old).replace("<?keystroke-composer text?>", "");
    let import = import_musicxml(before.as_bytes()).unwrap();
    assert_eq!(import.score.staves[0].items[3], StaffItem::Flow(FlowMark::Fine));
}

#[test]
fn text_keeps_its_side_of_the_staff() {
    let words = |attributes: &str, height: &str| {
        format!("<direction{attributes}><direction-type><words{height}>dolce</words></direction-type></direction>")
    };
    for (attributes, height, below) in [
        (" placement=\"above\"", "", false),
        (" placement=\"below\"", " default-y=\"20\"", true),
        ("", " default-y=\"-70\"", true),
        ("", " default-y=\"15\"", false),
        ("", "", false),
    ] {
        let import = foreign(&format!("<measure>{START}{}{}</measure>", words(attributes, height), note("B4", "")));
        let text = StaffItem::Text(StaffText { text: "dolce".into(), below });
        assert!(import.score.staves[0].items.contains(&text), "{attributes} {height}");
    }
}

#[test]
fn reads_lyrics() {
    let lyric = |number: &str, syllabic: &str, text: &str| {
        format!("<lyric{number}><syllabic>{syllabic}</syllabic><text>{text}</text><extend/></lyric></note>")
    };
    let first = lyric(" number=\"part1verse2\"", "begin", "Glo").replace("</note>", "")
        + &lyric("", "single", " Oh ");
    let import = foreign(&format!(
        "<measure>{START}{}{}</measure>",
        note("C5", "").replace("</note>", &first),
        note("D5", "").replace("</note>", "<lyric><extend/></lyric></note>"),
    ));
    assert!(import.unsupported.is_empty());
    let staff = &import.score.staves[0];
    let texts: Vec<_> =
        notes(staff)[0].lyrics.iter().map(|l| (l.verse, l.text.as_str(), l.hyphen)).collect();
    assert_eq!(texts, [(0, "Oh", false), (1, "Glo", true)]);
    assert!(notes(staff)[1].lyrics.is_empty());
}

#[test]
fn unusual_lengths_keep_their_time() {
    let long = "<note><pitch><step>C</step><octave>5</octave></pitch><duration>16</duration>\
        <type>breve</type></note>";
    let import = foreign(&format!("<measure>{START}{long}</measure>"));
    let notes = notes(&import.score.staves[0]);
    assert_eq!(notes.len(), 2);
    assert!(notes[0].tie && !notes[1].tie);
    assert!(notes.iter().all(|n| n.duration.base == DurationBase::Whole));
}

#[test]
fn reads_utf16_and_compressed_files() {
    let score = Rng(3).score();
    let xml = export_musicxml(&score);
    let utf16: Vec<u8> = "\u{feff}"
        .chars()
        .chain(xml.chars())
        .collect::<String>()
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert_eq!(import_musicxml(&utf16).unwrap().score, score);
    let packed = pack_mxl(&xml).unwrap();
    assert!(packed.len() < xml.len());
    assert_eq!(unpack_mxl(&packed).unwrap(), xml.as_bytes());
}

#[test]
fn bad_files_are_errors() {
    for bad in ["", "hello", "<html/>", "<score-partwise/>", "<score-timewise/>"] {
        assert!(import_musicxml(bad.as_bytes()).is_err(), "{bad:?}");
    }
    assert!(unpack_mxl(b"not a zip").is_err());
    // Nonsense values must not panic: release builds abort on panic.
    let import = foreign(
        "<measure><attributes><divisions>0</divisions><staves>-4</staves><time><beats>999</beats>\
         <beat-type>0</beat-type></time></attributes><note><chord/><pitch><step>Q</step>\
         <octave>1e300</octave><alter>99</alter></pitch><duration>1e99</duration></note>\
         <backup><duration>NaN</duration></backup><note/></measure>",
    );
    assert_eq!(import.score.staves.len(), 1);
}

#[test]
fn keeps_another_programs_beams() {
    let eighth = |beam: &str| {
        format!(
            "<note><pitch><step>B</step><octave>4</octave></pitch><duration>1</duration>\
             <type>eighth</type>{beam}</note>"
        )
    };
    let import = foreign(&format!(
        "<measure>{START}{}{}{}{}{}{}{}{}</measure>",
        eighth("<beam number=\"1\">begin</beam>"),
        eighth("<beam number=\"1\">end</beam>"),
        eighth("<beam number=\"1\">begin</beam>"),
        eighth("<beam number=\"1\">continue</beam>"),
        eighth("<beam number=\"1\">end</beam>"),
        eighth(""),
        eighth("<beam number=\"1\">begin</beam>"),
        eighth("<beam number=\"1\">end</beam>"),
    ));
    // Automatic beaming makes two groups of four, so the file needs a break after the second
    // eighth, a join across the middle of the bar, a flag on the sixth and a break after it.
    let modes: Vec<_> = notes(&import.score.staves[0]).iter().map(|n| n.beam).collect();
    use BeamMode::*;
    assert_eq!(modes, [Auto, Auto, Break, Auto, Join, Flag, Break, Auto]);
}

#[test]
fn every_slurred_and_tied_note_of_a_chord_is_kept() {
    let chord = |flags: &[(i32, bool, bool)]| {
        StaffItem::Chord(
            flags
                .iter()
                .map(|&(pos, slur, tie)| NoteEvent {
                    pos,
                    duration: Duration::default(),
                    accidental: None,
                    tie,
                    slur,
                    articulations: Articulations::default(),
                    ..NoteEvent::default()
                })
                .collect(),
        )
    };
    let mut score = Score::new_starter();
    score.staves[0].items.extend([
        chord(&[(-2, true, false), (0, true, false), (2, true, false)]),
        chord(&[(-2, false, true), (0, true, false), (2, false, true)]),
        chord(&[(-2, false, false), (2, false, true)]),
    ]);
    assert_eq!(reopen(&score).score, score);
    // Other programs still see one slur over the three chords.
    let xml = export_musicxml(&score);
    assert_eq!(xml.matches("<slur type=\"start\"").count(), 1);
    assert_eq!(xml.matches("<slur type=\"stop\"").count(), 1);
}

#[test]
fn reads_our_files_from_before_slurs_were_kept_per_note() {
    let mut score = Score::new_starter();
    let mut rng = Rng(1);
    for slur in [true, true, false] {
        score.staves[0].items.push(StaffItem::Note(NoteEvent { slur, ..rng.note() }));
    }
    let old = export_musicxml(&score).replace("<?keystroke-composer slur?>", "");
    assert_eq!(import_musicxml(old.as_bytes()).unwrap().score, score);
}

#[test]
fn voices_share_one_part() {
    let quarter = |pos| StaffItem::Note(NoteEvent { pos, ..NoteEvent::default() });
    let mut score = Score::new_starter();
    score.staves.truncate(1);
    let bar = StaffItem::Barline(BarlineType::Double);
    let half = Duration { base: DurationBase::Half, ..Default::default() };
    score.staves[0].items.extend([quarter(4), quarter(5), bar.clone(), quarter(4)]);
    let mut low = Staff { voice: Voice::Bottom, ..score.staves[0].clone() };
    low.items.truncate(3);
    low.items.extend([quarter(-4), bar, StaffItem::Rest(half)]);
    score.staves.push(low);

    let xml = export_musicxml(&score);
    assert_eq!(reopen(&score).score, score);
    let count = |what: &str| xml.matches(what).count();
    assert_eq!((count("<part "), count("<voice>1<"), count("<voice>2<")), (1, 3, 2));
    // Back to the start of the bar by as much as the first voice filled of it
    assert!(xml.contains("<backup>\n        <duration>384</duration>"));
    assert_eq!(count("light-light"), 1);
    assert_eq!((count("<stem>up"), count("<stem>down")), (2, 1));
    // The second bar of the lower voice is empty.
    assert_eq!(count("print-object=\"no\""), 1);
}

#[test]
fn more_than_three_voices_need_another_staff() {
    let voice = |pitch, number| note(pitch, &format!("<voice>{number}</voice>"));
    let back = "<backup><duration>2</duration></backup>";
    let import = foreign(&format!(
        "<measure>{START}{}{back}{}{back}{}{back}{}</measure>",
        voice("C6", 1),
        voice("C4", 2),
        voice("A5", 3),
        voice("E4", 4),
    ));
    let staves = &import.score.staves;
    let voices: Vec<_> = staves.iter().map(|s| s.voice).collect();
    assert_eq!(voices, [Voice::Top, Voice::Middle, Voice::Bottom, Voice::Top]);
    // The higher of the other two is the middle one.
    assert_eq!(notes(&staves[1])[0].pos, 6);
    assert_eq!(staves[3].name, "Flute (voice 4)");
    assert_eq!(import.unsupported.len(), 1);
}

#[test]
fn groups_of_parts_are_joined() {
    let part = |n: usize, staves: usize| {
        format!(
            "<part id=\"P{n}\"><measure number=\"1\"><attributes><divisions>1</divisions>\
             <staves>{staves}</staves></attributes><note><rest/><duration>4</duration></note>\
             </measure></part>"
        )
    };
    let info = |n: usize| format!("<score-part id=\"P{n}\"><part-name>{n}</part-name></score-part>");
    let start = |n: usize, inner: &str| format!("<part-group type=\"start\" number=\"{n}\">{inner}</part-group>");
    let stop = |n: usize| format!("<part-group type=\"stop\" number=\"{n}\"/>");
    let bracket = "<group-symbol>bracket</group-symbol><group-barline>yes</group-barline>";
    let brace = "<group-symbol>brace</group-symbol><group-barline>yes</group-barline>";
    let file = [
        "<score-partwise><part-list>".to_string(),
        info(1),
        // Strings, with a brace around two of them
        start(1, bracket), start(2, brace), info(2), info(3), stop(2), info(4), stop(1),
        // Voices
        start(1, "<group-symbol>bracket</group-symbol>"), info(5), info(6), stop(1),
        info(7),
        "</part-list>".to_string(),
        (1..7).map(|n| part(n, 1)).collect(),
        part(7, 2), // a piano
        "</score-partwise>".to_string(),
    ];
    let import = import_musicxml(file.concat().as_bytes()).unwrap();
    use StaffJoin::*;
    let joins = [Apart, Apart, Bracket, Bracket, Apart, Choir, Apart, Brace];
    assert_eq!(crate::staff_groups::joins(&import.score.staves), joins);
    assert_eq!(import.unsupported, ["staff groups within other groups"]);
    let back = reopen(&import.score);
    assert_eq!(crate::staff_groups::joins(&back.score.staves), joins);
}

#[test]
fn words_next_to_a_metronome_mark_describe_the_tempo() {
    let metronome = "<metronome><beat-unit>quarter</beat-unit><per-minute>76</per-minute></metronome>";
    let import = foreign(&format!(
        "<measure>{START}{}<direction><direction-type><words>Andante (</words></direction-type>\
         <direction-type>{metronome}</direction-type><direction-type><words>)</words></direction-type>\
         </direction>{}</measure>",
        note("B4", ""),
        note("B4", ""),
    ));
    let items = &import.score.staves[0].items;
    let mark = StaffItem::Tempo(TempoMark { bpm: 76, words: "Andante".into() });
    assert!(items.contains(&mark), "{items:?}");
    assert!(!items.iter().any(|i| matches!(i, StaffItem::Text(_))));
}

#[test]
fn reads_and_writes_rehearsal_marks() {
    let mark = |label: &str| {
        format!("<direction><direction-type><rehearsal>{label}</rehearsal></direction-type></direction>")
    };
    let grace = "<note><grace/><pitch><step>B</step><octave>4</octave></pitch><type>eighth</type></note>";
    let import = foreign(&format!(
        "<measure>{START}{}{}</measure><measure>{grace}{}{}</measure><measure>{}{}{}</measure>",
        mark("A"),
        note("B4", ""),
        mark(" 12\n"),
        note("B4", ""),
        note("B4", ""),
        mark("late"),
        note("B4", ""),
    ));
    let marks: Vec<_> = crate::rehearsal::of(&import.score).into_iter().collect();
    assert_eq!(marks, [(0, "A".to_string()), (1, "12".to_string())]);
    assert_eq!(import.unsupported, ["rehearsal marks inside a bar (kept as text)"]);
    let items = &import.score.staves[0].items;
    assert!(items.contains(&StaffItem::Text(StaffText::above("late"))));

    let xml = export_musicxml(&import.score);
    assert!(xml.contains("<rehearsal enclosure=\"square\" font-weight=\"bold\">12</rehearsal>"));
    // Other programs look for the clef and key first
    assert!(xml.find("<clef>") < xml.find("<rehearsal"));
    assert_eq!(reopen(&import.score).score, import.score);
}

#[test]
fn rests_for_several_bars_are_marked_for_other_programs() {
    let mut ed = crate::editor::EditorState::new();
    ed.apply(crate::editor::EditorCommand::InsertBarRests { bars: 4 });
    let xml = export_musicxml(&ed.score);
    assert_eq!(xml.matches("<multiple-rest>4</multiple-rest>").count(), 1);
    let back = reopen(&ed.score);
    assert_eq!(back.score, ed.score);
    assert!(back.unsupported.is_empty(), "{:?}", back.unsupported);

    let rest = "<note><rest measure=\"yes\"/><duration>4</duration></note>";
    let style = "<attributes><measure-style><multiple-rest>2</multiple-rest></measure-style></attributes>";
    let import = foreign(&format!("<measure>{START}{style}{rest}</measure><measure>{rest}</measure>"));
    assert!(import.unsupported.is_empty(), "{:?}", import.unsupported);
    assert_eq!(crate::multi_rests::find(&import.score.staves)[0].bars, 2);
}
