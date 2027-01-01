//! Tells from the names beside the staves, or at the top of a single part, which instruments the
//! staves are for, and how those sound.

use crate::parts::Line;
use crate::staves::Staff;
use crate::text::TextLine;
use crate::words::{center_y, rows_of};

/// Text that is less certain is mostly clefs and braces that look like letters.
const LEAST_CERTAINTY: f32 = 0.85;
/// Names of instruments are hardly ever read by chance.
const LEAST_FOR_NAMES: f32 = 0.7;
/// How far the middle of a name may be from the middle of its staff, in distances between lines.
const FARTHEST_NAME: f32 = 3.5;
/// How far apart the rows of a name can be.
const FARTHEST_ROW: f32 = 3.5;
/// The same for the numbers of players. Numbers of bars are farther away.
const FARTHEST_NUMBER: f32 = 2.5;
/// Names closer to the staff than this can be those of cues.
const FARTHEST_CUE: f32 = 4.0;
/// Words with fewer letters than this must be spelled right.
const SHORTEST_MISREAD: usize = 6;

/// How an instrument sounds compared to what is written, in semitones.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sounds {
    /// Always this far away.
    By(i32),
    /// By octaves, unless the clef has an 8 that says so.
    Octaves(i32),
    /// In this key if the name has no other (0 is C and 11 is B), at the nearest place to C.
    In(i32),
    /// The same, an octave lower in treble clef.
    LowIn(i32),
    /// The same, but always below C.
    Horn(i32),
    /// As written, but this far away in treble clef.
    InTreble(i32),
    Drums,
}
use Sounds::*;

#[derive(Debug, PartialEq)]
struct Kind {
    /// Ways to write it, in lower case without accents. The words can be in any order.
    names: &'static [&'static str],
    /// In General MIDI, from 0.
    program: u8,
    sounds: Sounds,
}

const fn kind(program: u8, sounds: Sounds, names: &'static [&'static str]) -> Kind {
    Kind { names, program, sounds }
}

const PIANO: usize = 0;
const VOICE: usize = 1;
const TRUMPET: usize = 2;
const TROMBONE: usize = 3;
const VIOLA: usize = 4;
const DOUBLE_BASS: usize = 5;
const ALTO_SAX: usize = 6;
const TENOR_SAX: usize = 7;
const EUPHONIUM: usize = 8;
// These can be voices or instruments, see `meant`.
const SOPRANO: usize = 9;
const ALTO: usize = 10;
const TENOR: usize = 11;
const BARITONE: usize = 12;
const BASS: usize = 13;

const CHOIR: u8 = 52;

