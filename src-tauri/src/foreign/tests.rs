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

/// A Finale file with these records, in which all staves are listed.
fn finale_file(staves: usize, options: &str, others: &str, details: &str, entries: &str, texts: &str) -> String {
    let listed: String =
        (1..=staves).map(|n| format!("<instUsed cmper=\"0\" inci=\"{}\"><inst>{n}</inst></instUsed>", n - 1)).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><finale xmlns=\"http://www.makemusic.com/2012/finale\">\
         <options>{options}<clefOptions>\
         <clefDef index=\"0\"><adjust>-10</adjust><clefChar>38</clefChar><clefYDisp>-6</clefYDisp></clefDef>\
         <clefDef index=\"3\"><adjust>2</adjust><clefChar>63</clefChar><clefYDisp>-2</clefYDisp></clefDef>\
         </clefOptions></options><others>{listed}{others}</others><details>{details}</details>\
         <entries>{entries}</entries><texts>{texts}</texts></finale>"
    )
}

/// An entry with one note, or a rest if there is no `level`.
fn entry(number: usize, edus: i64, level: Option<(i32, i32)>, more: &str) -> String {
    let note = level.map_or(String::new(), |(level, alter)| {
        format!("<isNote/><note id=\"1\"><harmLev>{level}</harmLev><harmAlt>{alter}</harmAlt></note>")
    });
    let next = number + 1;
    format!("<entry entnum=\"{number}\" prev=\"0\" next=\"{next}\"><dura>{edus}</dura><isValid/>{more}{note}</entry>")
}

fn open_finale(xml: &str) -> MusicXmlImport {
    let mut losses = Losses::default();
    let piece = finale::read_xml(xml, &mut losses).unwrap();
    convert(&piece, losses).unwrap()
}

fn bar(number: usize, more: &str) -> String {
    format!("<measSpec cmper=\"{number}\"><beats>4</beats><divbeat>1024</divbeat>{more}<barline>normal</barline></measSpec>")
}

fn frame(number: usize, first: usize, last: usize) -> String {
    format!("<frameSpec cmper=\"{number}\" inci=\"0\"><startEntry>{first}</startEntry><endEntry>{last}</endEntry></frameSpec>")
}

