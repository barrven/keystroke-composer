use std::io::Write;

use super::*;
use crate::jumps::FlowMark;
use crate::model::{BarlineType, ClefType, Duration, DurationBase, DynamicMarking, Score, StaffItem, StemMode, Voice};

const SONG: &str = r#"!NoteWorthyComposer(2.75)
|SongInfo|Title:"Test \"One\""|Author:"Someone"|Lyricist:""|Copyright1:"(c) Someone"|Copyright2:""|Comments:""
|AddStaff|Name:"Flute"|Group:"Standard"
|StaffProperties|EndingBar:Section Close|Visible:Y|Lines:5
|StaffProperties|Muted:N|Volume:100|StereoPan:32|Channel:3
|StaffInstrument|Name:"Flute"|Patch:73|Trans:0|DynVel:10,30,45,60,75,92,108,127
|Clef|Type:Treble
|Key|Signature:F#|Tonic:G
|TimeSig|Signature:3/4
|Tempo|Base:Half|Tempo:60|Pos:8
|Note|Dur:4th,Slur|Pos:#-2^
|Chord|Dur:8th,Dotted,Staccato|Pos:n0,2^
|Rest|Dur:16th
|Note|Dur:4th|Pos:0|Opts:Crescendo
|Bar
|Rest|Dur:Whole
|Bar|Style:MasterRepeatClose
|Note|Dur:Half,Dotted|Pos:v3
!NoteWorthyComposer-End
"#;

fn duration(base: DurationBase, dots: u8) -> Duration {
    Duration {
        base,
        dots,
        tuplet: None,
        fills_bar: None,
        bars: 1,
    }
}

fn compress(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), Default::default());
    encoder.write_all(bytes).unwrap();
    [COMPRESSED_MAGIC, &encoder.finish().unwrap()].concat()
}

/// A `.nwc` holding a treble clef, 2/4, a quarter G# below the center line and a half-bar rest.
fn binary_song(version: u16) -> Vec<u8> {
    let v2 = version >= 0x0200;
    let mut b = binary::MAGIC.to_vec();
    b.extend(version.to_le_bytes());
    b.extend([0; 4]);
    b.extend(b"User\0\0");
    b.extend([0; 10]);
    b.extend(b"Binary\0Author\0");
    b.extend(if v2 { &b"Lyricist\0"[..] } else { b"" });
    b.extend(b"\0\0\0"); // copyrights and comments
    b.extend([0; 11]);
    b.extend(b"1.0 1.0 1.0 1.0\0");
    b.extend([0; 3]);
    b.extend([0xFF; 32]);
    b.push(0);
    b.extend(if v2 { &b"Typeface\0"[..] } else { b"" });
    b.extend([0; 2]);
    for _ in 0..12 {
        b.extend(b"Font\0\x0a\0\0\0");
    }
    b.extend([0; 4]);
    b.extend(if v2 { &[0][..] } else { &[] });
    b.extend(1u16.to_le_bytes());

    b.extend(b"Oboe\0");
    b.extend(if v2 { &b"Ob.\0Oboe\0"[..] } else { b"" });
    b.extend(b"Standard\0");
    b.extend([0, 0, 0, 4]); // ending bar, muted, -, channel
    b.extend([0; 7]);
    b.extend([69, 0]); // patch
    b.extend([0; 8].iter().filter(|_| v2));
    b.extend([0; 6]);
    b.push(5);
    b.extend([0, 0]);
    b.extend((-2i16).to_le_bytes());
    b.extend([90, 0, 64, 0]);
    b.extend([0; 3]);
    b.extend(1u16.to_le_bytes()); // one verse
    b.extend([0; 4]);
    let verse = b"\0\0Hel-\0lo\0\0";
    b.extend((verse.len() as u16).to_le_bytes());
    b.extend([0; 2]);
    b.extend(verse);
    b.extend([0; 4]);

    let objects: [&[u8]; 7] = [
        &[3, 0, 0, 0x81, 0], // 1st ending, also after a D.C.
        &[0, 0, 0, 0, 0, 0, 0],
        &[5, 0, 0, 2, 0, 2, 0, 0, 0],
        &[8, 0, 0, 2, 0, 0, 0, 0x40, 0, 2, 0], // quarter, #, two steps down
        &[8, 0, 0, 2, 0, 0, 0, 0, 0, 0, 5],
        &[2, 0, 0, 0, 0],
        &[9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], // whole rest
    ];
    b.extend((objects.len() as u16 + 2).to_le_bytes());
    b.extend(objects.concat());
    b
}

