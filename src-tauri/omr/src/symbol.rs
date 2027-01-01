//! What the transformer reads: the vocabulary of its output branches, and symbols made of them.
//! Ported from homr's `transformer/vocabulary.py`.

use std::sync::OnceLock;

use num_rational::Ratio;

/// A length in whole notes.
pub type Length = Ratio<i64>;

/// Branch value of symbols that a branch says nothing about.
pub const NONE: &str = ".";
/// Branch value of notes without a decoration.
pub const EMPTY: &str = "_";
/// All multi-measure rests. The number above them is read by its own model.
pub const MULTIREST: &str = "rest_2m";

const DYNAMICS: &str = "pppp ppp pp p mp mf f ff fff sfz sffz fp sf fz rf rfz sfp empty";
const DYNAMICS_MODIFIERS: &str =
    "piu dolce poco espress subito atempo leggiero pocopiu sempre";
const ARTICULATIONS: &str = "accent accent_accentStrong accent_arpeggiate \
accent_arpeggiate_fermata accent_arpeggiate_staccato accent_arpeggiate_tenuto accent_breathMark \
accent_breathMark_fermata accent_fermata accent_fermata_tremolo accent_staccatissimo \
accent_staccato accent_staccato_tenuto accent_staccato_tremolo accent_staccato_trill \
accent_tenuto accent_tremolo accent_trill accentStrong accentStrong_arpeggiate \
accentStrong_arpeggiate_fermata accentStrong_arpeggiate_staccato accentStrong_arpeggiate_tenuto \
accentStrong_breathMark accentStrong_breathMark_fermata accentStrong_fermata \
accentStrong_fermata_tremolo accentStrong_staccatissimo accentStrong_staccato \
accentStrong_staccato_tenuto accentStrong_staccato_tremolo accentStrong_staccato_trill \
accentStrong_tenuto accentStrong_tremolo accentStrong_trill arpeggiate arpeggiate_breathMark \
arpeggiate_fermata arpeggiate_fermata_staccato arpeggiate_fermata_tenuto \
arpeggiate_staccatissimo arpeggiate_staccatissimo_staccato arpeggiate_staccato \
arpeggiate_staccato_tenuto arpeggiate_tenuto arpeggiate_tremolo arpeggiate_trill breathMark \
breathMark_fermata breathMark_fermata_tenuto breathMark_staccato breathMark_tenuto \
breathMark_tremolo breathMark_trill fermata fermata_staccato fermata_tenuto fermata_tremolo \
fermata_trill fermata_turn mordent staccatissimo staccatissimo_staccato \
staccatissimo_staccato_tenuto staccatissimo_staccato_tenuto_trill staccatissimo_tenuto staccato \
staccato_tenuto staccato_tremolo staccato_trill staccato_turn tenuto tenuto_tremolo tenuto_trill \
tremolo trill trill_turn turn";
const MORE_ARTICULATIONS: &str = "accent_accentStrong_tremolo accent_arpeggiate_staccatissimo \
accent_fermata_trill fermata_mordent_staccato_trill fermata_staccatissimo mordent_staccato \
mordent_trill";

/// The names of the numbers that each branch of the decoder puts out.
pub struct Vocabulary {
    pub rhythm: Vec<String>,
    pub pitch: Vec<String>,
    pub lift: Vec<String>,
    pub articulation: Vec<String>,
    pub slur: Vec<String>,
    pub position: Vec<String>,
}

pub fn vocabulary() -> &'static Vocabulary {
    static VOCABULARY: OnceLock<Vocabulary> = OnceLock::new();
    VOCABULARY.get_or_init(Vocabulary::new)
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_string).collect()
}