#[test]
fn reads_a_finale_score() {
    // G major, a triplet, a lone half note in a second layer, and a bar of nothing
    let others = [
        bar(1, "<keySig><key>1</key></keySig><hasExpr/>"),
        bar(2, "<keySig><key>1</key></keySig><bacRepBar/>"),
        frame(1, 1, 5),
        frame(2, 6, 6),
        "<staffSpec cmper=\"1\"><fullName>1</fullName><instUuid>a0445938-0</instUuid></staffSpec>\
         <textBlock cmper=\"1\"><textID>7</textID></textBlock><textBlock cmper=\"2\"><textID>1</textID></textBlock>\
         <textExprDef cmper=\"1\"><textIDKey>2</textIDKey><categoryID>1</categoryID></textExprDef>\
         <markingsCategory cmper=\"1\"><categoryType>dynamics</categoryType></markingsCategory>\
         <measExprAssign cmper=\"1\" inci=\"0\"><textExprID>1</textExprID><horzEduOff>1024</horzEduOff><staffAssign>1</staffAssign></measExprAssign>\
         <articDef cmper=\"1\"><charMain>46</charMain></articDef>\
         <smartShape cmper=\"1\"><shapeType>slurAuto</shapeType><entryBased/><startTermSeg><endPt><inst>1</inst><meas>1</meas><entryNum>1</entryNum></endPt></startTermSeg>\
         <endTermSeg><endPt><inst>1</inst><meas>1</meas><entryNum>3</entryNum></endPt></endTermSeg></smartShape>\
         <smartShape cmper=\"2\"><shapeType>cresc</shapeType><startTermSeg><endPt><inst>1</inst><meas>1</meas></endPt></startTermSeg>\
         <endTermSeg><endPt><inst>1</inst><meas>1</meas><edu>2048</edu></endPt></endTermSeg></smartShape>"
            .to_string(),
    ]
    .concat();
    let details = "<gfhold cmper1=\"1\" cmper2=\"1\"><clefID>0</clefID><frame1>1</frame1><frame2>2</frame2></gfhold>\
         <tupletDef entnum=\"1\" inci=\"0\"><symbolicNum>3</symbolicNum><symbolicDur>512</symbolicDur><refNum>2</refNum><refDur>512</refDur></tupletDef>\
         <articAssign entnum=\"4\" inci=\"0\"><articDef>1</articDef></articAssign>\
         <lyrDataVerse entnum=\"1\" inci=\"0\"><lyricNumber>1</lyricNumber><syll>1</syll></lyrDataVerse>\
         <lyrDataVerse entnum=\"2\" inci=\"0\"><lyricNumber>1</lyricNumber><syll>2</syll></lyrDataVerse>";
    let entries = [
        entry(1, 512, Some((0, 0)), "<tupletStart/><beam/>"),
        entry(2, 512, Some((6, 0)), ""),
        entry(3, 512, Some((6, -1)), ""),
        entry(4, 1024, Some((0, 0)), "<freezeStem/><upStem/>"),
        entry(5, 2048, None, ""),
        entry(6, 2048, Some((-7, 0)), ""),
    ]
    .concat();
    let texts = "<fileInfo type=\"title\">Air</fileInfo><block number=\"7\">^font(Times,0)^size(12)Flute ^flat()</block>\
         <expression number=\"1\">^fontMus(Font0,0)^size(24)F^fontTxt(Times,0) dolce</expression>\
         <verse number=\"1\">^font(Times,0)La-la</verse>";
    let import = open_finale(&finale_file(1, "", &others, details, &entries, texts));
    assert_eq!(import.unsupported, Vec::<String>::new());
    let score = &import.score;
    assert_eq!((score.metadata.title.as_str(), score.staves[0].name.as_str()), ("Air", "Flute \u{266d}"));
    // G4, F#5, F5, G4 and G3: middle C is 60.
    let keys: Vec<u8> = {
        let mut keys = played(score);
        keys.truncate(5);
        keys.sort();
        keys.into_iter().map(|(_, key)| key).collect()
    };
    assert_eq!(keys, [55, 67, 78, 77, 67]);
    let items = &score.staves[0].items;
    let notes = notes(items);
    assert!(notes[..3].iter().all(|n| n.duration.tuplet.is_some()));
    assert_eq!(notes[3].stem, StemMode::Up);
    assert!(notes[0].beam == BeamMode::Auto && notes[1].beam == BeamMode::Auto);
    let text = crate::musicxml::export_musicxml(score);
    for sign in ["<mf/>", "dolce", "<staccato", "crescendo", "<slur ", ">La<", "direction=\"backward\""] {
        assert!(text.contains(sign), "{sign} is missing");
    }
}

#[test]
fn finale_notes_are_written_for_the_instrument() {
    let staff = |transposition: &str, key: i32| {
        let others = bar(1, &format!("<keySig><key>{key}</key></keySig>"))
            + &frame(1, 1, 1)
            + &format!("<staffSpec cmper=\"1\"><transposition>{transposition}</transposition></staffSpec>");
        let details = "<gfhold cmper1=\"1\" cmper2=\"1\"><clefID>0</clefID><frame1>1</frame1></gfhold>";
        // The keynote, raised
        let xml = finale_file(1, "", &others, details, &entry(1, 4096, Some((0, 1)), ""), "");
        let mut losses = Losses::default();
        let piece = finale::read_xml(&xml, &mut losses).unwrap();
        let part = &piece.parts[0];
        let bar = &part.staves[0].bars[0];
        let key = bar.marks.iter().find_map(|(_, m)| if let piece::Mark::Key(k) = m { Some(*k) } else { None });
        let note = &bar.voices[0][0].notes[0];
        (key.unwrap(), note.step - 28, note.alter, part.transposition)
    };
    let keysig = |steps: i32, fifths: i32| {
        format!("<keysig><interval>{steps}</interval><adjust>{fifths}</adjust></keysig>")
    };
    assert_eq!(staff("", 0), (0, 0, 1, 0));
    // B flat clarinet: C sharp is D sharp, in D major.
    assert_eq!(staff(&keysig(1, 2), 0), (2, 1, 1, -2));
    // Horn in F, and a tenor saxophone an octave lower
    assert_eq!(staff(&keysig(4, 1), 0), (1, 4, 1, -7));
    assert_eq!(staff(&keysig(8, 2), 0), (2, 8, 1, -14));
    // B major would be seven sharps, so it is D flat major, where the raised keynote is D natural.
    assert_eq!(staff(&keysig(1, 2), 5), (-5, 8, 0, -2));
    // A horn without key signatures: G sharp is D sharp.
    assert_eq!(staff("<chromatic><diatonic>4</diatonic></chromatic>", 1), (1, 8, 1, -7));
}