#[test]
fn reads_text_score() {
    let import = import_nwc(SONG.as_bytes()).unwrap();
    let score = &import.score;
    assert_eq!(score.metadata.title, "Test \"One\"");
    assert_eq!(score.metadata.composer, "Someone");
    assert_eq!(score.tempo_map.base_bpm, 120);

    let staff = &score.staves[0];
    assert_eq!(staff.name, "Flute");
    assert_eq!((staff.instrument.program, staff.instrument.channel), (73, 2));
    let items = &staff.items;
    assert_eq!(items[0], StaffItem::Clef(ClefType::Treble));
    assert_eq!(items[1], StaffItem::KeySignature(1));
    let StaffItem::Note(first) = &items[4] else {
        panic!("{:?}", items[4])
    };
    assert_eq!((first.pos, first.tie, first.slur), (-2, true, true));
    assert_eq!(first.accidental, Some(crate::model::Accidental::Sharp));
    let StaffItem::Chord(chord) = &items[5] else {
        panic!("{:?}", items[5])
    };
    assert_eq!(chord.len(), 2);
    assert_eq!(chord[0].duration, duration(DurationBase::Eighth, 1));
    assert!(chord[0].articulations.staccato && !chord[0].tie && chord[1].tie);
    assert!(items.contains(&StaffItem::Dynamic(DynamicMarking::CrescendoStart)));
    assert!(items.contains(&StaffItem::Barline(BarlineType::RepeatEnd)));
    assert_eq!(items.last(), Some(&StaffItem::Barline(BarlineType::Final)));
}

#[test]
fn whole_rest_fills_the_bar() {
    let import = import_nwc(SONG.as_bytes()).unwrap();
    let rest = StaffItem::Rest(crate::bar_rests::bar_rest((3, 4)));
    assert!(import.unsupported.iter().all(|loss| !loss.contains("rest")));
    assert!(import.score.staves[0].items.contains(&rest));
}

#[test]
fn sixty_fourth_notes_keep_their_length() {
    let text = "!NoteWorthyComposer(2.75)\n|AddStaff|Name:\"A\"\n|Clef|Type:Treble\n\
        |TimeSig|Signature:1/16\n|Note|Dur:64th|Pos:0\n|Note|Dur:64th,Dotted|Pos:1\n|Rest|Dur:64th\n";
    let import = import_nwc(text.as_bytes()).unwrap();
    assert!(import.unsupported.is_empty());
    let staff = &import.score.staves[0];
    assert_eq!(staff.items[3].notes()[0].duration, duration(DurationBase::SixtyFourth, 1));
    assert_eq!(staff.items[4], StaffItem::Rest(duration(DurationBase::SixtyFourth, 0)));
}

#[test]
fn grace_notes_are_kept() {
    let text = "!NoteWorthyComposer(2.75)\n|AddStaff|Name:\"A\"\n|Clef|Type:Treble\n\
        |Note|Dur:8th,Grace|Pos:3\n|Chord|Dur:16th,Grace|Pos:1,2\n|Note|Dur:4th|Pos:2\n";
    let import = import_nwc(text.as_bytes()).unwrap();
    assert!(import.unsupported.is_empty());
    let graces: Vec<bool> = import.score.staves[0].items.iter().map(StaffItem::is_grace).collect();
    assert_eq!(graces, [false, true, true, false, false]);
}

#[test]
fn endings_are_kept() {
    let text = "!NoteWorthyComposer(2.75)\n|AddStaff|Name:\"A\"\n|Clef|Type:Treble\n|Note|Dur:4th|Pos:0\n\
        |Bar\n|Ending|Endings:1,3\n|Note|Dur:4th|Pos:1\n|Bar\n|Ending|ClosedBracket:Y\n\
        |Note|Dur:4th|Pos:1\n|Bar|Style:MasterRepeatClose\n|Ending|Endings:2,D\n|Note|Dur:4th|Pos:2\n";
    let import = import_nwc(text.as_bytes()).unwrap();
    assert!(import.unsupported.is_empty());
    let endings: Vec<_> = import.score.staves[0].items.iter().filter_map(|item| match item {
        StaffItem::Ending(passes) => Some((passes.list(), passes.after_jump)),
        _ => None,
    }).collect();
    assert_eq!(endings, [("1, 3".to_string(), false), ("2".to_string(), true)]);
}