#[rustfmt::skip]
static KINDS: &[Kind] = &[
    kind(0, By(0), &["piano", "pianoforte", "klavier", "pno", "pf", "pft", "klav", "fortepiano"]),
    kind(CHOIR, By(0), &[
        "voice", "voices", "vocal", "vocals", "voix", "voce", "canto", "chant", "gesang", "singstimme", "stimme",
        "choir", "chorus", "chor", "coro", "choeur", "mezzo soprano", "contralto", "countertenor", "women", "men",
        "bass voice", "alto voice", "tenor voice", "baritone voice",
    ]),
    kind(56, In(10), &[
        "trumpet", "trumpets", "tpt", "tpts", "trpt", "trp", "tromba", "trombe", "trompete", "trompeten",
        "trompette", "trompettes", "trompeta", "tr", "trb",
    ]),
    kind(57, InTreble(-14), &[
        "trombone", "trombones", "tromboni", "tbn", "tbns", "trbn", "posaune", "posaunen", "pos",
        "tenor trombone", "trombon", "tromb",
    ]),
    kind(41, By(0), &["viola", "violas", "viole", "vla", "va", "vle", "bratsche", "bratschen", "br"]),
    kind(43, Octaves(-12), &[
        "double bass", "double basses", "contrabass", "contrabasses", "contrabasso", "contrabassi", "contrebasse",
        "contrebasses", "kontrabass", "kontrabasse", "string bass", "upright bass", "bassi", "cb", "kb", "db",
        "contrabajo",
    ]),
    kind(65, By(-9), &["alto saxophone", "alto saxophones", "alto sax", "altsaxophon", "sassofono contralto", "saxo alto", "asx"]),
    kind(66, By(-14), &["tenor saxophone", "tenor saxophones", "tenor sax", "tenorsaxophon", "sassofono tenore", "saxo tenor", "tsx"]),
    kind(58, InTreble(-14), &["euphonium", "euphoniums", "euph", "baritone horn", "baritone tc", "baritone bc"]),
    kind(CHOIR, By(0), &["soprano", "sopranos", "sopran", "sopr"]),
    kind(CHOIR, By(0), &["alto", "altos", "alt"]),
    kind(CHOIR, By(0), &["tenor", "tenors", "tenore"]),
    kind(CHOIR, By(0), &["baritone", "bariton", "baryton", "baritono"]),
    kind(CHOIR, By(0), &["bass", "basses", "basso", "basse"]),

    kind(6, By(0), &["harpsichord", "cembalo", "clavecin", "clavicembalo", "hpschd"]),
    kind(4, By(0), &["electric piano", "keyboard", "keyboards", "rhodes", "e piano"]),
    kind(8, Octaves(12), &["celesta", "celeste", "cel"]),
    kind(9, Octaves(24), &["glockenspiel", "glock", "orchestra bells", "campanelli"]),
    kind(11, By(0), &["vibraphone", "vibraphon", "vib", "vibes"]),
    kind(12, By(0), &["marimba", "mar"]),
    kind(13, Octaves(12), &["xylophone", "xylophon", "xyl", "silofono"]),
    kind(14, By(0), &["tubular bells", "chimes", "campane"]),
    kind(19, By(0), &["organ", "orgel", "organo", "orgue", "org", "pipe organ"]),
    kind(21, By(0), &["accordion", "akkordeon", "accordeon", "fisarmonica"]),
    kind(22, By(0), &["harmonica", "mundharmonika"]),
    kind(24, Octaves(-12), &["guitar", "guitars", "gitarre", "guitare", "chitarra", "guitarra", "gtr", "git", "classical guitar"]),
    kind(25, Octaves(-12), &["acoustic guitar", "steel guitar"]),
    kind(27, Octaves(-12), &["electric guitar", "lead guitar", "rhythm guitar", "e guitar"]),
    kind(33, Octaves(-12), &["bass guitar", "electric bass", "e bass", "fretless bass"]),
    kind(40, By(0), &[
        "violin", "violins", "violino", "violini", "violine", "violinen", "violon", "violons", "vln", "vlns",
        "vl", "vn", "vni", "viol", "geige", "geigen",
    ]),
    kind(42, By(0), &[
        "cello", "cellos", "celli", "violoncello", "violoncelli", "violoncelle", "violoncelles", "violoncellos",
        "vc", "vcl", "vlc", "vcllo",
    ]),
    kind(46, By(0), &["harp", "harps", "harfe", "harpe", "arpa", "hp", "hrp"]),
    kind(47, By(0), &["timpani", "timp", "pauken", "timbales", "kettledrums", "pk"]),
    kind(48, By(0), &["strings", "string section", "streicher", "archi", "str"]),
    kind(56, In(10), &["cornet", "cornets", "cornetto", "cornetti", "kornett", "cnt", "crt", "cor net"]),
    kind(56, In(10), &["flugelhorn", "flugel", "flugelhorns", "flghn", "flhn", "bugle"]),
    kind(56, LowIn(10), &["bass trumpet", "basstrompete"]),
    kind(56, By(10), &["piccolo trumpet"]),
    kind(57, By(0), &["bass trombone", "bassposaune", "trombone basso", "b tbn", "contrabass trombone"]),
    kind(58, By(0), &["tuba", "tubas", "tba", "basstuba", "sousaphone"]),
    kind(58, InTreble(-21), &["eb bass", "es bass"]),
    kind(58, InTreble(-26), &["bb bass"]),
    kind(60, Horn(5), &[
        "horn", "horns", "horner", "french horn", "french horns", "corno", "corni", "cor", "cors", "waldhorn",
        "hn", "hns", "hr", "hrn", "trompa",
    ]),
    kind(60, By(-9), &["tenor horn", "alto horn", "althorn"]),
    kind(64, By(-2), &["soprano saxophone", "soprano sax", "sopransaxophon", "saxo soprano", "ssx"]),
    kind(65, By(-9), &["saxophone", "saxophones", "sax", "saxophon", "saxo"]),
    kind(67, InTreble(-21), &[
        "baritone saxophone", "baritone sax", "bari sax", "bari", "baritonsaxophon", "saxophone baryton", "bsx",
    ]),
    kind(67, InTreble(-26), &["bass saxophone", "bass sax"]),
    kind(68, By(0), &["oboe", "oboes", "oboi", "oboen", "hautbois", "ob", "hb"]),
    kind(68, By(-3), &["oboe damore", "oboe d amore"]),
    kind(69, By(-7), &["english horn", "cor anglais", "corno inglese", "englischhorn", "englisch horn", "eng hn", "e h", "c a", "ci"]),
    kind(70, By(0), &["bassoon", "bassoons", "fagott", "fagotte", "fagotto", "fagotti", "basson", "bassons", "bsn", "bsns", "bn", "fg", "fag"]),
    kind(70, Octaves(-12), &["contrabassoon", "double bassoon", "kontrafagott", "contrafagotto", "controfagotto", "contrebasson", "cbsn", "kfg", "cfg"]),
    kind(71, In(10), &[
        "clarinet", "clarinets", "clarinetto", "clarinetti", "klarinette", "klarinetten", "clarinette", "clarinettes",
        "clarinete", "cl", "cls", "clar", "klar", "kl", "soprano clarinet",
    ]),
    kind(71, LowIn(10), &[
        "bass clarinet", "bass clarinets", "clarinetto basso", "bassklarinette", "clarinette basse", "b cl", "bcl",
        "bass cl", "bkl", "basskl",
    ]),
    kind(71, By(-9), &["alto clarinet", "altklarinette", "a cl alto", "alto cl"]),
    kind(71, By(-7), &["basset horn", "bassetthorn", "corno di bassetto"]),
    kind(71, InTreble(-26), &["contrabass clarinet", "contra bass clarinet", "cb cl"]),
    kind(71, InTreble(-21), &["contralto clarinet", "contra alto clarinet", "contra alto cl"]),
    kind(72, Octaves(12), &["piccolo", "piccolos", "picc", "kleine flote", "petite flute", "flauto piccolo", "ottavino", "pikkoloflote", "piccoloflote"]),
    kind(73, By(0), &["flute", "flutes", "flote", "floten", "flauto", "flauti", "flauta", "fl", "querflote"]),
    kind(73, By(-5), &["alto flute", "altflote", "flute en sol", "alto fl", "a fl", "flauto contralto"]),
    kind(73, Octaves(-12), &["bass flute", "bassflote", "b fl"]),
    kind(74, By(0), &["recorder", "recorders", "blockflote", "alto recorder", "treble recorder", "tenor recorder", "rec"]),
    kind(74, Octaves(12), &["soprano recorder", "descant recorder", "bass recorder", "sopranblockflote"]),
    kind(74, Octaves(24), &["sopranino recorder"]),
    kind(105, Octaves(-12), &["banjo", "bjo"]),
    kind(25, By(0), &["mandolin", "mandoline", "mandolino"]),
    kind(24, By(0), &["ukulele", "uke"]),
    kind(110, By(0), &["fiddle"]),
    kind(109, By(0), &["bagpipe", "bagpipes"]),
    kind(114, By(0), &["steel drums", "steelpan", "steel pan"]),
    kind(0, Drums, &[
        "drums", "drum", "drum set", "drum kit", "drumset", "snare drum", "bass drum", "percussion", "perc", "schlagzeug",
        "batterie", "batteria", "snare", "cymbals", "triangle", "tambourine", "schlagwerk", "dr",
    ]),
];