impl Vocabulary {
    fn new() -> Self {
        let mut rhythm = words(
            "PAD BOS EOS chord barline doublebarline bolddoublebarline repeatStart repeatEnd \
             repeatEndStart voltaStart voltaStop voltaDiscontinue clef_F3 clef_F4 clef_F5 \
             clef_C1 clef_C2 clef_C3 clef_C4 clef_C5 clef_G1 clef_G2 clef_TAB5",
        );
        rhythm.extend((-7..=7).map(|c| format!("keySignature_{c}")));
        rhythm.extend([1, 2, 3, 4, 6, 8, 12, 16, 32, 48].map(|c| format!("timeSignature/{c}")));
        rhythm.extend((2..=10).map(|c| format!("rest_{c}m")));
        for kind in ["note", "rest"] {
            for value in [0, 1, 2, 3, 4, 5, 6, 8, 10, 12, 16, 32, 64, 128] {
                for grace in ["", "G"] {
                    rhythm.extend(["", ".", ".."].map(|dots| format!("{kind}_{value}{grace}{dots}")));
                }
            }
            for value in [7, 11, 13, 18, 20, 21, 22, 24, 26, 28, 30, 34, 36, 40, 48, 56, 96] {
                rhythm.push(format!("{kind}_{value}"));
            }
        }
        rhythm.extend(DYNAMICS.split(' ').map(|d| format!("dynamic_{d}")));
        rhythm.extend(words(
            "clef_G2_8vb clef_G2_8va clef_F4_8vb clef_F4_8va octaveShift_8va octaveShift_8vb \
             octaveShiftStop",
        ));

        let mut pitch = words(". _");
        for octave in (0..10).rev() {
            pitch.extend(["B", "A", "G", "F", "E", "D", "C"].map(|n| format!("{n}{octave}")));
        }

        let mut articulation = words(". _");
        articulation.extend(words(ARTICULATIONS));
        articulation.extend(DYNAMICS_MODIFIERS.split(' ').map(|d| format!("dynamic_{d}")));
        articulation.extend(words(MORE_ARTICULATIONS));

        let slurs = ["slurStart_slurStop", "slurStart", "slurStop"];
        let mut slur = words(". _");
        slur.extend(slurs.map(str::to_string));
        for beam in ["beamStart", "beamContinue", "beamStop"] {
            slur.push(beam.to_string());
            slur.extend(slurs.map(|s| format!("{beam}_{s}")));
        }

        Vocabulary {
            rhythm,
            pitch,
            lift: words(". _ # ## N b bb"),
            articulation,
            slur,
            position: words(". upper upper2 lower lower2"),
        }
    }
}

/// The side of a tremolo between two notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TremoloSide {
    Start,
    Stop,
}

/// A syllable of the lyrics.
#[derive(Clone, Debug, PartialEq)]
pub struct Syllable {
    /// Counted from 1.
    pub verse: usize,
    pub text: String,
    /// Whether the word started before it, and goes on after it.
    pub continues: bool,
    pub goes_on: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Words {
    pub text: String,
    pub is_above: bool,
    /// Quarter notes per minute, if it is a tempo mark.
    pub tempo: Option<u16>,
}

/// The two ends of a crescendo or diminuendo wedge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WedgeEnd {
    /// At the start of the note.
    Crescendo,
    Diminuendo,
    /// At the end of the note.
    Stop,
}

/// A symbol on a staff, or `chord`, which joins the symbols around it.
#[derive(Clone, Debug, PartialEq)]
pub struct Symbol {
    pub rhythm: String,
    pub pitch: String,
    pub lift: String,
    /// How likely the lift is right, from 0 to 1.
    pub lift_certainty: f32,
    pub articulation: String,
    pub slur: String,
    pub position: String,
    /// Roughly where it is on the page, in pixels.
    pub place: Option<(f32, f32)>,
    /// Whether another instrument plays this note, and it is only shown.
    pub is_cue: bool,
    pub lyrics: Vec<Syllable>,
    /// Text that starts here.
    pub words: Vec<Words>,
    pub wedges: Vec<WedgeEnd>,
    /// A rehearsal letter or number of the measure that starts here.
    pub mark: Option<String>,
    /// One of the two notes of a tremolo, which sounds half as long as it is written.
    pub tremolo: Option<TremoloSide>,
}

/// A written note value: `kern` is 4 for a quarter, 0 for a breve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Value {
    pub kern: i64,
    pub dots: usize,
    /// Notes in the time of normal ones, `(1, 1)` outside of tuplets.
    pub tuplet: (i64, i64),
    /// How long it sounds, 0 for grace notes.
    pub length: Length,
}

impl Symbol {
    pub fn new(rhythm: impl Into<String>) -> Self {
        Symbol::from_parts([rhythm.into().as_str(), NONE, NONE, NONE, NONE, NONE])
    }

    pub fn from_parts(parts: [&str; 6]) -> Self {
        let [rhythm, pitch, lift, articulation, slur, position] = parts.map(str::to_string);
        Symbol {
            rhythm,
            pitch,
            lift,
            lift_certainty: 1.0,
            articulation,
            slur,
            position,
            place: None,
            is_cue: false,
            lyrics: Vec::new(),
            words: Vec::new(),
            wedges: Vec::new(),
            mark: None,
            tremolo: None,
        }
    }

    pub fn at(mut self, position: &str) -> Self {
        self.position = position.to_string();
        self
    }

    pub fn is_note(&self) -> bool {
        self.rhythm.starts_with("note")
    }