#[test]
fn syllables_go_under_the_notes_that_sing_them() {
    let text = "!NoteWorthyComposer(2.75)\n|AddStaff|Name:\"A\"\n|Lyrics|Placement:Bottom\n\
        |Lyric1|Text:\"1._Glo-ri-a\\nin ex\"\n|Lyric2|Text:\"a b c\"\n|Clef|Type:Treble\n\
        |Note|Dur:4th,Slur|Pos:0\n|Note|Dur:4th|Pos:1\n|Rest|Dur:4th\n|Note|Dur:8th,Grace|Pos:1\n\
        |Chord|Dur:4th|Pos:0,2^\n|Bar\n|Note|Dur:4th|Pos:2\n|Note|Dur:4th|Pos:2|Opts:Lyric=Never\n\
        |Note|Dur:4th|Pos:2\n|Note|Dur:4th|Pos:2\n|Note|Dur:4th|Pos:2\n";
    let import = import_nwc(text.as_bytes()).unwrap();
    assert!(import.unsupported.is_empty(), "{:?}", import.unsupported);
    let sung: Vec<_> = import.score.staves[0]
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| !item.lyrics().is_empty())
        .map(|(i, item)| {
            let words: Vec<&str> = item.lyrics().iter().map(|l| l.text.as_str()).collect();
            (i, words.join("/"))
        })
        .collect();
    let expected = [(1, "1. Glo/a"), (5, "ri/b"), (9, "a/c"), (10, "in"), (11, "ex")];
    assert_eq!(sung, expected.map(|(i, words)| (i, words.to_string())));
}

#[test]
fn compressed_file_with_embedded_text_matches_plain_text() {
    let file = [binary::MAGIC, b"\x4B\x02binary header\0", SONG.as_bytes()].concat();
    let plain = import_nwc(SONG.as_bytes()).unwrap();
    assert_eq!(import_nwc(&compress(&file)).unwrap(), plain);
}

#[test]
fn reads_binary_versions() {
    for version in [0x014B, 0x0200, 0x0201] {
        for bytes in [binary_song(version), compress(&binary_song(version))] {
            let import = import_nwc(&bytes).unwrap();
            assert_eq!(import.score.metadata.title, "Binary");
            let staff = &import.score.staves[0];
            assert_eq!((staff.name.as_str(), staff.transposition), ("Oboe", -2));
            assert_eq!((staff.instrument.program, staff.instrument.channel), (68, 4));

            let notes = staff.items.iter().filter_map(|item| match item {
                StaffItem::Note(note) => Some((note.pos, note.accidental)),
                _ => None,
            });
            assert_eq!(
                notes.collect::<Vec<_>>(),
                [(-2, Some(crate::model::Accidental::Sharp)), (0, None)]
            );
            let ending = crate::endings::EndingPasses { numbers: 1, after_jump: true };
            assert!(staff.items.contains(&StaffItem::Ending(ending)));
            let syllables = staff.items.iter().flat_map(|i| i.lyrics()).map(|l| (&*l.text, l.hyphen));
            assert_eq!(syllables.collect::<Vec<_>>(), [("Hel", true), ("lo", false)]);
            // The whole rest fills the 2/4 bar.
            assert!(staff.items.contains(&StaffItem::Rest(crate::bar_rests::bar_rest((2, 4)))));
            // This flag only means a hairpin from 2.00 on.
            let hairpin = StaffItem::Dynamic(DynamicMarking::CrescendoStart);
            assert_eq!(staff.items.contains(&hairpin), version >= 0x0200);
        }
    }
}

#[test]
fn reports_what_it_cannot_keep() {
    let text = "!NoteWorthyComposer(2.75)\n|AddStaff|Name:\"A\"\n|Lyrics|Placement:Bottom\n\
        |Lyric1|Text:\"la la la\"\n|Clef|Type:Treble\n|Note|Dur:8th,Grace|Pos:0\n\
        |Note|Dur:8th,Grace|Pos:1\n|Ending|Endings:1\n|Mystery|Dur:4th\n|Note|Dur:4th|Pos:0\n";
    assert_eq!(
        import_nwc(text.as_bytes()).unwrap().unsupported,
        [
            "lyrics that have no note to go under (2)",
            "items that could not be read (1)"
        ]
    );
}