/// What a part is called, and for which instrument it is, if that is known.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub name: String,
    instrument: Option<Instrument>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Instrument {
    kind: usize,
    /// The key in its name, in semitones from C up.
    key: Option<i32>,
    /// It says that it is a high horn.
    is_high: bool,
}

/// How a part is played.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sound {
    /// In General MIDI, from 0.
    pub program: u8,
    pub is_drums: bool,
    /// How far it sounds from what is written.
    pub semitones: i32,
}

/// What the start of a part shows.
#[derive(Clone, Copy, Debug, Default)]
pub struct Opening {
    /// The sign of its clef, and the octaves that an 8 at it moves the notes.
    pub clef: Option<(char, i32)>,
    pub fifths: i32,
}

impl Label {
    pub fn of(name: String) -> Self {
        let instrument = recognize(&name).map(|(instrument, _)| instrument);
        Self { name, instrument }
    }

    pub fn is_known(&self) -> bool {
        self.instrument.is_some()
    }

    /// How much speaks against these two being one part.
    pub fn difference(&self, other: &Label) -> usize {
        let (Some(one), Some(two)) = (self.instrument, other.instrument) else {
            return 0;
        };
        let differs = |a: Option<i32>, b: Option<i32>| a.is_some() && b.is_some() && a != b;
        if one.kind != two.kind {
            return 3;
        }
        usize::from(differs(one.key, two.key)) + usize::from(differs(number_in(&self.name), number_in(&other.name)))
    }
}

/// Words in lower case without accents and signs.
fn words_in(text: &str) -> Vec<String> {
    let mut words = vec![String::new()];
    let mut last = ' ';
    for letter in text.chars() {
        // "ClarinetI", "Flute2"
        let is_start = (last.is_lowercase() && letter.is_uppercase())
            || (last.is_alphabetic() && letter.is_ascii_digit());
        if is_start || !(letter.is_alphanumeric() || letter == '♭') {
            words.push(String::new());
        }
        last = letter;
        let plain = match letter.to_lowercase().next().unwrap_or(letter) {
            '♭' => 'b',
            'á' | 'à' | 'â' | 'ä' | 'ã' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            other => other,
        };
        if plain == 'œ' {
            words.last_mut().unwrap().push_str("oe");
        } else if plain.is_alphanumeric() {
            words.last_mut().unwrap().push(plain);
        }
    }
    words.retain(|word| !word.is_empty());
    words
}

/// Finds the instrument in a name, and returns the words that say nothing about it too.
fn recognize(text: &str) -> Option<(Instrument, Vec<String>)> {
    let words = words_in(text);
    let mut best: Option<(usize, usize, Vec<usize>)> = None;
    for (number, kind) in KINDS.iter().enumerate() {
        for name in kind.names {
            let mut used: Vec<usize> = Vec::new();
            let mut misread = 0;
            let found = name.split(' ').all(|wanted| {
                let free = |i: &usize| !used.contains(i);
                let exact = (0..words.len()).filter(free).find(|&i| words[i] == wanted);
                let found = exact.or_else(|| {
                    misread += 1;
                    (0..words.len()).filter(free).find(|&i| is_nearly(&words[i], wanted))
                });
                used.extend(found);
                found.is_some()
            });
            // "B. Cl." is a bass clarinet, but "Cl. in B" isn't.
            let has_letter = name.split(' ').count() > 1 && name.split(' ').any(|w| w.len() == 1);
            let found = found && (!has_letter || used.windows(2).all(|pair| pair[1] == pair[0] + 1));
            // "Horn in B alto" is no "alto horn".
            let between = used.iter().min().zip(used.iter().max()).map_or(0..0, |(&a, &b)| a..b);
            let found = found && !between.into_iter().any(|i| !used.contains(&i) && ["in", "en"].contains(&words[i].as_str()));
            // The most letters win: "Bass Clarinet" is no "Clarinet".
            let score = match number {
                // These mostly say which horn or banjo it is.
                SOPRANO..=BASS => 1,
                _ => (2 * name.len()).saturating_sub(3 * misread),
            };
            if found && best.as_ref().is_none_or(|(most, ..)| score > *most) {
                best = Some((score, number, used));
            }
        }
    }
    let (_, kind, used) = best?;
    let others: Vec<String> =
        words.iter().enumerate().filter(|(i, _)| !used.contains(i)).map(|(_, word)| word.clone()).collect();
    let is_high = others.iter().any(|w| ["alto", "hoch", "aigu", "high"].contains(&w.as_str()));
    Some((Instrument { kind, key: key_in(&others), is_high }, others))
}

