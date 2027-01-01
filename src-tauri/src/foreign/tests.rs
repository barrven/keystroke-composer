use std::io::Write;

use super::*;
use crate::jumps::FlowMark;
use crate::model::{
    Accidental, BarlineType, BeamMode, ClefType, DurationBase, DynamicMarking, NoteEvent, Score, StaffItem,
    StaffJoin, StemMode, Voice,
};
use crate::playback::build_timeline;

/// A MuseScore file with one part. `instrument` and `staff` go inside those elements.
fn file(version: &str, instrument: &str, staff: &str, bars: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<museScore version=\"{version}\"><Score>\
         <metaTag name=\"workTitle\">Untitled score</metaTag><metaTag name=\"copyright\">(c) Me</metaTag>\
         <Part><Staff>{staff}</Staff><trackName>Part</trackName><Instrument><longName>Solo</longName>{instrument}\
         <Channel><program value=\"73\"/><controller ctrl=\"7\" value=\"90\"/></Channel></Instrument></Part>\
         <Staff id=\"1\"><VBox><Text><style>title</style><text><b>Air</b> &amp; Dance</text></Text>\
         <Text><style>composer</style><text>Someone</text></Text></VBox>{bars}</Staff></Score></museScore>"
    )
}

fn note(length: &str, pitch: i32, tpc: i32) -> String {
    format!(
        "<Chord><durationType>{length}</durationType><Note><pitch>{pitch}</pitch><tpc>{tpc}</tpc></Note></Chord>"
    )
}

fn open(text: &str) -> MusicXmlImport {
    import_musescore(text.as_bytes()).unwrap()
}

fn notes(items: &[StaffItem]) -> Vec<&NoteEvent> {
    items.iter().flat_map(|i| i.notes()).collect()
}

/// When each key is pressed, in milliseconds.
fn played(score: &Score) -> Vec<(i64, u8)> {
    let events = build_timeline(score).events;
    let pressed = events.iter().filter(|e| e.velocity > 0);
    pressed.map(|e| ((e.seconds * 1000.0).round() as i64, e.key)).collect()
}