    /// Notes and rests.
    pub fn is_timed(&self) -> bool {
        self.is_note() || self.rhythm.starts_with("rest")
    }

    pub fn is_multirest(&self) -> bool {
        self.rhythm.starts_with("rest") && self.rhythm.ends_with('m')
    }

    pub fn is_grace(&self) -> bool {
        self.rhythm.contains('G') && self.is_timed()
    }

    pub fn is_barline(&self) -> bool {
        self.rhythm.contains("barline") || self.rhythm.contains("repeat")
    }

    pub fn is_clef(&self) -> bool {
        self.rhythm.starts_with("clef")
    }

    pub fn is_lower(&self) -> bool {
        self.position.starts_with("lower")
    }

    /// Symbols are ordered by their text within a chord.
    fn text(&self) -> String {
        [
            self.rhythm.as_str(),
            &self.pitch,
            &self.lift,
            &self.articulation,
            &self.slur,
            &self.position,
        ]
        .join(" ")
    }

    pub fn length(&self) -> Length {
        self.value().length
    }

    pub fn value(&self) -> Value {
        let kern = match self.rhythm.split_once('_') {
            Some((_, kern)) if self.is_timed() => kern,
            _ => {
                return Value {
                    kern: 1,
                    dots: 0,
                    tuplet: (1, 1),
                    length: Length::from(0),
                }
            }
        };
        let mut value = parse_kern(kern);
        if self.tremolo.is_some() {
            value.tuplet = (2, 1);
            value.length /= 2;
        }
        value
    }

    fn without_tuplet(&self) -> Symbol {
        let mut result = self.clone();
        if let Some((kind, kern)) = self.rhythm.split_once('_').filter(|_| self.is_timed()) {
            let end = kern.find(|c: char| !c.is_ascii_digit()).unwrap_or(kern.len());
            let (number, rest) = kern.split_at(end);
            let number: i64 = number.parse().unwrap_or(4);
            let plain = match number {
                n if rest == "m" || n == 0 => n,
                n if n % 3 == 0 => n / 3 * 2,
                n if n % 5 == 0 => n / 5 * 4,
                n if n % 7 == 0 => n / 7 * 4,
                n => n,
            };
            result.rhythm = format!("{kind}_{plain}{rest}");
        }
        result
    }
}

fn parse_kern(kern: &str) -> Value {
    let plain = |kern, dots, length| Value { kern, dots, tuplet: (1, 1), length };
    if kern.ends_with('m') {
        return plain(4, 0, Length::from(1));
    }
    let end = kern.find(|c: char| !c.is_ascii_digit()).unwrap_or(kern.len());
    let base: i64 = kern[..end].parse().unwrap_or(4);
    let dots = kern.matches('.').count();
    if kern.contains('G') {
        return plain(base, dots, Length::from(0));
    }
    let dotted = |length: Length| length * (Length::from(2) - Length::new(1, 1 << dots));
    if base == 0 {
        return plain(0, dots, dotted(Length::from(1)));
    }
    if base & (base - 1) == 0 {
        return plain(base, dots, dotted(Length::new(1, base)));
    }
    let normal = 1 << (63 - base.leading_zeros());
    let ratio = Length::new(base, normal);
    Value {
        kern: normal,
        dots,
        tuplet: (*ratio.numer(), *ratio.denom()),
        length: dotted(Length::new(1, normal)) / ratio,
    }
}

/// The symbols between `chord` tokens as groups.
pub fn group_into_chords(symbols: &[Symbol]) -> Vec<Vec<Symbol>> {
    let mut chords: Vec<Vec<Symbol>> = Vec::new();
    let mut joins = false;
    for symbol in symbols {
        if symbol.rhythm == "chord" {
            joins = true;
            continue;
        }
        match chords.last_mut() {
            Some(chord) if joins => chord.push(symbol.clone()),
            _ => chords.push(vec![symbol.clone()]),
        }
        joins = false;
    }
    chords
}

pub fn sort_chord(chord: &mut [Symbol]) {
    chord.sort_by_key(|s| std::cmp::Reverse(s.text()));
}

fn flatten(chords: Vec<Vec<Symbol>>) -> Vec<Symbol> {
    let mut result = Vec::new();
    for chord in chords {
        for (i, symbol) in chord.into_iter().enumerate() {
            if i > 0 {
                result.push(Symbol::new("chord"));
            }
            result.push(symbol);
        }
    }
    result
}

/// Leaves out what was read in a lower staff where there is none.
pub fn only_upper_staff(symbols: &[Symbol]) -> Vec<Symbol> {
    let mut chords = group_into_chords(symbols);
    chords.iter_mut().for_each(|chord| chord.retain(|symbol| !symbol.is_lower()));
    flatten(chords)
}

