//! NoteWorthy Composer export, as the text format `.nwctxt` in version 2.75, which is always UTF-8.
//!
//! Beams, stems and triplet brackets are worked out by the app's own layout rules and written
//! down, because NoteWorthy stores them with each note instead of deriving them.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::beaming::{beamed_items, stem_directions};
use crate::endings::{ending_groups, endings_to_follow, EndingPasses};
use crate::fermatas::{extra_sixteenths, fermata_on};
use crate::hairpins::{hairpins, takes_no_place, HairpinKind};
use crate::jumps::{marks_missing, FlowMark};
use crate::line_breaks;
use crate::lyrics::{continues, Lyric};
use crate::mixer::{plays_drums, DRUM_CHANNEL};
use crate::model::{
    Accidental, BarlineType, ClefType, Duration, DurationBase, MidiPatch,
    NoteEvent, Score, Staff, StaffItem, StaffJoin,
};
use crate::playback::{duration_ticks, length, DYNAMIC_VELOCITIES};
use crate::voices::{placements, shares_staff, Placement};

use super::FLOW_STYLES;

const HEADER: &str = "!NoteWorthyComposer(2.75)";
const FOOTER: &str = "!NoteWorthyComposer-End";
/// Heights of marks relative to the center line: above the staff, and below it.
const TEMPO_POS: i32 = 10;
const FLOW_POS: i32 = 8;
const FERMATA_POS: i32 = 8;
const DYNAMIC_POS: i32 = -8;
const TEXT_POS: i32 = -11;
/// Least room above and below the center line, NoteWorthy's own default.
const BOUNDARY: i32 = 12;
const ROOM_PER_VERSE: i32 = 4;

#[derive(Debug, Clone, PartialEq)]
pub struct NwcExport {
    pub text: String,
    /// Short phrases for what will be different in NoteWorthy.
    pub differences: Vec<String>,
}

pub fn export_nwctxt(score: &Score) -> NwcExport {
    let mut out = Writer::default();
    out.line(HEADER);
    let info = &score.metadata;
    let mut copyright = info.copyright.lines();
    let first = copyright.next().unwrap_or("");
    let rest = copyright.collect::<Vec<_>>().join(" ");
    out.line(&format!(
        "|SongInfo|Title:{}|Author:{}|Lyricist:{}|Copyright1:{}|Copyright2:{}|Comments:{}",
        quote(&info.title),
        quote(&info.composer),
        quote(&info.lyricist),
        quote(first),
        quote(&rest),
        quote(&info.comments),
    ));

    let channels = channels(&score.staves);
    let placements = placements(&score.staves);
    let mut longer_repeats = 0;
    for (index, endings) in endings_to_follow(&score.staves).iter().enumerate() {
        let staff = &score.staves[index];
        let with_next = match score.staves.get(index + 1).map(|next| next.joined) {
            _ if shares_staff(&score.staves, index + 1) => "|WithNextStaff:Layer",
            Some(StaffJoin::Brace) => "|WithNextStaff:Brace,ConnectBars",
            Some(StaffJoin::Bracket) => "|WithNextStaff:Bracket,ConnectBars",
            Some(StaffJoin::Choir) => "|WithNextStaff:Bracket",
            Some(StaffJoin::Apart) | None => "",
        };
        out.staff_header(staff, channels[index], with_next);
        out.items(score, index, endings, &placements[index]);
        longer_repeats = longer_repeats.max(repeats_from_further_back(&staff.items));
    }
    out.line(FOOTER);

    let mut differences = Vec::new();
    if longer_repeats > 0 {
        differences.push(format!(
            "repeats without an opening sign, which NoteWorthy plays from further back \
             ({longer_repeats})"
        ));
    }
    if out.merged_marks > 0 {
        differences.push(format!(
            "chords whose notes carry three or more different sets of marks, now fewer ({})",
            out.merged_marks
        ));
    }
    NwcExport { text: out.text, differences }
}

/// NoteWorthy sends each staff's instrument to its saved channel, so staves that share one but
/// sound different need another. Returns channels counted from 1.
fn channels(staves: &[Staff]) -> Vec<u8> {
    let sound = |p: &MidiPatch| (p.bank, p.program, p.volume, p.pan);
    let saved: HashSet<u8> = staves.iter().map(|s| s.instrument.channel).collect();
    let mut users: HashMap<u8, (u16, u8, u8, u8)> = HashMap::new();
    staves
        .iter()
        .map(|staff| {
            let patch = &staff.instrument;
            let wanted = patch.channel.min(15);
            let taken = |channel| users.get(&channel).is_some_and(|other| *other != sound(patch));
            let channel = if plays_drums(patch) || !taken(wanted) {
                wanted
            } else {
                let melodic = || (0..16).filter(|c| *c != DRUM_CHANNEL);
                melodic()
                    .find(|c| !users.contains_key(c) && !saved.contains(c))
                    .or_else(|| melodic().find(|c| !users.contains_key(c)))
                    .unwrap_or(wanted)
            };
            users.entry(channel).or_insert(sound(patch));
            channel + 1
        })
        .collect()
}

/// Repeats that go back to a repeat sign, where NoteWorthy goes on to the last opening sign,
/// section close or the beginning.
fn repeats_from_further_back(items: &[StaffItem]) -> usize {
    let mut after_repeat = false;
    let mut count = 0;
    for item in items {
        match item {
            StaffItem::Barline(BarlineType::RepeatEnd) => {
                count += usize::from(after_repeat);
                after_repeat = true;
            }
            StaffItem::Barline(BarlineType::RepeatStart | BarlineType::Final) => {
                after_repeat = false;
            }
            _ => {}
        }
    }
    count
}

#[derive(Default)]
struct Writer {
    text: String,
    /// Chords with more different marks on their notes than there is room for.
    merged_marks: usize,
}