/// Whether a long word has at most one wrong, missing or additional letter.
fn is_nearly(word: &str, wanted: &str) -> bool {
    let (word, wanted): (Vec<char>, Vec<char>) = (word.chars().collect(), wanted.chars().collect());
    if wanted.len() < SHORTEST_MISREAD || word.len().abs_diff(wanted.len()) > 1 {
        return false;
    }
    let start = word.iter().zip(&wanted).take_while(|(a, b)| a == b).count();
    let end = word.iter().rev().zip(wanted.iter().rev()).take_while(|(a, b)| a == b).count();
    start + end + 1 >= word.len().max(wanted.len())
}

/// The key in the rest of a name, such as "in B♭", "F", "en Si bémol" or "in Es".
fn key_in(words: &[String]) -> Option<i32> {
    let word = |i: usize| words.get(i).map_or("", String::as_str);
    (0..words.len()).find_map(|i| {
        let follows = i > 0 && ["in", "en", "em"].contains(&word(i - 1));
        let key = match word(i) {
            "bb" | "bes" | "sib" | "bflat" => return Some(10),
            "eb" | "es" | "mib" | "eflat" => return Some(3),
            "ab" | "lab" | "aflat" => return Some(8),
            "db" | "des" | "reb" | "dflat" => return Some(1),
            "as" if follows => 8,
            "c" | "do" | "ut" => 0,
            "d" | "re" => 2,
            "e" | "mi" => 4,
            "f" | "fa" => 5,
            "g" | "sol" => 7,
            "a" | "la" => 9,
            // Nothing is written in B, so the flat was lost, or it is German.
            "b" => 10,
            "si" => 11,
            _ => return None,
        };
        let is_flat = ["flat", "b", "bemol", "bemolle"].contains(&word(i + 1));
        let is_alone = i == 0 || i + 1 == words.len();
        match key {
            _ if !follows && !is_alone && !is_flat => None,
            10 | 11 => Some(10),
            0 | 5 => Some(key),
            _ if is_flat => Some(key - 1),
            _ => Some(key),
        }
    })
}

/// The number of a player, from 1.
fn number_of(word: &str) -> Option<i32> {
    let roman = ["i", "ii", "iii", "iv", "v", "vi", "vii", "viii"];
    let spelled = ["first", "second", "third", "fourth"];
    let place = |list: &[&str]| list.iter().position(|w| *w == word).map(|i| i as i32 + 1);
    let digits = word.trim_end_matches(|c: char| c.is_ascii_lowercase());
    place(&roman).or_else(|| place(&spelled)).or_else(|| digits.parse().ok().filter(|n| (1..20).contains(n)))
}

fn number_in(name: &str) -> Option<i32> {
    words_in(name).iter().find_map(|word| number_of(word))
}

/// Whether a text only says which player it is. An "I" can look like other lines.
fn is_number(text: &str) -> bool {
    let is_digits = text.chars().filter(|c| c.is_ascii_digit()).count() <= 3;
    text.chars().any(char::is_alphanumeric) && is_digits && text.chars().all(|c| "IVl|1234567890., &+/-".contains(c))
}

/// Puts the flats into a name.
fn tidy(text: &str) -> String {
    let words = text.split_whitespace().map(|word| {
        let mut letters = word.chars();
        match (letters.next(), letters.next(), letters.next()) {
            (Some(key @ ('A' | 'B' | 'D' | 'E' | 'G')), Some('b'), next) if next.is_none_or(|c| !c.is_lowercase()) => {
                format!("{key}♭{}", &word[2..])
            }
            _ => word.to_string(),
        }
    });
    let mut text = words.collect::<Vec<_>>().join(" ");
    for key in ["A", "B", "D", "E", "G"] {
        // With a space before the flat
        if let Some(start) = text.strip_suffix(" b").filter(|start| start.ends_with(&format!(" {key}"))) {
            text = format!("{start}♭");
        }
        text = text.replace(&format!(" {key} b "), &format!(" {key}♭ "));
    }
    text.trim_matches(|c: char| !c.is_alphanumeric() && !"♭.()".contains(c)).to_string()
}