#[test]
fn finale_pickups_shorten_the_first_bar() {
    let others = bar(1, "") + &bar(2, "") + &frame(1, 1, 1) + &frame(2, 2, 2)
        + "<frameSpec cmper=\"1\" inci=\"1\"><startTime>3072</startTime></frameSpec>";
    let details = "<gfhold cmper1=\"1\" cmper2=\"1\"><clefID>3</clefID><frame1>1</frame1></gfhold>\
                   <gfhold cmper1=\"1\" cmper2=\"2\"><clefID>3</clefID><frame1>2</frame1></gfhold>";
    let entries = entry(1, 1024, Some((-7, 0)), "") + &entry(2, 4096, Some((-7, 0)), "");
    let import = open_finale(&finale_file(1, "", &others, details, &entries, ""));
    // At 120 to the minute
    assert_eq!(played(&import.score), [(0, 48), (500, 48)]);
    assert!(matches!(import.score.staves[0].items[0], StaffItem::Clef(ClefType::Bass)));
}

#[test]
fn opens_scrambled_finale_files() {
    let xml = finale_file(1, "", &(bar(1, "") + "<staffSpec cmper=\"1\"></staffSpec>"), "", "", "");
    let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    packed.write_all(xml.as_bytes()).unwrap();
    let mut data = packed.finish().unwrap();
    // Doing it twice undoes it.
    finale::unscramble(&mut data);
    assert_ne!(data[..2], [0x1f, 0x8b]);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("score.dat", zip::write::SimpleFileOptions::default()).unwrap();
    zip.write_all(&data).unwrap();
    let file = zip.finish().unwrap().into_inner();
    assert_eq!(import_finale(&file).unwrap().score.staves.len(), 1);

    assert!(import_finale(b"no zip file").is_err());
    let mut losses = Losses::default();
    for xml in ["<score/>", "<finale/>", "<finale><others/></finale>", "not XML"] {
        assert!(finale::read_xml(xml, &mut losses).is_err(), "{xml}");
    }
}

/// Converts all files of a list and writes them next to each other as MusicXML.
#[test]
#[ignore]
fn finale_samples() {
    let list = std::env::var("KC_FINALE_LIST").expect("KC_FINALE_LIST");
    let out = std::env::var("KC_FINALE_OUT").expect("KC_FINALE_OUT");
    for path in std::fs::read_to_string(list).unwrap().lines() {
        let bytes = std::fs::read(path).unwrap();
        let opened = if path.ends_with("xml") {
            let mut losses = Losses::default();
            let piece = finale::read_xml(&String::from_utf8_lossy(&bytes), &mut losses);
            piece.and_then(|piece| convert(&piece, losses))
        } else {
            import_finale(&bytes)
        };
        match opened {
            Ok(import) => {
                println!("{path}: {:?}", import.unsupported);
                let name = std::path::Path::new(path).file_stem().unwrap().to_string_lossy();
                let text = crate::musicxml::export_musicxml(&import.score);
                std::fs::write(format!("{out}/{name}.musicxml"), text).unwrap();
            }
            Err(e) => println!("{path}: NOT OPENED: {e}"),
        }
    }
}