/// Everything about one note, chord or rest that depends on the items around it.
#[derive(Debug, Clone, Default)]
struct Context {
    triplet: Option<&'static str>,
    beam: Option<&'static str>,
    stem: Option<&'static str>,
    /// The same, also where it is left to the pitch.
    drawn_stem: Option<&'static str>,
    hairpin: Option<&'static str>,
    lyric: Option<&'static str>,
    /// How far a rest makes way for another voice.
    rest_steps: i32,
    hidden: bool,
    /// Printing starts a new line after this barline.
    starts_line: bool,
}

impl Writer {
    fn line(&mut self, line: &str) {
        self.text.push_str(line);
        self.text.push_str("\r\n");
    }

    /// `with_next` says how the staff is drawn together with the next one.
    fn staff_header(&mut self, staff: &Staff, channel: u8, with_next: &str) {
        let name = quote(if staff.name.trim().is_empty() { "Staff" } else { &staff.name });
        self.line(&format!("|AddStaff|Name:{name}|Label:{name}|Group:\"Standard\""));

        let notes = || staff.items.iter().flat_map(|i| i.notes()).map(|n| n.pos);
        let verses = verse_count(&staff.items) as i32;
        let above = BOUNDARY.max(notes().max().unwrap_or(0) + 6);
        let below = BOUNDARY.max(6 - notes().min().unwrap_or(0)) + verses * ROOM_PER_VERSE;
        let ending_bar = match closing_barline(&staff.items) {
            Some(BarlineType::Single) => "Single",
            Some(BarlineType::Double) => "Double",
            Some(BarlineType::RepeatEnd) => "Master Repeat Close",
            Some(BarlineType::Final) => "Section Close",
            Some(BarlineType::RepeatStart) | None => "Open (hidden)",
        };
        self.line(&format!(
            "|StaffProperties|EndingBar:{ending_bar}|Visible:Y|BoundaryTop:{above}\
             |BoundaryBottom:{below}|Lines:5{with_next}|Color:Default",
        ));
        let patch = &staff.instrument;
        self.line(&format!(
            "|StaffProperties|Muted:N|Volume:{}|StereoPan:{}|Device:0|Channel:{channel}",
            patch.volume.min(127),
            patch.pan.min(127),
        ));
        let bank = match patch.bank {
            0 => String::new(),
            bank => format!("|Bank:{},{}", bank >> 7 & 127, bank & 127),
        };
        // The app's own levels, so that dynamics are as loud there as here.
        let velocities = DYNAMIC_VELOCITIES.map(|(_, v)| v.to_string()).join(",");
        self.line(&format!(
            "|StaffInstrument|Patch:{}{bank}|Trans:{}|DynVel:{velocities}",
            patch.program.min(127),
            staff.transposition,
        ));
        self.lyrics(&staff.items);
    }

    fn lyrics(&mut self, items: &[StaffItem]) {
        let verses = verse_count(items);
        if verses == 0 {
            return;
        }
        let spaces = items.iter().flat_map(|i| i.lyrics()).any(|l| l.text.contains(' '));
        let underscores = items.iter().flat_map(|i| i.lyrics()).any(|l| l.text.contains('_'));
        let as_space = if underscores && !spaces { "|UnderscoreAsSpace:N" } else { "" };
        self.line(&format!("|Lyrics|Placement:Bottom|Align:Standard Rules|Offset:0{as_space}"));
        for verse in 0..verses {
            let text = verse_text(items, verse as u8);
            self.line(&format!("|Lyric{}|Text:{}", verse + 1, quote(&text)));
        }
    }

    fn items(
        &mut self,
        score: &Score,
        index: usize,
        endings: &BTreeMap<usize, EndingPasses>,
        placements: &[Placement],
    ) {
        let staff = &score.staves[index];
        let contexts = contexts(staff, placements);
        let groups = ending_groups(&staff.items, endings);
        let mut all_items = score.staves.iter().flat_map(|s| &s.items);
        let jumps = all_items.any(|i| matches!(i, StaffItem::Flow(mark) if mark.is_jump()));
        // Like endings, these are needed on every staff.
        let missing = marks_missing(&staff.items, std::slice::from_ref(staff), &score.staves);
        // Only one staff at a time may say how long a fermata is.
        let above = score.staves[..index].iter().flat_map(|s| fermata_ends(&s.items));
        let timed_above: HashSet<u64> = above.map(|(_, end)| end).collect();
        let pauses: HashMap<usize, u64> = fermata_ends(&staff.items)
            .into_iter()
            .map(|(i, end)| {
                let sixteenths = extra_sixteenths(length(&staff.items[i]));
                (i, if timed_above.contains(&end) { 0 } else { sixteenths })
            })
            .collect();
        let split_rests = lone_whole_rests(&staff.items);
        // The closing barline is a property of the staff.
        let end = match closing_barline(&staff.items) {
            Some(BarlineType::RepeatStart) | None => staff.items.len(),
            Some(_) => staff.items.len() - 1,
        };
        let opening = (index == 0 && !score.staves.iter().any(has_opening_tempo))
            .then(|| staff.items.iter().take_while(|item| is_signature(item)).count());

        for i in 0..=end {
            if opening == Some(i) {
                self.tempo(score.tempo_map.base_bpm);
            }
            // Borrowed endings are written too: NoteWorthy needs them on every staff.
            if let Some(&passes) = endings.get(&i) {
                // After a jump NoteWorthy only plays endings marked for it
                let group = groups.get(&i).filter(|g| jumps && !g.marked);
                let last = group.is_some_and(|g| passes.includes(g.last));
                self.ending(EndingPasses { after_jump: passes.after_jump || last, ..passes });
            }
            for (_, mark) in missing.iter().filter(|(at, _)| *at == i) {
                self.flow(*mark);
            }
            for change in &score.tempo_map.changes {
                if i < end && (change.staff_index, change.item_index) == (index, i) {
                    self.tempo(change.bpm);
                }
            }
            let Some(item) = staff.items[..end].get(i) else {
                break;
            };
            if split_rests.contains(&i) {
                let half = Duration { base: DurationBase::Half, ..Default::default() };
                self.item(&StaffItem::Rest(half), &contexts[i]);
            }
            if let Some(&sixteenths) = pauses.get(&i) {
                self.fermata(sixteenths);
            }
            match item {
                StaffItem::Rest(_) | StaffItem::Space(_) if split_rests.contains(&i) => {
                    let half = Duration { base: DurationBase::Half, ..Default::default() };
                    self.item(&StaffItem::Rest(half), &contexts[i]);
                }
                _ => self.item(item, &contexts[i]),
            }
        }
    }

