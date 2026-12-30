//! Standard MIDI file export. Takes its notes from the same timeline as playback, so the file
//! sounds like the app: ties, repeats, endings, dynamics, grace notes and tempo changes included.

use std::collections::BTreeSet;

use midly::{
    num::{u15, u24, u28, u4, u7},
    Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind,
};

use crate::endings::{performance_order, routes};
use crate::mixer::{ChannelSetup, DRUM_CHANNEL};
use crate::model::{Score, StaffItem};
use crate::playback::{build_timeline, duration_ticks, TICKS_PER_QUARTER};
use crate::soundfont::Sound;

const BANK_SELECT: u8 = 0;
const VOLUME: u8 = 7;
const PAN: u8 = 10;

/// Ticks per quarter note in the file. A common choice, coarser than in playback.
const FILE_TICKS: u64 = 960;

/// Events of one track with their absolute ticks.
type Track<'a> = Vec<(u64, TrackEventKind<'a>)>;

/// Writes the whole score, one track per staff after a track for tempo and signatures. Mute and
/// solo only affect listening in the app, so every staff is in the file.
pub fn export_midi(score: &Score) -> Result<Vec<u8>, String> {
    let timeline = build_timeline(score);
    let mut tracks = vec![conductor_track(score, &timeline.tempo)];
    let mut channels_set = BTreeSet::new();
    for (staff, setup) in score.staves.iter().zip(&timeline.channels) {
        let channel = file_channel(setup);
        let mut track = vec![(0, meta(MetaMessage::TrackName(staff.name.as_bytes())))];
        // Staves with the same sound can share a channel.
        if channels_set.insert(channel) {
            track.extend(channel_setup(channel, setup).map(|event| (0, event)));
        }
        tracks.push(track);
    }
    for event in &timeline.events {
        let key = u7::new(event.key.min(127));
        let vel = u7::new(event.velocity.min(127));
        let message = match event.velocity {
            0 => MidiMessage::NoteOff { key, vel },
            _ => MidiMessage::NoteOn { key, vel },
        };
        let channel = file_channel(&timeline.channels[event.staff]);
        let tick = timeline.tempo.tick(event.seconds);
        tracks[event.staff + 1].push((tick, midi(channel, message)));
    }

    let end = timeline.tempo.tick(timeline.duration);
    let smf = Smf {
        header: Header {
            format: Format::Parallel,
            timing: Timing::Metrical(u15::new(FILE_TICKS as u16)),
        },
        tracks: tracks.into_iter().map(|track| with_deltas(track, end)).collect(),
    };
    let mut bytes = Vec::new();
    smf.write_std(&mut bytes).map_err(|e| format!("Could not write the MIDI file: {e}"))?;
    Ok(bytes)
}

/// The app tells drums by their bank. In a file they have a channel of their own.
fn file_channel(setup: &ChannelSetup) -> u8 {
    match setup.sound() {
        Sound::Drums => DRUM_CHANNEL,
        Sound::Program(_) => setup.channel,
    }
}

fn channel_setup(channel: u8, setup: &ChannelSetup) -> [TrackEventKind<'static>; 4] {
    let (bank, program) = match setup.sound() {
        Sound::Drums => (0, 0),
        Sound::Program(program) => (setup.bank, program),
    };
    let controller = |controller, value| {
        let (controller, value) = (u7::new(controller), u7::new(value));
        midi(channel, MidiMessage::Controller { controller, value })
    };
    [
        controller(BANK_SELECT, bank),
        midi(channel, MidiMessage::ProgramChange { program: u7::new(program) }),
        controller(VOLUME, setup.volume),
        controller(PAN, setup.pan),
    ]
}

fn conductor_track<'a>(score: &'a Score, tempo: &crate::playback::TempoCurve) -> Track<'a> {
    let mut track = Vec::new();
    let info = &score.metadata;
    if !info.title.is_empty() {
        track.push((0, meta(MetaMessage::TrackName(info.title.as_bytes()))));
    }
    if !info.copyright.is_empty() {
        track.push((0, meta(MetaMessage::Copyright(info.copyright.as_bytes()))));
    }
    track.extend(signatures(score));
    for (tick, seconds_per_quarter) in tempo.changes() {
        let micros = (seconds_per_quarter * 1e6).round() as u32;
        let micros = u24::new(micros.min(u24::max_value().as_int()));
        track.push((tick, meta(MetaMessage::Tempo(micros))));
    }
    track.sort_by_key(|(tick, _)| *tick);
    track
}