/// Cleans up what the transformer read in one voice of a page.
pub fn clean_up(symbols: &[Symbol]) -> Vec<Symbol> {
    let mut chords = group_into_chords(symbols);
    remove_surplus_tuplets(&mut chords);
    move_to_upper_staff_without_lower_clef(&mut chords);
    for chord in &mut chords {
        remove_double_notes(chord);
    }
    flatten(chords)
}

/// Leaves out clefs, keys and time signatures that only repeat the current ones, as they do at
/// the start of every line.
pub fn remove_repeated_signs(symbols: &[Symbol]) -> Vec<Symbol> {
    let mut chords = group_into_chords(symbols);
    let mut current = [const { String::new() }; 4];
    for chord in &mut chords {
        chord.retain(|symbol| {
            let slot = if symbol.is_clef() {
                symbol.is_lower() as usize
            } else if symbol.rhythm.starts_with("keySignature") {
                2
            } else if symbol.rhythm.starts_with("timeSignature") {
                3
            } else {
                return true;
            };
            let is_new = current[slot] != symbol.rhythm;
            current[slot].clone_from(&symbol.rhythm);
            is_new
        });
    }
    flatten(chords)
}

/// The transformer tends to see too many tuplets. Measures shorter than the others lose theirs.
fn remove_surplus_tuplets(chords: &mut [Vec<Symbol>]) {
    let ends_measure = |chord: &Vec<Symbol>| chord.first().is_some_and(Symbol::is_barline);
    let mut lengths: Vec<Length> = Vec::new();
    for measure in chords.split_inclusive(ends_measure) {
        lengths.push(measure.iter().map(|chord| shortest_length(chord)).sum());
    }
    let mut sorted = lengths.clone();
    sorted.sort();
    let Some(&typical) = sorted.get(sorted.len() / 2) else {
        return;
    };
    for (measure, length) in chords.split_inclusive_mut(ends_measure).zip(lengths) {
        if length < typical {
            for symbol in measure.iter_mut().flatten() {
                *symbol = symbol.without_tuplet();
            }
        }
    }
}

fn shortest_length(chord: &[Symbol]) -> Length {
    let lengths = chord.iter().filter(|s| s.is_timed()).map(Symbol::length);
    lengths.filter(|l| *l > Length::from(0)).min().unwrap_or_default()
}

/// Only a staff which starts with a clef for it has a lower staff. Decided line by line.
fn move_to_upper_staff_without_lower_clef(chords: &mut [Vec<Symbol>]) {
    let mut has_lower_clef = false;
    let mut line_start = 0;
    for (i, chord) in chords.iter_mut().enumerate() {
        if chord.iter().any(|s| s.rhythm == "newline") {
            has_lower_clef = false;
            line_start = i + 1;
        }
        for symbol in chord {
            has_lower_clef |= i.saturating_sub(line_start) < 5 && symbol.is_clef() && symbol.is_lower();
            if !has_lower_clef {
                symbol.position = symbol.position.replace("lower", "upper");
            }
        }
    }
}

fn remove_double_notes(chord: &mut Vec<Symbol>) {
    if !chord.first().is_some_and(Symbol::is_timed) {
        return;
    }
    let mut seen: Vec<(String, String)> = Vec::new();
    chord.retain(|symbol| {
        let key = (symbol.pitch.clone(), symbol.position.clone());
        let is_new = !seen.contains(&key);
        if is_new {
            seen.push(key);
        }
        is_new
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vocabulary_has_the_sizes_the_decoder_was_trained_with() {
        let v = vocabulary();
        assert_eq!(v.rhythm.len(), 285);
        assert_eq!(v.rhythm[2], "EOS");
        assert_eq!(v.pitch.len(), 72);
        assert_eq!(v.pitch[2], "B9");
        assert_eq!(v.slur.len(), 17);
    }

    #[test]
    fn lengths_of_note_values() {
        let length = |rhythm| Symbol::new(rhythm).length();
        assert_eq!(length("note_4"), Length::new(1, 4));
        assert_eq!(length("note_4.."), Length::new(7, 16));
        assert_eq!(length("note_12"), Length::new(1, 12));
        assert_eq!(length("rest_0"), Length::from(1));
        assert_eq!(length("note_8G"), Length::from(0));
        assert_eq!(length("barline"), Length::from(0));
        assert_eq!(Symbol::new("note_12").value().tuplet, (3, 2));
        assert_eq!(Symbol::new("note_12").without_tuplet().rhythm, "note_8");
    }
}