    fn tempo(&mut self, bpm: u16) {
        self.line(&format!("|Tempo|Tempo:{bpm}|Pos:{TEMPO_POS}"));
    }

    fn flow(&mut self, mark: FlowMark) {
        if let Some((style, _)) = FLOW_STYLES.iter().find(|(_, m)| *m == mark) {
            self.line(&format!("|Flow|Style:{style}|Pos:{FLOW_POS}"));
        }
    }

    fn fermata(&mut self, sixteenths: u64) {
        self.line(&format!("|TempoVariance|Style:Fermata|Pause:{sixteenths}|Pos:{FERMATA_POS}"));
    }

    fn ending(&mut self, passes: EndingPasses) {
        let mut names = passes.list().replace(' ', "");
        if passes.after_jump {
            names.push_str(if names.is_empty() { "D" } else { ",D" });
        }
        if !names.is_empty() {
            self.line(&format!("|Ending|Endings:{names}"));
        }
    }

    fn item(&mut self, item: &StaffItem, context: &Context) {
        match item {
            StaffItem::Clef(clef) => {
                let name = match clef {
                    ClefType::Treble => "Treble",
                    ClefType::Bass => "Bass",
                    ClefType::Alto => "Alto",
                    ClefType::Tenor => "Tenor",
                    ClefType::Percussion => "Percussion",
                };
                self.line(&format!("|Clef|Type:{name}"));
            }
            StaffItem::KeySignature(fifths) => self.key(*fifths),
            StaffItem::TimeSignature { numerator, denominator } => {
                self.line(&format!("|TimeSig|Signature:{numerator}/{denominator}"));
            }
            StaffItem::Barline(kind) => {
                let style = match kind {
                    BarlineType::Single => "",
                    BarlineType::Double => "|Style:Double",
                    BarlineType::RepeatStart => "|Style:MasterRepeatOpen",
                    BarlineType::RepeatEnd => "|Style:MasterRepeatClose",
                    BarlineType::Final => "|Style:SectionClose",
                };
                let line_break = if context.starts_line { "|SysBreak:Y" } else { "" };
                self.line(&format!("|Bar{style}{line_break}"));
            }
            StaffItem::Note(_) | StaffItem::Chord(_) => self.notes(item.notes(), context),
            StaffItem::Rest(duration) | StaffItem::Space(duration) => {
                let dur = duration_text(*duration, context);
                let mut options: Vec<String> = context.hairpin.iter().map(|h| h.to_string()).collect();
                if context.rest_steps != 0 {
                    options.push(format!("VertOffset={}", context.rest_steps));
                }
                let options = match options.is_empty() {
                    true => String::new(),
                    false => format!("|Opts:{}", options.join(",")),
                };
                let hidden = if context.hidden { "|Visibility:Never" } else { "" };
                self.line(&format!("|Rest|Dur:{dur}{options}{hidden}"));
            }
            StaffItem::Dynamic(marking) => {
                // Hairpins are a flag on each note under them
                if let Some(i) = DYNAMIC_VELOCITIES.iter().position(|(m, _)| m == marking) {
                    const STYLES: [&str; 8] = ["ppp", "pp", "p", "mp", "mf", "f", "ff", "fff"];
                    self.line(&format!("|Dynamic|Style:{}|Pos:{DYNAMIC_POS}", STYLES[i]));
                }
            }
            StaffItem::Tempo(bpm) => self.tempo(*bpm),
            StaffItem::Text(text) => match FlowMark::from_words(text).filter(|m| m.label() == text) {
                // Earlier imports kept them as plain text
                Some(mark) => self.flow(mark),
                None if text.trim().is_empty() => {}
                None => self.line(&format!(
                    "|Text|Text:{}|Font:StaffItalic|Pos:{TEXT_POS}",
                    quote(text)
                )),
            },
            StaffItem::Ending(_) => {} // written from the endings the staff follows
            StaffItem::Fermata => {}   // written before its note
            StaffItem::LineBreak => {} // written with its barline
            StaffItem::Flow(mark) => self.flow(*mark),
        }
    }

    fn key(&mut self, fifths: i8) {
        const SHARPS: [&str; 7] = ["F#", "C#", "G#", "D#", "A#", "E#", "B#"];
        const FLATS: [&str; 7] = ["Bb", "Eb", "Ab", "Db", "Gb", "Cb", "Fb"];
        /// Letters of the major keys from 7 flats to 7 sharps.
        const TONICS: [&str; 15] =
            ["C", "G", "D", "A", "E", "B", "F", "C", "G", "D", "A", "E", "B", "F", "C"];
        let fifths = fifths.clamp(-7, 7);
        let count = usize::from(fifths.unsigned_abs());
        let signature = match fifths {
            0 => "C".to_string(),
            1.. => SHARPS[..count].join(","),
            _ => FLATS[..count].join(","),
        };
        let tonic = TONICS[(fifths + 7) as usize];
        self.line(&format!("|Key|Signature:{signature}|Tonic:{tonic}"));
    }