/// Gives the lines of a page the names beside them, and takes those out of the texts. On a page where
/// the music starts for a single part, also returns the name above it.
pub fn take_names(
    mut texts: Vec<TextLine>,
    staves: &[Staff],
    systems: &[Vec<Vec<usize>>],
    page: &mut [Vec<Line>],
    is_first: bool,
) -> (Vec<TextLine>, Option<Label>) {
    for (number, system) in systems.iter().enumerate() {
        let lines: Vec<Vec<&Staff>> =
            system.iter().map(|line| line.iter().map(|&i| &staves[i]).collect()).collect();
        let labels = names_beside(&mut texts, &lines, is_first && number == 0);
        for (line, label) in page[number].iter_mut().zip(labels) {
            line.label = label;
        }
    }
    let is_single = systems.iter().all(|system| system.len() == 1);
    let above = match systems.first() {
        Some(system) if is_first && is_single => name_above(&mut texts, &staves[system[0][0]]),
        _ => None,
    };
    (texts, above)
}

/// The names of the lines of a system. Those that are no known instrument only count if `any`.
fn names_beside(texts: &mut Vec<TextLine>, lines: &[Vec<&Staff>], any: bool) -> Vec<Option<Label>> {
    let all = || lines.iter().flatten();
    let left = all().map(|s| s.left).fold(f32::MAX, f32::min);
    let unit = all().map(|s| s.unit).sum::<f32>() / all().count().max(1) as f32;
    let middle = |staff: &Staff| staff.lines_at(staff.left)[2];
    let edges = |line: &[&Staff]| (middle(line[0]), middle(line[line.len() - 1]));
    // How far above or below the middle of a line, or of the staves of a piano.
    let distance = |y: f32, line: usize| {
        let (top, bottom) = edges(&lines[line]);
        (top - y).max(y - bottom).max(0.0) / unit
    };
    let nearest = |y: f32| {
        let distances = (0..lines.len()).map(|line| (line, distance(y, line)));
        distances.min_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0, f32::MAX))
    };

    let mut names: Vec<(usize, TextLine)> = Vec::new();
    let mut numbers: Vec<Vec<(usize, TextLine)>> = vec![Vec::new(); lines.len()];
    for (i, text) in texts.iter().enumerate() {
        let (line, far) = nearest(center_y(text));
        // On bad scans, the name and the clef can be taken for one text.
        let letters: Vec<(char, f32)> = text.letters.iter().copied().filter(|(_, x)| *x < left + unit).collect();
        let text = &TextLine { right: text.right.min(left + unit), letters, ..text.clone() };
        let content = text.text();
        let least = if recognize(&content).is_some() { LEAST_FOR_NAMES } else { LEAST_CERTAINTY };
        if text.certainty < least || text.left > left - unit || far > 2.0 * FARTHEST_NAME {
            continue;
        }
        if is_number(&content) {
            if far < FARTHEST_NUMBER {
                numbers[line].push((i, text.clone()));
            }
        } else if content.contains(char::is_alphabetic) {
            names.push((i, text.clone()));
        }
    }

    // Names can take several rows.
    names.sort_by(|a, b| center_y(&a.1).total_cmp(&center_y(&b.1)));
    let mut blocks: Vec<Vec<(usize, TextLine)>> = Vec::new();
    for (i, text) in names {
        let fits = |block: &&mut Vec<(usize, TextLine)>| {
            block.last().is_some_and(|(_, t)| center_y(&text) - center_y(t) < (1.1 * t.height.max(text.height)).max(FARTHEST_ROW * unit))
        };
        match blocks.last_mut().filter(fits) {
            Some(block) => block.push((i, text)),
            None => blocks.push(vec![(i, text)]),
        }
    }

    let mut found: Vec<Option<(Vec<usize>, String, bool)>> = vec![None; lines.len()];
    let mut between: Vec<(usize, Vec<usize>, String)> = Vec::new();
    for block in blocks {
        let (first, last) = (center_y(&block[0].1), center_y(&block[block.len() - 1].1));
        let y = (first + last) / 2.0;
        let used: Vec<usize> = block.iter().map(|(i, _)| *i).collect();
        let rows = rows_of(block.iter().map(|(_, text)| text).collect());
        let texts: Vec<String> = rows.iter().flat_map(|row| &row.texts).map(|text| text.text()).collect();
        let text = texts.join(" ");
        let (line, far) = nearest(y);
        if far < FARTHEST_NAME {
            if found[line].is_none() {
                found[line] = Some((used, text, false));
            }
        } else if let Some(above) = (1..lines.len()).find(|&l| edges(&lines[l - 1]).1 < y && y < edges(&lines[l]).0) {
            // One name for two staves, which often have numbers of their own.
            let gap = distance(y, above - 1) / (distance(y, above - 1) + distance(y, above));
            if (0.3..0.7).contains(&gap) {
                between.push((above - 1, used, text));
            }
        }
    }
    for (above, used, text) in between {
        if found[above].is_none() && found[above + 1].is_none() {
            found[above] = Some((used.clone(), text.clone(), true));
            found[above + 1] = Some((used, text, true));
        }
    }

    let mut taken: Vec<usize> = Vec::new();
    let labels = found.into_iter().zip(numbers).map(|(found, numbers)| {
        let (used, mut name, is_shared) = found?;
        for (i, number) in numbers {
            let is_digits = number.text().contains(|c: char| c.is_ascii_digit());
            let number = number.text();
            let number = if is_digits { number } else { number.replace(['l', '|'], "I") };
            name = format!("{name} {}", number.trim_matches(|c: char| !c.is_alphanumeric()));
            taken.push(i);
        }
        let label = singers(&name).unwrap_or_else(|| Label::of(tidy(&name)));
        let letters = label.name.chars().filter(|c| c.is_alphabetic()).count();
        if !label.is_known() && (!any || letters < 3 || is_shared) {
            return None;
        }
        taken.extend(used);
        Some(label)
    });
    let labels = labels.collect();
    let mut i = 0;
    texts.retain(|_| {
        i += 1;
        !taken.contains(&(i - 1))
    });
    labels
}