/// Key and time signatures of the top staff in the order they are played, so that going back for
/// a repeat also goes back to the signatures in effect there.
fn signatures(score: &Score) -> Track<'static> {
    let Some(staff) = score.staves.first() else {
        return Vec::new();
    };
    let (mut key, mut time) = (None, None);
    let in_effect: Vec<_> = staff
        .items
        .iter()
        .map(|item| {
            match item {
                StaffItem::KeySignature(fifths) => key = Some(*fifths),
                StaffItem::TimeSignature { numerator, denominator } => {
                    time = Some((*numerator, *denominator));
                }
                _ => {}
            }
            (key, time)
        })
        .collect();

    let mut track = Vec::new();
    let (mut last_key, mut last_time) = (None, None);
    let mut tick = 0;
    for played in performance_order(&staff.items, &routes(&score.staves)[0]) {
        let index = played.index;
        let (key, time) = in_effect[index];
        if time != last_time {
            if let Some((numerator, denominator)) = time {
                let power = denominator.max(1).ilog2() as u8;
                track.push((tick, meta(MetaMessage::TimeSignature(numerator, power, 24, 8))));
            }
            last_time = time;
        }
        if key != last_key {
            if let Some(fifths) = key {
                let sounding = sounding_key(fifths, staff.transposition);
                track.push((tick, meta(MetaMessage::KeySignature(sounding, false))));
            }
            last_key = key;
        }
        tick += match &staff.items[index] {
            StaffItem::Rest(duration) | StaffItem::Space(duration) => duration_ticks(*duration),
            item if item.is_grace() => 0,
            item => item.notes().first().map_or(0, |n| duration_ticks(n.duration)),
        };
    }
    track
}

/// Key a transposing staff sounds in. Each semitone up is seven steps along the circle of fifths.
fn sounding_key(fifths: i8, transposition: i8) -> i8 {
    if transposition % 12 == 0 {
        return fifths;
    }
    let steps = i32::from(fifths) + 7 * i32::from(transposition);
    ((steps + 5).rem_euclid(12) - 5) as i8
}

fn meta(message: MetaMessage<'_>) -> TrackEventKind<'_> {
    TrackEventKind::Meta(message)
}

fn midi(channel: u8, message: MidiMessage) -> TrackEventKind<'static> {
    TrackEventKind::Midi { channel: u4::new(channel), message }
}