    fn notes(&mut self, notes: &[NoteEvent], context: &Context) {
        let Some(first) = notes.first() else {
            return;
        };
        // A chord shares one stem, so its first notehead sets the length.
        let dur = duration_text(first.duration, context);
        let dur = if first.grace { format!("{dur},Grace") } else { dur };
        let text = |(marks, heads): &(Marks, Vec<&NoteEvent>)| {
            let names = ["Slur", "Staccato", "Accent", "Tenuto"];
            let set = names.iter().zip(marks).filter(|(_, set)| **set);
            let marks: String = set.map(|(name, _)| format!(",{name}")).collect();
            let heads: Vec<String> = heads.iter().map(|n| head_text(n)).collect();
            (format!("{dur}{marks}"), heads.join(","))
        };

        let (mut groups, exact) = mark_groups(notes);
        self.merged_marks += usize::from(!exact);
        if let [lower, upper] = &groups[..] {
            // The second part has its stem the other way, so the first one is on the stem's side.
            let stem = context.stem.or(context.drawn_stem).unwrap_or("Stem=Up");
            let (first, second) = if stem == "Stem=Up" { (upper, lower) } else { (lower, upper) };
            let ((dur, pos), (dur2, pos2)) = (text(first), text(second));
            let options = options(&Context { stem: Some(stem), ..context.clone() });
            self.line(&format!("|Chord|Dur:{dur}|Pos:{pos}{options}|Dur2:{dur2}|Pos2:{pos2}"));
        } else if let Some(group) = groups.pop() {
            let kind = if notes.len() == 1 { "Note" } else { "Chord" };
            let (dur, pos) = text(&group);
            self.line(&format!("|{kind}|Dur:{dur}|Pos:{pos}{}", options(context)));
        }
    }
}

/// Slur, staccato, accent and tenuto.
type Marks = [bool; 4];

/// The notes of a chord by the marks they carry, the group with the lowest note first. A chord
/// has room for two sets of marks; with more, notes share marks and the result isn't exact.
fn mark_groups(notes: &[NoteEvent]) -> (Vec<(Marks, Vec<&NoteEvent>)>, bool) {
    let marks = |n: &NoteEvent| {
        let a = n.articulations;
        [n.slur, a.staccato, a.accent, a.tenuto]
    };
    let mut heads: Vec<&NoteEvent> = notes.iter().collect();
    heads.sort_by_key(|n| n.pos);
    let mut groups: Vec<(Marks, Vec<&NoteEvent>)> = Vec::new();
    for &head in &heads {
        match groups.iter_mut().find(|(m, _)| *m == marks(head)) {
            Some((_, group)) => group.push(head),
            None => groups.push((marks(head), vec![head])),
        }
    }
    if groups.len() <= 2 {
        return (groups, true);
    }
    // Slurs matter most: they also decide how long a note sounds and which notes get syllables.
    let mut merged: Vec<(Marks, Vec<&NoteEvent>)> = Vec::new();
    for head in heads {
        match merged.iter_mut().find(|(m, _)| m[0] == head.slur) {
            Some((all, group)) => {
                all.iter_mut().zip(marks(head)).for_each(|(a, b)| *a |= b);
                group.push(head);
            }
            None => merged.push((marks(head), vec![head])),
        }
    }
    (merged, false)
}

fn head_text(note: &NoteEvent) -> String {
    let accidental = match note.accidental {
        Some(Accidental::DoubleFlat) => "v",
        Some(Accidental::Flat) => "b",
        Some(Accidental::Natural) => "n",
        Some(Accidental::Sharp) => "#",
        Some(Accidental::DoubleSharp) => "x",
        None => "",
    };
    format!("{accidental}{}{}", note.pos, if note.tie { "^" } else { "" })
}

fn duration_text(duration: Duration, context: &Context) -> String {
    let base = match duration.base {
        DurationBase::Whole => "Whole",
        DurationBase::Half => "Half",
        DurationBase::Quarter => "4th",
        DurationBase::Eighth => "8th",
        DurationBase::Sixteenth => "16th",
        DurationBase::ThirtySecond => "32nd",
        DurationBase::SixtyFourth => "64th",
    };
    let dots = match duration.dots {
        0 => "",
        1 => ",Dotted",
        _ => ",DblDotted",
    };
    let triplet = context.triplet.map(|t| format!(",{t}")).unwrap_or_default();
    format!("{base}{dots}{triplet}")
}

fn options(context: &Context) -> String {
    let options = [context.stem, context.beam, context.hairpin, context.lyric];
    let options: Vec<&str> = options.into_iter().flatten().collect();
    match options.is_empty() {
        true => String::new(),
        false => format!("|Opts:{}", options.join(",")),
    }
}

fn contexts(staff: &Staff, placements: &[Placement]) -> Vec<Context> {
    let items = &staff.items;
    let mut out = vec![Context::default(); items.len()];

    let name = |up: bool| if up { "Stem=Up" } else { "Stem=Down" };
    for (context, up) in out.iter_mut().zip(stem_directions(staff, placements)) {
        context.drawn_stem = up.map(name);
    }
    for group in beamed_items(staff) {
        for (n, &i) in group.iter().enumerate() {
            out[i].beam = Some(match n {
                0 => "Beam=First",
                _ if n + 1 == group.len() => "Beam=End",
                _ => "Beam",
            });
            out[i].stem = out[i].drawn_stem;
        }
    }

    for (context, placement) in out.iter_mut().zip(placements) {
        if let (None, Some(up)) = (context.stem, placement.stem_up) {
            context.stem = Some(name(up));
        }
        context.rest_steps = placement.rest_steps;
        context.hidden = placement.filler;
    }

    mark_triplets(items, &mut out);

    for hairpin in hairpins(items) {
        for i in hairpin.items.clone() {
            out[i].hairpin = Some(match hairpin.kind {
                HairpinKind::Crescendo => "Crescendo",
                HairpinKind::Diminuendo => "Diminuendo",
            });
        }
    }

    for (_, barline) in line_breaks::places(std::slice::from_ref(staff)) {
        out[barline].starts_line = true;
    }

    mark_lyrics(items, &mut out);
    out
}