#[test]
fn fermatas_and_repeat_directions_are_kept() {
    let text = "!NoteWorthyComposer(2.75)\n|AddStaff|Name:\"A\"\n|Clef|Type:Treble\n\
        |Flow|Style:Segno|Pos:8\n|Note|Dur:4th|Pos:0\n|TempoVariance|Style:Fermata|Pause:4|Pos:8\n\
        |Dynamic|Style:p\n|Note|Dur:8th,Grace|Pos:1\n|Note|Dur:4th|Pos:0\n\
        |TempoVariance|Style:Fermata|Pause:0\n|Bar\n|Rest|Dur:4th\n|Flow|Style:DSalFine\n|Bar\n\
        |TempoVariance|Style:Fermata|Pause:9\n|Rest|Dur:4th\n|Rest|Dur:4th\n\
        |TempoVariance|Style:Breath Mark\n|TempoVariance|Style:Fermata\n";
    let import = import_nwc(text.as_bytes()).unwrap();
    let items = &import.score.staves[0].items;
    let sketch: String = items
        .iter()
        .map(|item| match item {
            StaffItem::Clef(_) => 'c',
            StaffItem::Dynamic(_) => 'p',
            StaffItem::Fermata => '^',
            StaffItem::Flow(FlowMark::Segno) => 'S',
            StaffItem::Flow(FlowMark::DalSegnoAlFine) => 'D',
            StaffItem::Barline(_) => '|',
            StaffItem::Rest(_) => 'r',
            item if item.is_grace() => 'g',
            _ => 'n',
        })
        .collect();
    assert_eq!(sketch, "cSnpgn^|^rD|r^r^|");
    assert_eq!(
        import.unsupported,
        ["fermatas with a set length, now held by the length of their note (1)", "breath marks (1)"]
    );
}

#[test]
fn rejects_unknown_versions_and_other_files() {
    let error = import_nwc(&binary_song(0x0132)).unwrap_err();
    assert!(error.contains("1.50"), "{error}");
    assert!(import_nwc(b"{\"format_version\": 1}").is_err());
    assert!(import_nwc(b"").is_err());
    assert!(import_nwc(b"[NWZ]\0not zlib").is_err());
}

/// Release builds abort on panic, so damaged files must always come back as an `Err` or a score.
#[test]
fn damaged_files_do_not_panic() {
    for version in [0x014B, 0x0201] {
        let song = binary_song(version);
        for end in 0..song.len() {
            assert!(import_nwc(&song[..end]).is_err());
        }
        for at in 0..song.len() {
            for value in [0, 1, 0x7F, 0xFF] {
                let mut damaged = song.clone();
                damaged[at] = value;
                let _ = import_nwc(&damaged);
            }
        }
    }
    for end in (0..SONG.len()).filter(|&i| SONG.is_char_boundary(i)) {
        let _ = import_nwc(&SONG.as_bytes()[..end]);
    }
}

/// Imports, saves, reopens and lays out every NoteWorthy file in the folders of `NWC_SAMPLES`. Not run by
/// default because real scores can't be published here:
/// `NWC_SAMPLES=/path/to/scores cargo test samples -- --ignored --nocapture`
#[test]
#[ignore]
fn samples() {
    let folders = std::env::var_os("NWC_SAMPLES").expect("NWC_SAMPLES is not set");
    let mut failures = 0;
    for folder in std::env::split_paths(&folders) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if !path.extension().is_some_and(|e| e == "nwc" || e == "nwctxt") {
                continue;
            }
            match import_nwc(&std::fs::read(&path).unwrap()) {
                Ok(import) => {
                    // Saving must keep everything the import produced.
                    let xml = crate::musicxml::export_musicxml(&import.score);
                    let saved = crate::musicxml::import_musicxml(xml.as_bytes()).unwrap();
                    if saved.score != import.score || !saved.unsupported.is_empty() {
                        failures += 1;
                        println!("{}: CHANGED BY SAVING {:?}", path.display(), saved.unsupported);
                    }
                    let again = import_nwc(export_nwctxt(&import.score).text.as_bytes()).unwrap().score;
                    let sound = |score| {
                        let events = crate::playback::build_timeline(score).events;
                        events.iter().map(|e| (e.staff, e.key, e.velocity)).collect::<Vec<_>>()
                    };
                    let (a, b) = (sound(&again), sound(&import.score));
                    if a != b {
                        failures += 1;
                        let at = a.iter().zip(&b).position(|(a, b)| a != b);
                        println!("{} {} {at:?} {:?}", a.len(), b.len(), at.map(|i| (a[i], b[i])));
                        println!("{}: SOUNDS DIFFERENT AFTER EXPORT", path.display());
                    }
                    let mut editor = crate::editor::EditorState::new();
                    editor.load_score(import.score, None);
                    crate::layout::build_layout(&editor);
                    crate::playback::build_timeline(&editor.score);
                    println!("{}: {:?}", path.display(), import.unsupported);
                }
                Err(error) => {
                    failures += 1;
                    println!("{}: FAILED {error}", path.display());
                }
            }
        }
    }
    assert_eq!(failures, 0);
}

