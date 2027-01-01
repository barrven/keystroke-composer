//! Reads a printed hymn from the PDF file to the score.

use std::path::Path;

use omr::models::Models;
use omr::{read_pdf, Error};

fn models() -> Models {
    Models::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("models")).unwrap()
}

/// The text of every element with this name.
fn texts<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    let after = xml.split(open.as_str()).skip(1);
    after.filter_map(|rest| rest.split(close.as_str()).next()).collect()
}

#[test]
fn reads_a_hymn() {
    // "Amazing Grace", in the public domain, printed by the app.
    let pdf = include_bytes!("amazing-grace.pdf").to_vec();
    let mut last = 0.0;
    let xml = read_pdf(pdf, &models(), |progress| {
        assert_eq!((progress.page, progress.pages), (1, 1));
        assert!(progress.done >= last && progress.done <= 1.0);
        last = progress.done;
        true
    })
    .unwrap();
    assert_eq!(last, 1.0);
    assert_eq!(xml.matches("<part id").count(), 2, "treble and bass staff");
    assert_eq!(texts(&xml, "beats"), ["3", "3"]);
    assert_eq!(texts(&xml, "fifths"), ["1", "1"]);
    let treble = xml.split("</part>").next().unwrap();
    assert_eq!(treble.matches("<measure ").count(), 15);

    // The melody is the highest note of each chord: "Amazing grace! How sweet".
    let measures: Vec<&str> = treble.split("<measure ").skip(1).collect();
    let highest = |measure: &str| {
        let notes = measure.split("<note>").skip(1).filter(|n| n.contains("<voice>1<"));
        let mut melody: Vec<String> = Vec::new();
        for note in notes {
            let pitch = [texts(note, "step"), texts(note, "octave")].concat().concat();
            if note.contains("<chord/>") {
                melody.pop();
            }
            melody.push(pitch);
        }
        melody
    };
    assert_eq!(highest(measures[1]), ["G4", "B4", "G4"]);
    assert_eq!(highest(measures[2]), ["B4", "A4"]);

    assert_eq!(texts(&xml, "work-title"), ["Amazing Grace"]);
    assert_eq!(texts(&xml, "per-minute"), ["100"]);
    let lyrics = treble.split("<lyric number=\"").skip(1);
    let verse = |number: &str| -> Vec<&str> {
        lyrics.clone().filter(|l| l.starts_with(number)).flat_map(|l| texts(l, "text")).collect()
    };
    let first = "A maz ing grace! How sweet the sound That saved a wretch like me! I once was lost, but \
        now am found; Was blind, but now I see.";
    assert_eq!(verse("1").join(" "), first);
    assert!(verse("7").join(" ").starts_with("When we've been there ten thou sand years, Bright shin ing"));
}

#[test]
fn says_what_is_wrong_with_a_file() {
    let models = models();
    assert_eq!(read_pdf(b"no PDF".to_vec(), &models, |_| true), Err(Error::NotAPdf));
    let hymn = include_bytes!("amazing-grace.pdf").to_vec();
    assert_eq!(read_pdf(hymn, &models, |_| false), Err(Error::Canceled));
}

#[test]
fn tells_cue_notes_from_those_to_be_played() {
    // Three bars, two of cue notes over a rest, and one that starts with cue notes.
    let pdf = include_bytes!("cue-notes.pdf").to_vec();
    let xml = read_pdf(pdf, &models(), |_| true).unwrap();
    let in_measure = |measure: &str| {
        let notes = measure.split("<note>").skip(1).filter(|n| n.contains("<pitch>"));
        notes.map(|n| if n.contains("<cue/>") { 'c' } else if n.contains("<grace/>") { 'g' } else { 'n' }).collect::<String>()
    };
    let measures: Vec<String> = xml.split("<measure ").skip(1).map(in_measure).collect();
    assert_eq!(measures, ["nnnn", "nn", "gnnn", "cccccc", "ccc", "ccnn", "nn", "nnnn", "n"]);
}