/// Brackets close once their notes add up to three of the shortest one, as in MusicXML files.
fn mark_triplets(items: &[StaffItem], out: &mut [Context]) {
    let mut group: Option<(Vec<usize>, u64, u64)> = None; // items, total, shortest
    for (i, item) in items.iter().enumerate() {
        let duration = match item {
            StaffItem::Rest(duration) | StaffItem::Space(duration) => *duration,
            _ => match item.notes().first() {
                Some(note) => note.duration,
                None => continue,
            },
        };
        if !duration.triplet {
            // Grace notes can stand between the notes of a triplet
            if !item.is_grace() {
                group = None;
            }
            continue;
        }
        if item.is_grace() {
            out[i].triplet = Some("Triplet");
            continue;
        }
        let length = duration_ticks(duration);
        let (mut members, total, shortest) = group.take().unwrap_or((Vec::new(), 0, length));
        members.push(i);
        let (total, shortest) = (total + length, shortest.min(length));
        out[i].triplet = Some(if members.len() == 1 { "Triplet=First" } else { "Triplet" });
        if members.len() > 1 && total % (3 * shortest) == 0 {
            out[i].triplet = Some("Triplet=End");
        } else {
            group = Some((members, total, shortest));
        }
    }
}

/// NoteWorthy gives the next syllable to the next note that starts one by its rules. Notes that
/// differ from that say so.
fn mark_lyrics(items: &[StaffItem], out: &mut [Context]) {
    let Some(last) = items.iter().rposition(|i| !i.lyrics().is_empty()) else {
        return;
    };
    for i in 0..=last {
        if items[i].notes().is_empty() {
            continue;
        }
        let sung = !items[i].lyrics().is_empty();
        if sung != starts_syllable(items, i) {
            out[i].lyric = Some(if sung { "Lyric=Always" } else { "Lyric=Never" });
        }
    }
}

fn starts_syllable(items: &[StaffItem], index: usize) -> bool {
    let timed = |i: &&StaffItem| matches!(i, StaffItem::Rest(_) | StaffItem::Space(_)) || !i.notes().is_empty();
    let previous = items[..index].iter().rev().filter(timed).find(|i| !i.is_grace());
    !items[index].is_grace() && !previous.is_some_and(|p| continues(p, &items[index]))
}

fn verse_count(items: &[StaffItem]) -> usize {
    let verses = items.iter().flat_map(|i| i.lyrics()).map(|l| usize::from(l.verse) + 1);
    verses.max().unwrap_or(0)
}

/// The syllables of a verse, with `-` for notes that only have one in other verses.
fn verse_text(items: &[StaffItem], verse: u8) -> String {
    let of_verse = |item: &StaffItem| item.lyrics().iter().find(|l| l.verse == verse).cloned();
    let mut syllables: Vec<Option<Lyric>> =
        items.iter().filter(|i| !i.lyrics().is_empty()).map(of_verse).collect();
    while syllables.last().is_some_and(|s| s.is_none()) {
        syllables.pop();
    }
    let mut text = String::new();
    let mut joined = true;
    for syllable in syllables {
        let word: String = match &syllable {
            // These two end a syllable when typed, so use a lookalike that doesn't
            Some(l) => l.text.replace('-', "\u{2011}").split_whitespace().collect::<Vec<_>>().join("_"),
            None => String::new(),
        };
        if !joined || word.is_empty() {
            text.push(' ');
        }
        text.push_str(&word);
        joined = syllable.is_some_and(|l| l.hyphen);
        if joined || word.is_empty() {
            text.push('-');
        }
        joined &= !word.is_empty();
    }
    text.trim_start().to_string()
}

/// Whole rests that are alone in a bar of another length. NoteWorthy would stretch them to it.
fn lone_whole_rests(items: &[StaffItem]) -> HashSet<usize> {
    let whole = Duration { base: DurationBase::Whole, ..Default::default() };
    let mut found = HashSet::new();
    let mut bar_ticks = duration_ticks(whole);
    let mut timed: Vec<usize> = Vec::new();
    for i in 0..=items.len() {
        match items.get(i) {
            Some(StaffItem::TimeSignature { numerator, denominator }) => {
                bar_ticks = duration_ticks(whole) * u64::from(*numerator)
                    / u64::from((*denominator).max(1));
            }
            Some(StaffItem::Barline(_)) | None => {
                if let [only] = timed[..] {
                    if matches!(items[only], StaffItem::Rest(d) | StaffItem::Space(d) if d == whole)
                        && bar_ticks != duration_ticks(whole) {
                        found.insert(only);
                    }
                }
                timed.clear();
            }
            Some(StaffItem::Rest(_) | StaffItem::Space(_)) => timed.push(i),
            Some(item) if !item.notes().is_empty() && !item.is_grace() => timed.push(i),
            _ => {}
        }
    }
    found
}

fn is_timed(item: &StaffItem) -> bool {
    matches!(item, StaffItem::Rest(_) | StaffItem::Space(_)) || !item.notes().is_empty()
}

fn is_signature(item: &StaffItem) -> bool {
    use StaffItem::{Clef, KeySignature, TimeSignature};
    matches!(item, Clef(_) | KeySignature(_) | TimeSignature { .. })
}

/// Whether a tempo mark already says how fast the staff starts.
fn has_opening_tempo(staff: &Staff) -> bool {
    let mut opening = staff.items.iter().take_while(|item| !is_timed(item));
    opening.any(|item| matches!(item, StaffItem::Tempo(_)))
}

/// Items with a fermata, and the time at which each of them ends.
fn fermata_ends(items: &[StaffItem]) -> Vec<(usize, u64)> {
    let mut end = 0;
    let mut found = Vec::new();
    for (i, item) in items.iter().enumerate() {
        end += length(item);
        if fermata_on(items, i).is_some() {
            found.push((i, end));
        }
    }
    found
}