fn layered_song(second: &str) -> NwcImport {
    let staff = |name: &str, layer: &str, items: &str| {
        format!(
            "|AddStaff|Name:\"{name}\"\n|StaffProperties|EndingBar:Single|Lines:5{layer}\n\
             |Clef|Type:Treble\n|Key|Signature:F#\n|TimeSig|Signature:2/4\n{items}\n"
        )
    };
    let text = format!(
        "!NoteWorthyComposer(2.75)\n{}{}{}!NoteWorthyComposer-End\n",
        staff("Low", "|WithNextStaff:Layer", "|Note|Dur:Half|Pos:-4|Opts:Stem=Down"),
        staff("High", "", "|Note|Dur:4th|Pos:3|Opts:Stem=Up\n|Note|Dur:4th|Pos:4|Opts:Stem=Up")
            .replace("|Key|Signature:F#", second),
        staff("Other", "", "|Rest|Dur:Whole"),
    );
    import_nwc(text.as_bytes()).unwrap()
}

#[test]
fn layered_staves_become_voices() {
    let score = layered_song("|Key|Signature:F#").score;
    let staves: Vec<_> = score.staves.iter().map(|s| (s.name.as_str(), s.voice)).collect();
    // Stems point up in the first voice.
    assert_eq!(staves, [("Low", Voice::Top), ("Low", Voice::Bottom), ("Other", Voice::Top)]);
    assert_eq!(score.staves[0].items[3].notes()[0].pos, 3);
    assert_eq!(score.staves[1].items[3].notes()[0].pos, -4);

    let mut again = import_nwc(export_nwctxt(&score).text.as_bytes()).unwrap().score;
    // The export writes the tempo down.
    assert_eq!(again.staves[0].items.remove(3), StaffItem::tempo(120));
    assert_eq!(again.staves, score.staves);
}

#[test]
fn layered_staves_in_different_keys_stay_apart() {
    let import = layered_song("|Key|Signature:Bb");
    assert!(import.score.staves.iter().all(|s| s.voice == Voice::Top));
    assert!(import.unsupported.iter().any(|u| u.contains("layered staves")));
}

#[test]
fn braces_and_brackets_go_both_ways() {
    let staves = |flags: [&str; 5]| -> String {
        let staves = flags.map(|flags| {
            format!("|AddStaff|Name:\"A\"\n|StaffProperties|EndingBar:Single{flags}\n|Clef|Type:Treble\n|Rest|Dur:Whole\n")
        });
        format!("!NoteWorthyComposer(2.75)\n{}!NoteWorthyComposer-End\n", staves.concat())
    };
    use crate::model::StaffJoin::*;
    let flags = ["|WithNextStaff:Brace,ConnectBars", "", "|WithNextStaff:Bracket,ConnectBars", "", ""];
    let import = import_nwc(staves(flags).as_bytes()).unwrap();
    let joins = [Apart, Brace, Apart, Bracket, Apart];
    assert_eq!(crate::staff_groups::joins(&import.score.staves), joins);
    assert!(import.unsupported.is_empty());
    let again = import_nwc(export_nwctxt(&import.score).text.as_bytes()).unwrap().score;
    assert_eq!(crate::staff_groups::joins(&again.staves), joins);

    let flags = ["|WithNextStaff:Bracket", "|WithNextStaff:Brace", "", "", "|WithNextStaff:Brace"];
    let import = import_nwc(staves(flags).as_bytes()).unwrap();
    assert_eq!(crate::staff_groups::joins(&import.score.staves), [Apart, Choir, Choir, Apart, Apart]);
    assert_eq!(import.unsupported.len(), 1);
}