#[test]
fn reads_a_version_3_score() {
    let bars = format!(
        "<Measure><startRepeat/><LayoutBreak><subtype>line</subtype></LayoutBreak>\
         <Marker><text><sym>segno</sym></text><label>segno</label></Marker><voice>\
         <KeySig><accidental>1</accidental></KeySig><TimeSig><sigN>3</sigN><sigD>4</sigD></TimeSig>\
         <Tempo><tempo>1.5</tempo><text>Andante (<sym>metNoteQuarterUp</sym> = 90)</text></Tempo>\
         <Dynamic><subtype>mf</subtype></Dynamic>\
         <Spanner type=\"HairPin\"><HairPin><subtype>0</subtype></HairPin><next><location><measures>1</measures></location></next></Spanner>\
         <Tuplet><normalNotes>2</normalNotes><actualNotes>3</actualNotes><baseNote>eighth</baseNote></Tuplet>\
         <Chord><durationType>eighth</durationType><Lyrics><syllabic>begin</syllabic><text>La</text></Lyrics>\
         <Articulation><subtype>articStaccatoAbove</subtype></Articulation>\
         <Spanner type=\"Slur\"><Slur/><next><location><fractions>1/12</fractions></location></next></Spanner>\
         <Note><Accidental><subtype>accidentalNatural</subtype></Accidental><pitch>77</pitch><tpc>13</tpc></Note></Chord>\
         <Chord><BeamMode>begin</BeamMode><StemDirection>down</StemDirection><durationType>eighth</durationType>\
         <Spanner type=\"Slur\"><prev><location><fractions>-1/12</fractions></location></prev></Spanner>\
         <Note><pitch>76</pitch><tpc>18</tpc></Note></Chord>{}<endTuplet/>\
         <Chord><acciaccatura/><durationType>eighth</durationType><Note><pitch>71</pitch><tpc>19</tpc></Note></Chord>\
         <Fermata><subtype>fermataAbove</subtype></Fermata>\
         <Chord><durationType>half</durationType><Note>\
         <Spanner type=\"Tie\"><Tie/><next><location><measures>1</measures><fractions>-1/4</fractions></location></next></Spanner>\
         <pitch>72</pitch><tpc>14</tpc></Note></Chord></voice>\
         <voice><location><fractions>1/4</fractions></location>{}<Rest><visible>0</visible><durationType>quarter</durationType></Rest></voice></Measure>\
         <Measure><endRepeat>2</endRepeat><Jump><text>D.S.</text><jumpTo>segno</jumpTo><playUntil>end</playUntil><continueAt/></Jump>\
         <voice>{}<Rest><durationType>half</durationType></Rest></voice></Measure>",
        note("eighth", 74, 16),
        note("quarter", 60, 14),
        note("quarter", 72, 14),
    );
    let import = open(&file("3.02", "", "", &bars));
    let score = &import.score;
    assert_eq!(import.unsupported, ["slashes through grace notes"]);
    assert_eq!(score.metadata.title, "Air & Dance");
    assert_eq!(score.metadata.composer, "Someone");
    assert_eq!(score.metadata.copyright, "(c) Me");
    assert_eq!(score.tempo_map.base_bpm, 90);
    assert_eq!(score.staves.len(), 2);
    assert_eq!(score.staves[0].name, "Solo");
    assert_eq!((score.staves[0].instrument.program, score.staves[0].instrument.volume), (73, 90));
    assert_eq!(score.staves[1].voice, Voice::Bottom);

    let items = &score.staves[0].items;
    let count = |wanted: &StaffItem| items.iter().filter(|i| *i == wanted).count();
    assert!(items.contains(&StaffItem::Clef(ClefType::Treble)));
    assert!(items.contains(&StaffItem::KeySignature(1)));
    assert!(items.iter().any(|i| matches!(i, StaffItem::Tempo(t) if t.bpm == 90 && t.words == "Andante")));
    for item in [
        StaffItem::Barline(BarlineType::RepeatStart),
        StaffItem::Barline(BarlineType::RepeatEnd),
        StaffItem::Dynamic(DynamicMarking::Mf),
        StaffItem::Dynamic(DynamicMarking::CrescendoStart),
        StaffItem::Dynamic(DynamicMarking::CrescendoEnd),
        StaffItem::Flow(FlowMark::Segno),
        StaffItem::Flow(FlowMark::DalSegno),
        StaffItem::Fermata,
        StaffItem::LineBreak,
    ] {
        assert_eq!(count(&item), 1, "{item:?}");
    }
    let wedge_end = items.iter().position(|i| *i == StaffItem::Dynamic(DynamicMarking::CrescendoEnd));
    let barline = items.iter().position(|i| matches!(i, StaffItem::Barline(BarlineType::Single)));
    assert!(wedge_end < barline, "a hairpin up to the barline ends before it");

    let notes = notes(items);
    assert_eq!(notes[0].accidental, Some(Accidental::Natural));
    assert_eq!((notes[0].lyrics[0].text.as_str(), notes[0].lyrics[0].hyphen), ("La", true));
    assert!(notes[0].articulations.staccato && notes[0].slur && !notes[1].slur);
    assert_eq!((notes[1].beam, notes[1].stem), (BeamMode::Break, StemMode::Down));
    assert!(notes[2].duration.tuplet.is_some());
    assert!(notes[3].grace);
    assert!(notes[4].tie && notes[4].duration.base == DurationBase::Half);
    assert!(score.staves[1].items.iter().any(|i| matches!(i, StaffItem::Space(_))));
}

#[test]
fn reads_a_version_2_score() {
    let bars = format!(
        "<Measure number=\"1\"><TimeSig><sigN>2</sigN><sigD>4</sigD></TimeSig><Slur id=\"2\"/>\
         <HairPin id=\"3\"><subtype>1</subtype></HairPin>\
         <Tuplet id=\"1\"><normalNotes>2</normalNotes><actualNotes>3</actualNotes></Tuplet>\
         <Chord><Tuplet>1</Tuplet><durationType>quarter</durationType><Slur type=\"start\" id=\"2\"/>\
         <Note><pitch>67</pitch><tpc>15</tpc></Note></Chord>\
         <Chord><Tuplet>1</Tuplet><durationType>eighth</durationType><Slur type=\"stop\" id=\"2\"/>\
         <Note><Tie id=\"4\"/><pitch>69</pitch><tpc>17</tpc></Note></Chord><endSpanner id=\"3\"/>\
         <Chord><durationType>quarter</durationType><Articulation><subtype>fermata</subtype></Articulation>\
         <Note><endSpanner id=\"4\"/><pitch>69</pitch><tpc>17</tpc></Note></Chord>\
         <tick>0</tick><Chord><track>1</track><durationType>half</durationType><Note><track>1</track><pitch>60</pitch><tpc>14</tpc></Note></Chord></Measure>\
         <Measure number=\"2\">{}<tick>1440</tick><Rest><track>1</track><durationType>quarter</durationType></Rest></Measure>",
        note("half", 72, 14),
    );
    let import = open(&file("2.06", "", "", &bars));
    assert!(import.unsupported.is_empty(), "{:?}", import.unsupported);
    let notes = notes(&import.score.staves[0].items);
    assert!(notes[0].slur && !notes[1].slur && notes[1].tie);
    assert!(import.score.staves[0].items.contains(&StaffItem::Fermata));
    assert!(import.score.staves[0].items.contains(&StaffItem::Dynamic(DynamicMarking::DiminuendoEnd)));
    // The tied note isn't played again, and the fermata holds it longer.
    assert_eq!(played(&import.score), [(0, 67), (0, 60), (333, 69), (1500, 72)]);
}