/// The barline that ends a staff. Not one that ends an empty bar, where NoteWorthy adds none.
fn closing_barline(items: &[StaffItem]) -> Option<BarlineType> {
    let before = items.iter().rev().skip(1).find(|item| match item {
        StaffItem::Text(text) => !text.trim().is_empty(),
        StaffItem::Ending(passes) => !passes.is_empty(),
        _ => !takes_no_place(item),
    });
    let follows_music = !matches!(before, Some(StaffItem::Barline(_))) && items.iter().any(is_timed);
    match items.last() {
        Some(StaffItem::Barline(kind)) if follows_music => Some(*kind),
        _ => None,
    }
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '|' => out.push_str("\\|"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use crate::endings::routes;
    use crate::hairpins::is_hairpin_mark;
    use super::*;
    use crate::model::{Articulations, BeamMode, DynamicMarking, StemMode};
    use crate::musicxml::tests::Rng;
    use crate::nwc::import_nwc;
    use crate::playback::build_timeline;
    use crate::voices::{self, group};

    fn reopen(score: &Score) -> Score {
        let export = export_nwctxt(score);
        let import = import_nwc(export.text.as_bytes()).unwrap();
        let problems = ["could not be read", "no note to go under", "two rhythms", "whole-bar"];
        for loss in &import.unsupported {
            assert!(!problems.iter().any(|p| loss.contains(p)), "{loss}\n{}", export.text);
        }
        import.score
    }

    fn eighths(count: usize) -> Vec<StaffItem> {
        let duration = Duration { base: DurationBase::Eighth, ..Default::default() };
        let note = NoteEvent { duration, pos: 2, ..Default::default() };
        vec![StaffItem::Note(note); count]
    }

    fn lines(score: &Score) -> Vec<String> {
        export_nwctxt(score).text.lines().map(str::to_string).collect()
    }

    /// A score with one staff.
    fn single(items: Vec<StaffItem>) -> Score {
        let mut score = Score::new_starter();
        score.staves.truncate(1);
        score.staves[0].items.extend(items);
        score
    }

    /// Also without beams, stems and line breaks, which are compared as drawn.
    /// What NoteWorthy has no place for, removed: a third set of marks in a chord, empty items, stray hairpin ends.
    fn plain(items: &[StaffItem]) -> Vec<StaffItem> {
        let mut out = Vec::new();
        for item in items {
            let mut item = item.clone();
            item.set_beam_mode(BeamMode::Auto);
            item.set_stem_mode(StemMode::Auto);
            match &mut item {
                StaffItem::Chord(notes) => {
                    let original = notes.clone();
                    for (marks, group) in mark_groups(&original).0 {
                        let [slur, staccato, accent, tenuto] = marks;
                        for note in notes.iter_mut().filter(|n| group.iter().any(|g| g.pos == n.pos)) {
                            note.duration = original[0].duration;
                            note.slur = slur;
                            note.articulations = Articulations { staccato, accent, tenuto };
                        }
                    }
                }
                StaffItem::Text(text) => {
                    *text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                    if text.is_empty() {
                        continue;
                    }
                }
                StaffItem::Ending(passes) if passes.is_empty() => continue,
                StaffItem::LineBreak => continue,
                _ => {}
            }
            match &mut item {
                StaffItem::Note(n) => tidy(&mut n.lyrics),
                StaffItem::Chord(notes) => tidy(&mut notes[0].lyrics),
                _ => {}
            }
            out.push(item);
        }
        out
    }

    /// Without the fermatas that are on nothing or on a grace note.
    fn keep_fermatas_on_notes(items: &[StaffItem]) -> Vec<StaffItem> {
        let owned: HashSet<usize> = (0..items.len())
            .filter(|&i| !items[i].is_grace())
            .filter_map(|i| fermata_on(items, i))
            .collect();
        let kept = |(i, item): &(usize, &StaffItem)| **item != StaffItem::Fermata || owned.contains(i);
        items.iter().enumerate().filter(kept).map(|(_, item)| item.clone()).collect()
    }

    /// Takes the repeat directions out, with the index at which each of them was.
    fn take_marks(items: &mut Vec<StaffItem>) -> Vec<(usize, FlowMark)> {
        let mut found = Vec::new();
        for item in std::mem::take(items) {
            match item {
                StaffItem::Flow(mark) => found.push((items.len(), mark)),
                item => items.push(item),
            }
        }
        found
    }

    fn tidy(lyrics: &mut [Lyric]) {
        for lyric in lyrics {
            lyric.text = lyric.text.split_whitespace().collect::<Vec<_>>().join(" ");
        }
    }

    #[test]
    fn random_scores_come_back_the_same() {
        let (mut compared, mut with_wedges) = (0, 0);
        for seed in 0..3200 {
            let mut score = Rng(seed).score();
            score.tempo_map.changes.clear();
            // Given as a mark here, because NoteWorthy has no other place for the first tempo. It is
            // then set again when a repeat goes back to the beginning.
            let opening = StaffItem::Tempo(score.tempo_map.base_bpm);
            score.staves[0].items.insert(0, opening);
            for staff in &mut score.staves {
                // NoteWorthy reads a staff as treble until its first clef, as the app does, but the
                // importer writes that clef down.
                staff.items.insert(0, StaffItem::Clef(ClefType::Treble));
                // Mixing the two readings of `_` is not possible within a staff.
                for note in staff.items.iter_mut().flat_map(|i| match i {
                    StaffItem::Note(n) => std::slice::from_mut(n),
                    StaffItem::Chord(notes) => notes.as_mut_slice(),
                    _ => &mut [],
                }) {
                    note.lyrics.retain(|l| l.text != "_");
                }
                staff.items = plain(&staff.items);
                staff.items = keep_fermatas_on_notes(&staff.items);
                let split = lone_whole_rests(&staff.items);
                let half = Duration { base: DurationBase::Half, ..Default::default() };
                let items = std::mem::take(&mut staff.items);
                for (i, item) in items.into_iter().enumerate() {
                    if split.contains(&i) {
                        let rest = if matches!(item, StaffItem::Space(_)) { StaffItem::Space } else { StaffItem::Rest };
                        staff.items.extend([rest(half), rest(half)]);
                    } else {
                        staff.items.push(item);
                    }
                }
            }
            crate::voices::sync(&mut score, &mut Default::default());
            // Where the app itself puts them. Anywhere else, these staves have no beat in common.
            let mut cursor = crate::editor::Cursor { staff_index: 0, item_index: 0, pos: 0 };
            for staff in 0..score.staves.len() {
                for (index, mark) in take_marks(&mut score.staves[staff].items) {
                    cursor.staff_index = staff;
                    cursor.item_index = index;
                    if !crate::jumps::marks_at(&score, &cursor).contains(&mark) {
                        crate::jumps::toggle(&mut score, &mut cursor, mark);
                    }
                }
            }
            crate::voices::sync(&mut score, &mut Default::default());
            for i in (0..score.staves.len()).filter(|&i| group(&score.staves, i).start != i).collect::<Vec<_>>() {
                crate::nwc::convert::unhide_unused_bars(&mut score.staves[i].items);
            }
            let back = reopen(&score);
            let context = || format!("seed {seed}\n{}", export_nwctxt(&score).text);
            assert_eq!(back.staves.len(), score.staves.len());
            let drawn = |score: &Score| -> Vec<_> {
                let placements = voices::placements(&score.staves);
                let notes = |s: &Staff, up: Vec<Option<bool>>| -> Vec<_> {
                    let beams = beamed_items(s);
                    let beam = |i: usize| beams.iter().position(|b| b.contains(&i));
                    let notes = (0..s.items.len()).filter(|&i| !s.items[i].notes().is_empty());
                    notes.map(|i| (beam(i), up[i])).collect()
                };
                score.staves.iter().zip(&placements).map(|(s, p)| notes(s, stem_directions(s, p))).collect()
            };
            assert_eq!(drawn(&back), drawn(&score), "{}", context());
            assert_eq!(line_breaks::of(&back), line_breaks::of(&score), "{}", context());
            for ((a, b), endings) in
                back.staves.iter().zip(&score.staves).zip(endings_to_follow(&score.staves))
            {
                assert_eq!((&a.name, a.transposition), (&b.name, b.transposition));
                let sound = |s: &Staff| {
                    let p = &s.instrument;
                    (p.program, p.bank, p.volume, p.pan, plays_drums(p))
                };
                assert_eq!(sound(a), sound(b), "{}", context());
                // After a jump, NoteWorthy needs the ending to play marked.
                let unmarked = |items: &[StaffItem]| -> Vec<StaffItem> {
                    let unmark = |item: &StaffItem| match item {
                        StaffItem::Ending(e) if e.numbers != 0 => {
                            StaffItem::Ending(EndingPasses { after_jump: false, ..*e })
                        }
                        item => item.clone(),
                    };
                    items.iter().map(unmark).collect()
                };
                // Tempo marks, repeat directions and borrowed endings are only written down, not changed.
                let borrowed = !b.items.iter().any(|i| matches!(i, StaffItem::Ending(_)));
                let kept = |items: &[StaffItem]| -> Vec<StaffItem> {
                    let written = |i: &&StaffItem| match i {
                        StaffItem::Ending(_) => borrowed && !endings.is_empty(),
                        StaffItem::Tempo(_) | StaffItem::Flow(_) => true,
                        // Compared by what they sound like below
                        i => is_hairpin_mark(i),
                    };
                    plain(items).iter().filter(|i| !written(i)).cloned().collect()
                };
                assert_eq!(unmarked(&kept(&a.items)), unmarked(&kept(&b.items)), "{}", context());
            }
            // Playback skips one bar too many for an ending borrowed onto an empty bar, until the
            // ending is written down.
            let borrowed_empty = score.staves.iter().zip(endings_to_follow(&score.staves)).any(|(s, e)| {
                e.keys().any(|&i| matches!(s.items.get(i), Some(StaffItem::Barline(_))))
            });
            // Bars without anything in them can split up the endings of one voice and not another.
            let routes = routes(&score.staves);
            let endings_of = |i: usize| -> Vec<_> {
                ending_groups(&score.staves[i].items, &routes[i].endings).into_values().collect()
            };
            let split_up = (0..score.staves.len())
                .any(|i| endings_of(i) != endings_of(group(&score.staves, i).start));
            if borrowed_empty || split_up {
                continue;
            }
            compared += 1;
            // And it sounds the same, tempo and repeats included. NoteWorthy can't tell two wedges
            // of a kind that touch from one long one, and one that goes on past a repeat sign starts
            // over or not depending on where exactly its mark is. Loudness can only differ there.
            let count = |s: &Score| -> Vec<usize> {
                s.staves.iter().map(|s| hairpins(&s.items).len()).collect()
            };
            let repeat = StaffItem::Barline(BarlineType::RepeatEnd);
            let over_repeat = score.staves.iter().any(|s| {
                hairpins(&s.items).iter().any(|h| s.items[h.items.clone()].contains(&repeat))
            });
            let same_wedges = !over_repeat && count(&back) == count(&score);
            with_wedges += usize::from(same_wedges && count(&score).iter().sum::<usize>() > 0);
            let (a, b) = (build_timeline(&back), build_timeline(&score));
            assert_eq!(a.events.len(), b.events.len(), "{}", context());
            for (x, y) in a.events.iter().zip(&b.events) {
                assert!((x.seconds - y.seconds).abs() < 1e-6, "{}", context());
                assert_eq!((x.staff, x.key), (y.staff, y.key), "{}", context());
                assert!(!same_wedges || x.velocity == y.velocity, "{}", context());
            }
        }
        assert!(compared > 2500 && with_wedges > 200, "{compared} {with_wedges}");
    }

    #[test]
    fn chords_can_slur_only_some_of_their_notes() {
        let note = |pos, slur| NoteEvent { pos, slur, ..Default::default() };
        let chord = |notes: Vec<NoteEvent>| single(vec![StaffItem::Chord(notes)]);
        let score = chord(vec![note(-2, false), note(0, true), note(4, true)]);
        let export = export_nwctxt(&score);
        let line = "|Chord|Dur:4th|Pos:-2|Opts:Stem=Down|Dur2:4th,Slur|Pos2:0,4\r\n";
        assert!(export.text.contains(line), "{}", export.text);
        assert!(export.differences.is_empty());
        assert_eq!(reopen(&score).staves[0].items.last(), score.staves[0].items.last());

        let mut notes = vec![note(-2, false), note(0, true), note(4, true)];
        notes[2].articulations.accent = true;
        let export = export_nwctxt(&chord(notes));
        assert!(export.text.contains("|Dur2:4th,Slur,Accent|Pos2:0,4\r\n"), "{}", export.text);
        assert_eq!(export.differences.len(), 1);
    }

    #[test]
    fn beams_and_triplets_are_written_down() {
        let triplet = |i: &StaffItem| {
            let mut note = i.notes()[0].clone();
            note.duration.triplet = true;
            StaffItem::Note(note)
        };
        let mut items = eighths(2);
        items.extend(eighths(3).iter().map(triplet));
        let lines = lines(&single(items));
        let notes: Vec<_> = lines.iter().filter(|l| l.starts_with("|Note")).collect();
        assert_eq!(
            notes,
            [
                "|Note|Dur:8th|Pos:2|Opts:Stem=Down,Beam=First",
                "|Note|Dur:8th|Pos:2|Opts:Stem=Down,Beam=End",
                "|Note|Dur:8th,Triplet=First|Pos:2|Opts:Stem=Down,Beam=First",
                "|Note|Dur:8th,Triplet|Pos:2|Opts:Stem=Down,Beam",
                "|Note|Dur:8th,Triplet=End|Pos:2|Opts:Stem=Down,Beam=End",
            ]
        );
    }

    #[test]
    fn hairpins_cover_the_notes_between_their_marks() {
        let mut items = eighths(4);
        items.insert(3, StaffItem::Dynamic(DynamicMarking::CrescendoEnd));
        items.insert(1, StaffItem::Dynamic(DynamicMarking::CrescendoStart));
        let score = single(items);
        let marked: Vec<bool> = lines(&score)
            .iter()
            .filter(|l| l.starts_with("|Note"))
            .map(|l| l.contains("Crescendo"))
            .collect();
        assert_eq!(marked, [false, true, true, false]);
        let hairpins = |score: &Score| -> Vec<StaffItem> {
            score.staves[0].items.iter().filter(|i| !matches!(i, StaffItem::Tempo(_))).cloned().collect()
        };
        assert_eq!(hairpins(&reopen(&score)), hairpins(&score));
    }

    #[test]
    fn endings_go_on_every_staff_and_long_repeats_are_reported() {
        let bar = |kind| StaffItem::Barline(kind);
        let mut score = Score::new_starter();
        for (staff, ending) in score.staves.iter_mut().zip([true, false]) {
            staff.items.extend(eighths(8));
            staff.items.push(bar(BarlineType::Single));
            if ending {
                staff.items.push(StaffItem::Ending(EndingPasses::from_numbers([1])));
            }
            staff.items.extend(eighths(8));
            staff.items.push(bar(BarlineType::RepeatEnd));
            staff.items.extend(eighths(8));
        }
        let export = export_nwctxt(&score);
        assert_eq!(export.text.matches("|Ending|Endings:1\r\n").count(), 2);
        assert!(export.differences.is_empty());

        score.staves[0].items.push(bar(BarlineType::RepeatEnd));
        assert_eq!(export_nwctxt(&score).differences.len(), 1);
    }

    #[test]
    fn repeat_directions_go_on_every_staff_and_fermatas_on_one_at_a_time() {
        let mut score = Score::new_starter();
        for staff in &mut score.staves {
            staff.items.extend(eighths(2));
            staff.items.push(StaffItem::Fermata);
            staff.items.push(StaffItem::Barline(BarlineType::Final));
        }
        score.staves[1].items.insert(3, StaffItem::Flow(FlowMark::Segno));
        score.staves[1].items.insert(7, StaffItem::Flow(FlowMark::DalSegno));
        let text = export_nwctxt(&score).text;
        for (line, count) in [
            ("|Flow|Style:Segno|Pos:8", 2),
            ("|Flow|Style:DalSegno|Pos:8", 2),
            ("|TempoVariance|Style:Fermata|Pause:2|Pos:8", 1),
            ("|TempoVariance|Style:Fermata|Pause:0|Pos:8", 1),
        ] {
            assert_eq!(text.lines().filter(|l| *l == line).count(), count, "{line}\n{text}");
        }
        assert!(import_nwc(text.as_bytes()).unwrap().unsupported.iter().all(|l| !l.contains("fermata")));
    }

    #[test]
    fn staves_on_one_channel_get_their_own_unless_they_sound_alike() {
        let mut score = Score::new_starter();
        let staff = score.staves[0].clone();
        score.staves = [(40, 0), (40, 0), (56, 0), (0, 1), (0, DRUM_CHANNEL)]
            .map(|(program, channel)| {
                let mut staff = staff.clone();
                (staff.instrument.program, staff.instrument.channel) = (program, channel);
                staff
            })
            .to_vec();
        assert_eq!(channels(&score.staves), [1, 1, 3, 2, 10]);
    }

    #[test]
    fn text_that_looks_like_markup_is_escaped() {
        let mut score = single(vec![StaffItem::Text("a|b \"c\" \\ é".to_string())]);
        score.metadata.title = "Zoë | \"Two\"".to_string();
        let back = reopen(&score);
        assert_eq!(back.metadata.title, score.metadata.title);
        assert!(back.staves[0].items.contains(&StaffItem::Text("a|b \"c\" \\ é".to_string())));
    }

    /// Writes random scores as `.nwctxt` and `.mid` to try in other programs:
    /// `KC_SAMPLE_DIR=/tmp/out cargo test write_exports -- --ignored`
    #[test]
    #[ignore]
    fn write_exports() {
        let dir = std::env::var("KC_SAMPLE_DIR").expect("KC_SAMPLE_DIR");
        for seed in 0..100 {
            let score = Rng(seed).score();
            std::fs::write(format!("{dir}/{seed}.nwctxt"), export_nwctxt(&score).text).unwrap();
            let midi = crate::midi::export_midi(&score).unwrap();
            std::fs::write(format!("{dir}/{seed}.mid"), midi).unwrap();
        }
    }
}