/// Closes the track at `end` and turns absolute ticks into the distances a file stores.
fn with_deltas(mut track: Track<'_>, end: u64) -> Vec<TrackEvent<'_>> {
    let end = track.last().map_or(end, |last| last.0.max(end));
    let in_file = |tick: u64| (tick * FILE_TICKS + TICKS_PER_QUARTER / 2) / TICKS_PER_QUARTER;
    track.push((end, meta(MetaMessage::EndOfTrack)));
    let mut before = 0;
    track
        .into_iter()
        .map(|(tick, kind)| {
            let tick = in_file(tick);
            let delta = u28::new((tick - before) as u32);
            before = tick;
            TrackEvent { delta, kind }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::endings::EndingPasses;
    use crate::model::{BarlineType, Duration, DurationBase, NoteEvent};
    use crate::musicxml::tests::Rng;

    fn note(pos: i32) -> StaffItem {
        StaffItem::Note(NoteEvent { pos, ..Default::default() })
    }

    /// Reads a file back the way a player does: (seconds, channel, key, velocity), offs as 0.
    fn play(bytes: &[u8]) -> Vec<(f64, u8, u8, u8)> {
        let smf = Smf::parse(bytes).unwrap();
        let mut all = Vec::new();
        for track in &smf.tracks {
            let mut tick = 0u64;
            for event in track {
                tick += u64::from(event.delta.as_int());
                all.push((tick, event.kind));
            }
        }
        // Stable, so the tempo track comes first at each tick.
        all.sort_by_key(|(tick, _)| *tick);
        let (mut seconds, mut before, mut rate) = (0.0, 0, 0.5 / FILE_TICKS as f64);
        let mut out = Vec::new();
        for (tick, kind) in all {
            seconds += (tick - before) as f64 * rate;
            before = tick;
            match kind {
                TrackEventKind::Meta(MetaMessage::Tempo(micros)) => {
                    rate = f64::from(micros.as_int()) / 1e6 / FILE_TICKS as f64;
                }
                TrackEventKind::Midi { channel, message } => match message {
                    MidiMessage::NoteOn { key, vel } => {
                        out.push((seconds, channel.as_int(), key.as_int(), vel.as_int()));
                    }
                    MidiMessage::NoteOff { key, .. } => {
                        out.push((seconds, channel.as_int(), key.as_int(), 0));
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        out
    }

    #[test]
    fn random_scores_sound_as_they_do_in_the_app() {
        for seed in 0..1500 {
            let mut score = Rng(seed).score();
            // A MIDI file can't hold much slower tempos, least of all under a fermata.
            score.tempo_map.base_bpm = score.tempo_map.base_bpm.max(11);
            for item in score.staves.iter_mut().flat_map(|s| &mut s.items) {
                if let StaffItem::Tempo(mark) = item {
                    mark.bpm = mark.bpm.max(11);
                }
            }
            let timeline = build_timeline(&score);
            let key = |e: &(f64, u8, u8, u8)| ((e.0 * 200.0).round() as i64, e.1, e.2, e.3);
            let mut expected: Vec<_> = timeline
                .events
                .iter()
                .map(|e| (e.seconds, file_channel(&timeline.channels[e.staff]), e.key, e.velocity))
                .collect();
            let mut played = play(&export_midi(&score).unwrap());
            for events in [&mut expected, &mut played] {
                events.sort_by_key(|e| (e.1, e.2, e.3 > 0, key(e)));
            }
            assert_eq!(expected.len(), played.len(), "seed {seed}");
            for (a, b) in expected.iter().zip(&played) {
                // A tick lasts 6 ms in the slowest of them.
                assert!((a.0 - b.0).abs() < 0.01, "seed {seed}: {a:?} {b:?}");
                assert_eq!((a.1, a.2, a.3), (b.1, b.2, b.3), "seed {seed}");
            }
        }
    }

    #[test]
    fn repeats_are_written_out_with_their_signatures() {
        let mut score = Score::new_starter();
        score.staves[0].transposition = -2;
        let time = |numerator| StaffItem::TimeSignature { numerator, denominator: 4 };
        let ending = |n| StaffItem::Ending(EndingPasses::from_numbers([n]));
        score.staves[0].items = vec![
            StaffItem::KeySignature(2),
            time(1),
            note(0),
            StaffItem::Barline(BarlineType::Single),
            ending(1),
            time(2),
            note(1),
            note(1),
            StaffItem::Barline(BarlineType::RepeatEnd),
            ending(2),
            note(2),
        ];
        let bytes = export_midi(&score).unwrap();
        let smf = Smf::parse(&bytes).unwrap();
        let mut tick = 0;
        let mut times = Vec::new();
        for event in &smf.tracks[0] {
            tick += event.delta.as_int();
            match event.kind {
                TrackEventKind::Meta(MetaMessage::TimeSignature(n, power, ..)) => {
                    times.push((tick / 960, n, power));
                }
                // Written in D for an instrument in B flat, so it sounds in C.
                TrackEventKind::Meta(MetaMessage::KeySignature(fifths, _)) => assert_eq!(fifths, 0),
                _ => {}
            }
        }
        assert_eq!(times, [(0, 1, 2), (1, 2, 2), (3, 1, 2), (4, 2, 2)]);
    }

    #[test]
    fn staves_keep_their_names_and_instruments() {
        let mut score = Score::new_starter();
        score.staves[0].name = "Flöte".to_string();
        score.staves[0].instrument.program = 73;
        score.staves[0].instrument.pan = 20;
        score.staves[1].instrument.channel = DRUM_CHANNEL;
        for staff in &mut score.staves {
            staff.items.push(note(0));
        }
        let bytes = export_midi(&score).unwrap();
        let smf = Smf::parse(&bytes).unwrap();
        assert_eq!(smf.tracks.len(), 3);
        let has = |track: usize, kind| smf.tracks[track].iter().any(|e| e.kind == kind);
        assert!(has(1, meta(MetaMessage::TrackName("Flöte".as_bytes()))));
        assert!(has(1, midi(0, MidiMessage::ProgramChange { program: 73.into() })));
        assert!(has(1, midi(0, MidiMessage::Controller { controller: 10.into(), value: 20.into() })));
        assert!(has(2, midi(DRUM_CHANNEL, MidiMessage::ProgramChange { program: 0.into() })));
        assert!(play(&bytes).iter().any(|e| e.1 == DRUM_CHANNEL && e.3 > 0));
    }

    #[test]
    fn an_empty_score_is_still_a_valid_file() {
        let bytes = export_midi(&Score::new_starter()).unwrap();
        assert!(play(&bytes).is_empty());
    }

    /// Trailing rests count: the file lasts as long as the score.
    #[test]
    fn the_file_ends_with_the_score() {
        let mut score = Score::new_starter();
        let whole = Duration { base: DurationBase::Whole, ..Default::default() };
        score.staves[0].items.extend([note(0), StaffItem::Rest(whole)]);
        let bytes = export_midi(&score).unwrap();
        let smf = Smf::parse(&bytes).unwrap();
        for track in &smf.tracks {
            assert_eq!(track.iter().map(|e| e.delta.as_int()).sum::<u32>(), 960 * 5);
        }
    }
}