/// "S", "A", "T" and "B" beside the staves of a choir.
fn singers(name: &str) -> Option<Label> {
    let words = words_in(name);
    let full = |word: &String| match word.as_str() {
        "s" => Some("Soprano"),
        "a" => Some("Alto"),
        "t" => Some("Tenor"),
        "b" => Some("Bass"),
        _ => None,
    };
    let full: Vec<&str> = words.iter().map(full).collect::<Option<_>>()?;
    let kind = match full[..] {
        [] => return None,
        ["Soprano"] => SOPRANO,
        ["Alto"] => ALTO,
        ["Tenor"] => TENOR,
        ["Bass"] => BASS,
        _ => VOICE,
    };
    Some(Label { name: full.join(", "), instrument: Some(Instrument { kind, key: None, is_high: false }) })
}

/// The name at the top of the page of a single part. It must be nothing else, so that "Concerto for
/// Flute" stays a title.
fn name_above(texts: &mut Vec<TextLine>, first: &Staff) -> Option<Label> {
    let is_above = |t: &TextLine| t.certainty >= LEAST_CERTAINTY && center_y(t) < first.top() - 1.5 * first.unit;
    let says_more = |word: &String| {
        let known = ["in", "en", "part", "solo", "lead", "principal", "flat", "bemol", "bemolle", "and", "st", "nd", "rd"];
        let is_key = word.len() <= 3 && key_in(std::slice::from_ref(word)).is_some();
        known.contains(&word.as_str()) || is_key || number_of(word).is_some()
    };
    let is_name = |text: &str| {
        // Too short words can be anything.
        let is_written_out = words_in(text).iter().any(|w| w.len() >= 4);
        is_written_out && recognize(text).is_some_and(|(_, others)| others.iter().all(says_more))
    };
    let mut names: Vec<usize> = (0..texts.len()).filter(|&i| is_above(&texts[i]) && is_name(&texts[i].text())).collect();
    // Names right above the staff tell who plays there, such as a cue from the piano.
    let is_far = |i: &usize| center_y(&texts[*i]) < first.top() - FARTHEST_CUE * first.unit;
    if names.iter().any(is_far) {
        names.retain(is_far);
    }
    let kind = |i: usize| recognize(&texts[i].text()).map(|(instrument, _)| instrument.kind);
    let &name = names.first()?;
    if names.iter().any(|&i| kind(i) != kind(name)) {
        return None;
    }
    // "in B♭" can be on the next row.
    let it = &texts[name];
    let below = (0..texts.len()).find(|&i| {
        let t = &texts[i];
        let (down, words) = (center_y(t) - center_y(it), words_in(&t.text()));
        i != name
            && t.certainty >= LEAST_CERTAINTY
            && t.left < it.right
            && it.left < t.right
            && down > 0.0
            && down < 1.3 * it.height.max(t.height)
            && !words.is_empty()
            && words.iter().all(says_more)
    });
    let mut text = it.text();
    if let Some(below) = below {
        text = format!("{text} {}", texts[below].text());
    }
    let mut i = 0;
    texts.retain(|_| {
        i += 1;
        !names.contains(&(i - 1)) && below != Some(i - 1)
    });
    Some(Label::of(tidy(&text)))
}

/// What kind of instrument is meant by a name such as "Alto" among these others.
fn meant(kind: usize, others: &[usize], clef: Option<char>) -> usize {
    let has = |kinds: &[usize]| others.iter().any(|k| kinds.contains(k));
    let is_band = has(&[TRUMPET, TROMBONE, ALTO_SAX, TENOR_SAX]) && !has(&[SOPRANO, VOICE]);
    match kind {
        // In French
        ALTO if clef == Some('C') => VIOLA,
        ALTO if is_band => ALTO_SAX,
        TENOR if is_band => TENOR_SAX,
        BARITONE if is_band || others.len() == 1 => EUPHONIUM,
        BASS if is_band || !has(&[SOPRANO, ALTO, TENOR, BARITONE, VOICE]) => DOUBLE_BASS,
        other => other,
    }
}

/// How the parts of a score sound. `None` where the instrument isn't known.
pub fn sounds_of(parts: &[(Option<&Label>, Opening)]) -> Vec<Option<Sound>> {
    let known = |label: Option<&Label>| label.and_then(|l| l.instrument);
    let kinds: Vec<usize> = parts.iter().filter_map(|(label, _)| Some(known(*label)?.kind)).collect();
    let sounds: Vec<Option<Sound>> = parts
        .iter()
        .map(|(label, opening)| {
            let instrument = known(*label)?;
            let kind = &KINDS[meant(instrument.kind, &kinds, opening.clef.map(|(sign, _)| sign))];
            let semitones = semitones(kind, instrument, *opening);
            Some(Sound { program: kind.program, is_drums: kind.sounds == Drums, semitones })
        })
        .collect();

    // Some scores show all parts as they sound. Then those that would have another key have the
    // same one as the rest. Without sharps and flats it can't be told.
    let mut keys: Vec<i32> = Vec::new();
    for ((_, opening), sound) in parts.iter().zip(&sounds) {
        if sound.is_some_and(|s| s.semitones % 12 == 0 && !s.is_drums) {
            keys.push(opening.fifths);
        }
    }
    let count = |key: &i32| keys.iter().filter(|k| *k == key).count();
    let concert = keys.iter().copied().max_by_key(count).filter(|key| *key != 0);
    let as_it_sounds = |(sound, (_, opening)): (Option<Sound>, &(Option<&Label>, Opening))| {
        let sound = sound?;
        let is_concert = sound.semitones % 12 != 0 && concert == Some(opening.fifths);
        Some(Sound { semitones: if is_concert { 0 } else { sound.semitones }, ..sound })
    };
    sounds.into_iter().zip(parts).map(as_it_sounds).collect()
}