/// One staff in 4/4 with these lines.
fn staff_of(lines: &str) -> NwcImport {
    let text = format!(
        "!NoteWorthyComposer(2.75)\n|AddStaff|Name:\"A\"\n|Clef|Type:Treble\n|TimeSig|Signature:4/4\n{lines}"
    );
    import_nwc(text.as_bytes()).unwrap()
}

/// The start and length of each note in quarters, with its pitch.
fn sounding(score: &Score) -> Vec<(f64, f64, u8)> {
    let events = crate::playback::build_timeline(score).events;
    let beats = |seconds: f64| (seconds * f64::from(score.tempo_map.base_bpm) / 60.0 * 1000.0).round() / 1000.0;
    let mut notes = Vec::new();
    for (i, on) in events.iter().enumerate().filter(|(_, e)| e.velocity > 0) {
        let same = |e: &&crate::playback::TimelineEvent| {
            e.velocity == 0 && (e.staff, e.key) == (on.staff, on.key) && e.seconds > on.seconds
        };
        let off = events[i..].iter().find(same).unwrap();
        // Notes end a little early.
        let length = (beats(off.seconds - on.seconds) * 2.0).ceil() / 2.0;
        notes.push((beats(on.seconds), length, on.key));
    }
    notes.sort_by(|a, b| a.partial_cmp(b).unwrap());
    notes
}

#[test]
fn chords_with_two_rhythms_become_voices() {
    let import = staff_of(
        "|Note|Dur:Half|Pos:0\n|Chord|Dur:8th|Pos:0|Opts:Stem=Up,Beam=First|Dur2:4th|Pos2:-5\n\
         |Note|Dur:8th|Pos:-2|Opts:Stem=Up,Beam=End\n|Rest|Dur:4th\n|Bar\n|Note|Dur:Whole|Pos:1\n",
    );
    assert!(import.unsupported.is_empty(), "{:?}", import.unsupported);
    let staves = &import.score.staves;
    assert_eq!(staves.iter().map(|s| s.voice).collect::<Vec<_>>(), [Voice::Top, Voice::Bottom]);
    let half = duration(DurationBase::Half, 0);
    let quarter = duration(DurationBase::Quarter, 0);
    let second = &staves[1].items;
    assert_eq!(second[2], StaffItem::Space(half));
    assert_eq!((second[3].notes()[0].pos, second[3].notes()[0].duration), (-5, quarter));
    assert_eq!(second[4], StaffItem::Space(quarter));
    // A bar without notes shows no rests there anyway.
    let whole = duration(DurationBase::Whole, 0);
    assert_eq!(second[6], StaffItem::Rest(whole));
    assert_eq!(
        sounding(&import.score),
        [(0.0, 2.0, 71), (2.0, 0.5, 71), (2.0, 1.0, 62), (2.5, 0.5, 67), (4.0, 4.0, 72)]
    );
}

#[test]
fn rests_written_together_with_notes_keep_both() {
    let import = staff_of(
        "|RestChord|Dur:8th|Dur2:Half|Pos2:-4|Opts:Stem=Down\n|Note|Dur:8th|Pos:3\n|Note|Dur:4th|Pos:3\n\
         |RestChord|Dur:Half|Dur2:Half|Pos2:1\n",
    );
    assert_eq!(import.unsupported, Vec::<String>::new());
    let score = &import.score;
    assert_eq!(score.staves[0].items[2], StaffItem::Rest(duration(DurationBase::Eighth, 0)));
    assert_eq!(sounding(score), [(0.0, 2.0, 64), (0.5, 0.5, 76), (1.0, 1.0, 76), (2.0, 2.0, 72)]);
}

#[test]
fn held_notes_beyond_the_bar_or_a_third_voice_are_shortened_and_reported() {
    let over = staff_of("|Chord|Dur:4th|Pos:0|Dur2:Half|Pos2:-4\n|Bar\n|Note|Dur:4th|Pos:0\n");
    assert_eq!(over.unsupported, ["chords with two rhythms, now the shorter one (1)"]);
    assert_eq!(over.score.staves.len(), 1);
    assert_eq!(over.score.staves[0].items[2].notes().len(), 2);

    let chord = |pos: i32| format!("|Chord|Dur:4th|Pos:{pos}|Dur2:Whole|Pos2:{}\n", pos - 4);
    let lines = format!("{}{}{}|Note|Dur:4th|Pos:0\n", chord(4), chord(3), chord(2).replace("Whole", "Half"));
    let crowded = staff_of(&lines.replacen("Dur2:Whole|Pos2:-1", "Dur2:Half,Dotted|Pos2:-1", 1));
    assert_eq!(crowded.unsupported, ["chords with two rhythms, now the shorter one (1)"]);
    assert_eq!(crowded.score.staves.len(), 3);
}