/// Newer files have ties at the last note, and other lines in a list for the whole score.
#[test]
fn finds_both_ends_of_lines_in_version_4_files() {
    let tied = "<Chord><eid>c3</eid><durationType>half</durationType><Note><eid>n3</eid>\
                <Tie><startElement>n2</startElement><endElement>n3</endElement></Tie><pitch>62</pitch><tpc>16</tpc></Note></Chord>";
    let bars = format!(
        "<Measure><eid>m1</eid><voice><Chord><eid>c1</eid><durationType>half</durationType><Note><eid>n1</eid><pitch>60</pitch><tpc>14</tpc></Note></Chord>\
         <Chord><eid>c2</eid><durationType>half</durationType><Note><eid>n2</eid><pitch>62</pitch><tpc>16</tpc></Note></Chord></voice></Measure>\
         <Measure><eid>m2</eid><voice>{tied}{}</voice></Measure>",
        note("half", 64, 18),
    );
    let lines = "<SpannerMap><Slur><startElement>c1</startElement><endElement>c2</endElement></Slur>\
                 <Volta><startElement>m2</startElement><endElement>m2</endElement><endings>1</endings></Volta>\
                 <Ottava><subtype>8va</subtype><startTick>3/2</startTick><ticks>1/2</ticks><track>0</track></Ottava>\
                 <HairPin><subtype>0</subtype><startTick>0/1</startTick><ticks>1/1</ticks><track>0</track></HairPin></SpannerMap></Score>";
    let text = file("4.80", "", "", &bars).replace("</Score>", lines);
    let import = open(&text);
    let items = &import.score.staves[0].items;
    let notes = notes(items);
    assert!(notes[0].slur && !notes[1].slur);
    assert!(notes[1].tie && !notes[2].tie);
    assert!(items.iter().any(|i| matches!(i, StaffItem::Ending(_))));
    assert!(items.contains(&StaffItem::Dynamic(DynamicMarking::CrescendoEnd)));
    assert_eq!(played(&import.score), [(0, 60), (1000, 62), (3000, 76)]);
}

#[test]
fn transposed_parts_look_and_sound_right() {
    let clarinet = "<transposeDiatonic>-1</transposeDiatonic><transposeChromatic>-2</transposeChromatic>";
    let bars = "<Measure><voice><KeySig><concertKey>0</concertKey><actualKey>2</actualKey></KeySig>\
                <Chord><durationType>whole</durationType><Note><pitch>60</pitch><tpc>14</tpc><tpc2>16</tpc2></Note></Chord></voice></Measure>";
    let text = file("4.20", clarinet, "", bars);
    let score = open(&text).score;
    assert!(score.staves[0].items.contains(&StaffItem::KeySignature(2)));
    assert_eq!(notes(&score.staves[0].items)[0].pos, -5); // D4
    assert_eq!(played(&score), [(0, 60)]);

    let concert = open(&text.replace("<Part>", "<Style><concertPitch>1</concertPitch></Style><Part>")).score;
    assert!(concert.staves[0].items.contains(&StaffItem::KeySignature(0)));
    assert_eq!(notes(&concert.staves[0].items)[0].pos, -6); // C4
    assert_eq!(played(&concert), [(0, 60)]);

    // A guitar's clef has a small 8, which the app shows as a transposed treble clef.
    let bars = format!("<Measure><voice>{}</voice></Measure>", note("whole", 48, 14));
    let guitar = open(&file("4.20", "", "<defaultClef>G8vb</defaultClef>", &bars)).score;
    assert_eq!(notes(&guitar.staves[0].items)[0].pos, -6);
    assert_eq!(played(&guitar), [(0, 48)]);
}

#[test]
fn a_fourth_voice_takes_a_free_place() {
    let bar = |voices: [&str; 4]| {
        let voices = voices.map(|v| format!("<voice>{v}</voice>"));
        format!("<Measure>{}</Measure>", voices.concat())
    };
    let (high, low) = (note("whole", 72, 14), note("whole", 60, 14));
    let apart = bar([&high, &low, "", ""]) + &bar([&high, "", &low, &low]);
    let count = |bars: &str| open(&file("3.02", "", "", bars)).score.staves.len();
    assert_eq!(count(&apart), 3);
    assert_eq!(count(&(apart + &bar([&high, &low, &low, &low]))), 4);
}