fn semitones(kind: &Kind, instrument: Instrument, opening: Opening) -> i32 {
    let (sign, octaves) = opening.clef.unwrap_or(('G', 0));
    let near = |key: i32| if key > 5 { key - 12 } else { key };
    // The clarinets in "E" are in E flat.
    let key = |usual: i32| match instrument.key {
        Some(4) if kind.program == 71 => 3,
        given => given.unwrap_or(usual),
    };
    match kind.sounds {
        By(semitones) => semitones,
        Octaves(semitones) if octaves == 0 => semitones,
        In(usual) => near(key(usual)),
        LowIn(usual) if sign == 'G' => near(key(usual)) - 12,
        LowIn(usual) => near(key(usual)),
        Horn(usual) => match key(usual) {
            10 if instrument.is_high => -2,
            10 => -14,
            key => key - 12,
        },
        InTreble(semitones) if sign == 'G' => semitones,
        Octaves(_) | InTreble(_) | Drums => 0,
    }
}

/// Numbers parts with the same name, which would otherwise be taken for one. Both hands of a piano
/// are one.
pub fn tell_apart(names: &mut [String], labels: &[Option<&Label>]) {
    let is_piano = |i: usize| labels[i].and_then(|l| l.instrument).is_some_and(|it| it.kind == PIANO);
    let before = names.to_vec();
    for (i, name) in names.iter_mut().enumerate() {
        let same = |j: &usize| before[*j] == before[i];
        if !is_piano(i) && (0..before.len()).filter(same).count() > 1 {
            *name = format!("{name} {}", (0..=i).filter(same).count());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TREBLE: Option<(char, i32)> = Some(('G', 0));

    fn sound(name: &str, clef: Option<(char, i32)>) -> Option<(u8, i32)> {
        let label = Label::of(tidy(name));
        let sound = sounds_of(&[(Some(&label), Opening { clef, fifths: 0 })])[0];
        sound.map(|s| (s.program, s.semitones))
    }

    #[test]
    fn instruments_are_known_by_name_and_key() {
        #[rustfmt::skip]
        let cases = [
            ("Trumpet in Bb", 56, -2), ("Trumpet Bb", 56, -2), ("B♭ Trumpet 1", 56, -2), ("Trumpet in B flat", 56, -2),
            ("Trumpet", 56, -2), ("Trumpet in C", 56, 0), ("Trompete in Es", 56, 3), ("Trumpel in D", 56, 2),
            ("2 Trombe in Fa", 56, 5), ("Bb Tpt. 2", 56, -2),
            ("Clarinet in A", 71, -3), ("Eb Clarinet", 71, 3), ("Clarinette en Si bémol", 71, -2), ("Bb Cl. 1", 71, -2),
            ("A Cl.", 71, -3), ("Klarinette in B", 71, -2), ("Bass Clarinet in Bb", 71, -14), ("B. Cl.", 71, -14), ("Cl. in B", 71, -2), ("2 Clarinets in B b", 71, -2),
            ("Horn in F", 60, -7), ("F Hn.", 60, -7), ("Hörner in Es", 60, -9), ("Corni in D", 60, -10),
            ("Horn 1 in B alto", 60, -2), ("English Horn", 69, -7), ("Cor anglais", 69, -7),
            ("Alto Saxophone", 65, -9), ("Eb Alto Sax 2", 65, -9), ("Tenor Sax", 66, -14), ("Baritone Saxophone", 67, -21),
            ("Flute", 73, 0), ("Flöte", 73, 0), ("Alto Flute", 73, -5), ("Piccolo", 72, 12), ("Violin II", 40, 0),
            ("Trombone", 57, -14), ("Guitar", 24, -12), ("Alto", CHOIR, 0),
        ];
        for (name, program, semitones) in cases {
            assert_eq!(sound(name, TREBLE), Some((program, semitones)), "{name}");
        }
        for name in ["Pamina", "Allegro", "A", "Solo"] {
            assert_eq!(sound(name, TREBLE), None, "{name}");
        }
    }

    #[test]
    fn the_clef_matters() {
        assert_eq!(sound("Trombone", Some(('F', 0))), Some((57, 0)));
        assert_eq!(sound("Bass Clarinet", Some(('F', 0))), Some((71, -2)));
        assert_eq!(sound("Guitar", Some(('G', -1))), Some((24, 0)), "the 8 at the clef says it already");
        assert_eq!(sound("Alto", Some(('C', 0))), Some((41, 0)), "a viola in French");
    }

    /// Names and keys of the parts of a score, and how far each sounds from what is written.
    fn semitones_in(parts: &[(&str, i32)]) -> Vec<i32> {
        let labels: Vec<Label> = parts.iter().map(|(name, _)| Label::of(tidy(name))).collect();
        let openings = parts.iter().map(|&(_, fifths)| Opening { clef: TREBLE, fifths });
        let parts: Vec<_> = labels.iter().map(Some).zip(openings).collect();
        sounds_of(&parts).into_iter().map(|s| s.unwrap().semitones).collect()
    }

    #[test]
    fn scores_can_show_what_sounds() {
        assert_eq!(semitones_in(&[("Flute", 3), ("Clarinet in Bb", 5), ("Violin", 3)]), [0, -2, 0]);
        assert_eq!(semitones_in(&[("Flute", 3), ("Clarinet in Bb", 3), ("Violin", 3)]), [0, 0, 0]);
        // Horns were written without a key.
        assert_eq!(semitones_in(&[("Flute", 3), ("Horn in F", 0)]), [0, -7]);
        assert_eq!(semitones_in(&[("Flute", 0), ("Clarinet in Bb", 0)]), [0, -2]);
    }

    #[test]
    fn short_names_mean_what_fits_the_others() {
        assert_eq!(semitones_in(&[("Trumpet", 0), ("Alto 1", 0), ("Tenor", 0), ("Bass", 0)]), [-2, -9, -14, -12]);
        assert_eq!(semitones_in(&[("Soprano", 0), ("Alto", 0), ("Tenor", 0), ("Bass", 0)]), [0; 4]);
    }

    fn line(text: &str, left: f32, middle: f32) -> TextLine {
        let letters: Vec<(char, f32)> = text.chars().enumerate().map(|(i, c)| (c, left + 10.0 * i as f32)).collect();
        let right = left + 10.0 * letters.len() as f32;
        TextLine { letters, left, right, middle, slope: 0.0, height: 30.0, certainty: 1.0 }
    }

    /// A staff with its lines 10 apart.
    fn staff(top: f32) -> Staff {
        let lines = std::array::from_fn(|i| top + 10.0 * i as f32);
        Staff { left: 300.0, columns: vec![lines; 1000 / crate::staves::COLUMN + 1], unit: 10.0 }
    }

    fn names(texts: Vec<TextLine>, tops: &[f32]) -> (Vec<Option<String>>, usize, Option<String>) {
        let staves: Vec<Staff> = tops.iter().map(|&top| staff(top)).collect();
        let empty = || Line { is_grand_staff: false, symbols: Vec::new(), label: None };
        let mut page = vec![tops.iter().map(|_| empty()).collect::<Vec<_>>()];
        let systems = [(0..tops.len()).map(|i| vec![i]).collect::<Vec<_>>()];
        let (left, above) = take_names(texts, &staves, &systems, &mut page, true);
        let names = page[0].iter().map(|line| line.label.as_ref().map(|l| l.name.clone())).collect();
        (names, left.len(), above.map(|l| l.name))
    }

    #[test]
    fn names_beside_the_staves_go_to_them() {
        let texts = vec![
            line("Clarinet", 100.0, 305.0),
            line("in Bb", 110.0, 335.0),
            line("Violin", 100.0, 470.0),
            line("l", 200.0, 420.0),
            line("II", 200.0, 520.0),
            line("Pamina", 100.0, 620.0),
            line("12", 270.0, 360.0),
            line("dolce", 400.0, 320.0),
        ];
        let (names, left, _) = names(texts, &[300.0, 400.0, 500.0, 600.0]);
        let names: Vec<&str> = names.iter().map(|n| n.as_deref().unwrap_or("")).collect();
        assert_eq!(names, ["Clarinet in B♭", "Violin I", "Violin II", "Pamina"]);
        assert_eq!(left, 2, "the number of the bar and the words in the music");
    }

    #[test]
    fn a_single_part_is_named_at_the_top() {
        let above = |texts: &[&str]| {
            let texts = texts.iter().enumerate().map(|(i, t)| line(t, 300.0 * (i + 1) as f32, 100.0)).collect();
            names(texts, &[300.0]).2
        };
        assert_eq!(above(&["Trumpet in Bb", "Evening Song"]).as_deref(), Some("Trumpet in B♭"));
        assert_eq!(above(&["2nd Violin", "Evening Song"]).as_deref(), Some("2nd Violin"));
        assert_eq!(above(&["Trumpet Voluntary", "Concerto for Flute"]), None);
        assert_eq!(above(&["Flute", "Oboe"]), None, "either one");
        let rows = vec![line("Clarinet", 300.0, 100.0), line("in A", 300.0, 130.0)];
        assert_eq!(names(rows, &[300.0]), (vec![None], 0, Some("Clarinet in A".to_string())));
    }

    #[test]
    fn parts_with_the_same_name_get_numbers() {
        let labels = ["Violin", "Violin", "Piano", "Piano"].map(|n| Label::of(n.to_string()));
        let mut names = labels.each_ref().map(|l| l.name.clone());
        tell_apart(&mut names, &labels.each_ref().map(Some));
        assert_eq!(names, ["Violin 1", "Violin 2", "Piano", "Piano"]);
    }
}