#[test]
fn accidentals_and_ties_reach_the_other_voice() {
    // The sharp on the first note also holds for the held one, which is tied to the last note.
    let import = staff_of(
        "|Note|Dur:Half|Pos:#-3\n|Chord|Dur:4th|Pos:2|Opts:Stem=Up|Dur2:Half|Pos2:-3^\n|Note|Dur:4th|Pos:2\n\
         |Bar\n|Note|Dur:Whole|Pos:-3\n",
    );
    assert!(import.unsupported.is_empty());
    let notes = sounding(&import.score);
    assert_eq!(notes, [(0.0, 2.0, 66), (2.0, 1.0, 74), (2.0, 6.0, 66), (3.0, 1.0, 74)]);
}

#[test]
fn only_unusual_stems_and_beams_are_set() {
    let import = staff_of(
        "|Note|Dur:8th|Pos:-3|Opts:Stem=Up,Beam=First\n|Note|Dur:8th|Pos:-3|Opts:Stem=Up,Beam=End\n\
         |Note|Dur:8th|Pos:-3|Opts:Stem=Down\n|Note|Dur:8th|Pos:-3\n|Note|Dur:4th|Pos:-3|Opts:Stem=Down\n\
         |Note|Dur:4th|Pos:3|Opts:Stem=Down\n",
    );
    assert!(import.unsupported.is_empty(), "{:?}", import.unsupported);
    let staff = &import.score.staves[0];
    assert_eq!(crate::beaming::beamed_items(staff), [[2, 3]]);
    let stems: Vec<_> = staff.items[2..8].iter().map(|i| i.stem_mode()).collect();
    use StemMode::{Auto, Down};
    assert_eq!(stems, [Auto, Auto, Down, Auto, Down, Auto]);
}

#[test]
fn line_breaks_lyricist_and_comments_are_kept() {
    let song = "|SongInfo|Title:\"T\"|Author:\"C\"|Lyricist:\"A Poet\"|Comments:\"Slowly\\nplease\"\n";
    let text = format!(
        "!NoteWorthyComposer(2.75)\n{song}|AddStaff|Name:\"A\"\n|Clef|Type:Treble\n|Note|Dur:4th|Pos:0\n\
         |Bar|SysBreak:Y\n|Spacer|Width:30\n|Note|Dur:4th|Pos:1\n"
    );
    let import = import_nwc(text.as_bytes()).unwrap();
    assert!(import.unsupported.is_empty(), "{:?}", import.unsupported);
    let score = import.score;
    assert_eq!(score.metadata.lyricist, "A Poet");
    assert_eq!(score.metadata.comments, "Slowly\nplease");
    assert_eq!(score.staves[0].items[3], StaffItem::LineBreak);
    let export = export_nwctxt(&score).text;
    assert!(export.contains("|Bar|SysBreak:Y\r\n") && export.contains("Comments:\"Slowly\\nplease\""), "{export}");
}

#[test]
fn hidden_rests_leave_the_time_to_other_voices() {
    let import = staff_of("|Rest|Dur:Half|Visibility:Never\n|Note|Dur:Half|Pos:0\n");
    assert!(import.unsupported.is_empty());
    assert_eq!(import.score.staves[0].items[2], StaffItem::Space(duration(DurationBase::Half, 0)));
}

#[test]
fn a_rest_for_several_bars_becomes_single_bars() {
    let import = staff_of("|TimeSig|Signature:3/4\n|RestMultiBar|NumBars:3\n|Bar\n|Note|Dur:4th|Pos:0\n");
    assert!(import.unsupported.is_empty(), "{:?}", import.unsupported);
    let staff = &import.score.staves[0];
    let rests = staff.items.iter().filter(|i| matches!(i, StaffItem::Rest(_))).count();
    let bars = staff.items.iter().filter(|i| matches!(i, StaffItem::Barline(_))).count();
    // One more ends the music.
    assert_eq!((rests, bars), (3, 4));
    assert_eq!(sounding(&import.score), [(9.0, 1.0, 71)]);
    let unclear = staff_of("|RestMultiBar\n|Note|Dur:4th|Pos:0\n");
    assert_eq!(unclear.unsupported.len(), 1);
}