#[test]
fn bars_that_repeat_others_are_written_out() {
    let sign = |count: usize, item: &str| {
        format!("<Measure><voice>{item}</voice><measureRepeatCount>{count}</measureRepeatCount></Measure>")
    };
    let rest = "<Rest><durationType>measure</durationType><duration>4/4</duration></Rest>";
    let bars = [
        format!("<Measure><voice>{}</voice></Measure>", note("whole", 60, 14)),
        format!("<Measure><voice>{}</voice></Measure>", note("whole", 62, 16)),
        sign(1, rest),
        sign(2, "<MeasureRepeat><subtype>2</subtype><durationType>measure</durationType></MeasureRepeat>"),
        // A rest over several bars comes in addition to those bars.
        format!("<Measure len=\"8/4\"><multiMeasureRest>2</multiMeasureRest><voice>{rest}</voice></Measure>"),
        format!("<Measure><voice>{rest}</voice></Measure>").repeat(2),
    ];
    let import = open(&file("4.20", "", "", &bars.concat()));
    assert_eq!(played(&import.score), [(0, 60), (2000, 62), (4000, 60), (6000, 62)]);
    let barlines = import.score.staves[0].items.iter().filter(|i| matches!(i, StaffItem::Barline(_)));
    assert_eq!(barlines.count(), 6);
    assert_eq!(import.unsupported, ["signs for repeated bars (now written out) (2)"]);
}

#[test]
fn parts_keep_their_staves_and_brackets() {
    let part = |staves: &str, name: &str| {
        format!("<Part>{staves}<Instrument><longName>{name}</longName></Instrument></Part>")
    };
    let staff = |id: usize| {
        format!("<Staff id=\"{id}\"><Measure><voice>{}</voice></Measure></Staff>", note("whole", 60, 14))
    };
    let text = format!(
        "<museScore version=\"3.02\"><Score>{}{}{}{}</Score></museScore>",
        part("<Staff><bracket type=\"0\" span=\"2\" col=\"0\"/><barLineSpan>1</barLineSpan></Staff>", "Flute"),
        part("<Staff/>", "Oboe"),
        part("<Staff><bracket type=\"1\" span=\"2\" col=\"0\"/></Staff><Staff><defaultClef>F</defaultClef></Staff>", "Piano"),
        (1..=4).map(staff).collect::<String>(),
    );
    let staves = open(&text).score.staves;
    let joined: Vec<StaffJoin> = staves.iter().map(|s| s.joined).collect();
    assert_eq!(joined, [StaffJoin::Apart, StaffJoin::Bracket, StaffJoin::Apart, StaffJoin::Brace]);
    assert_eq!(staves[3].items[0], StaffItem::Clef(ClefType::Bass));
}

#[test]
fn finds_the_score_in_a_zipped_file() {
    let bars = format!("<Measure><voice>{}</voice></Measure>", note("whole", 60, 14));
    let zipped = |container: bool| {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        let mut add = |name: &str, text: &str| {
            zip.start_file(name, options).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        };
        if container {
            let files = "<container><rootfiles><rootfile full-path=\"score_style.mss\"/><rootfile full-path=\"Air.mscx\"/></rootfiles></container>";
            add("META-INF/container.xml", files);
        }
        add("Excerpts/Flute/Flute.mscx", "<museScore version=\"4.20\"/>");
        add("Air.mscx", &file("4.20", "", "", &bars));
        zip.finish().unwrap().into_inner()
    };
    for container in [true, false] {
        assert_eq!(import_musescore(&zipped(container)).unwrap().score.metadata.title, "Air & Dance");
    }
}

#[test]
fn refuses_what_it_cannot_read() {
    for text in ["", "PK", "<score-partwise/>", "<museScore version=\"3.02\"/>"] {
        assert!(import_musescore(text.as_bytes()).is_err(), "{text}");
    }
    let old = import_musescore(file("1.14", "", "", "").as_bytes()).unwrap_err();
    assert!(old.contains("MuseScore 1"));
    assert!(import_musescore(file("4.20", "", "", "<Measure><voice><Chord/><Tuplet/></voice></Measure>").as_bytes()).is_ok());
}

/// Opens every MuseScore file named in the list at `KC_MUSESCORE_LIST`, and says what was lost.
#[test]
#[ignore]
fn musescore_samples() {
    let list = std::env::var("KC_MUSESCORE_LIST").expect("KC_MUSESCORE_LIST");
    for path in std::fs::read_to_string(list).unwrap().lines() {
        match import_musescore(&std::fs::read(path).unwrap()) {
            Ok(import) => println!("{path}: {:?}", import.unsupported),
            Err(e) => println!("{path}: NOT OPENED: {e}"),
        }
    }
}
