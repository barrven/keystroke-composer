//! Which sound each staff plays with, on which synthesizer channel, and which staves are heard.

use std::collections::BTreeSet;

use serde::Serialize;

use crate::model::{MidiPatch, Score, Staff};
use crate::soundfont::{Sound, DRUM_BANK};
use crate::voices::{group, groups};

/// The MIDI channel (counted from 0) whose staves play the drum kit.
pub const DRUM_CHANNEL: u8 = 9;

/// Synthesizer channels handed out to staves. The drum channel is left out because the
/// synthesizer treats it specially; drums are chosen by bank instead.
const CHANNELS: [u8; 15] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 15];

/// Channel state sent before any note sounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelSetup {
    pub channel: u8,
    /// `DRUM_BANK` for drums.
    pub bank: u8,
    pub program: u8,
    pub volume: u8,
    pub pan: u8,
}

impl ChannelSetup {
    fn new(channel: u8, patch: &MidiPatch) -> Self {
        let drums = plays_drums(patch);
        Self {
            channel,
            bank: if drums { DRUM_BANK as u8 } else { patch.bank.min(127) as u8 },
            program: patch.program.min(127),
            volume: patch.volume.min(127),
            pan: patch.pan.min(127),
        }
    }

    pub fn sound(&self) -> Sound {
        Sound::from_bank(self.bank as u16, self.program)
    }

    fn sounds_like(&self, other: &Self) -> bool {
        Self { channel: other.channel, ..*self } == *other
    }
}

pub fn plays_drums(patch: &MidiPatch) -> bool {
    patch.channel == DRUM_CHANNEL
}

/// `patch` with another instrument, keeping its volume and pan.
pub fn with_instrument(patch: &MidiPatch, staff_index: usize, program: u8, drums: bool) -> MidiPatch {
    if drums {
        return MidiPatch {
            channel: DRUM_CHANNEL,
            bank: 0,
            program: 0,
            ..patch.clone()
        };
    }
    MidiPatch {
        channel: if plays_drums(patch) {
            CHANNELS[staff_index % CHANNELS.len()]
        } else {
            patch.channel
        },
        bank: 0,
        program: program.min(127),
        ..patch.clone()
    }
}

/// Whether every staff has a synthesizer channel to itself.
pub fn has_own_channels(score: &Score) -> bool {
    score.staves.len() <= CHANNELS.len()
}

/// The channel of each staff, in score order.
///
/// The channel saved with a staff can be shared by staves with different instruments, so channels
/// are assigned afresh. Beyond 15 staves, those with the same sound share one.
pub fn channel_setups(score: &Score) -> Vec<ChannelSetup> {
    let mut setups: Vec<ChannelSetup> = Vec::with_capacity(score.staves.len());
    let share = !has_own_channels(score);
    let mut used = 0;
    for staff in &score.staves {
        let wanted = ChannelSetup::new(0, &staff.instrument);
        let same = setups.iter().find(|s| share && s.sounds_like(&wanted)).copied();
        let setup = match (same, CHANNELS.get(used)) {
            (Some(same), _) => same,
            (None, Some(&channel)) => {
                used += 1;
                ChannelSetup { channel, ..wanted }
            }
            // Out of channels: at least play the right instrument, if it is there at all.
            (None, None) => *setups
                .iter()
                .find(|s| s.sound() == wanted.sound())
                .unwrap_or(&setups[0]),
        };
        setups.push(setup);
    }
    setups
}

/// Mute and solo buttons. They only affect listening, so they are not saved with the score.
#[derive(Debug, Default)]
pub struct Mixer {
    muted: BTreeSet<usize>,
    solo: BTreeSet<usize>,
}

/// One staff with its sound, as the score setup window shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MixerStaff {
    /// Index of its first voice in the score, to change it by.
    pub staff_index: usize,
    pub name: String,
    pub program: u8,
    pub drums: bool,
    pub muted: bool,
    pub solo: bool,
}

fn toggle(set: &mut BTreeSet<usize>, staff: usize) {
    if !set.remove(&staff) {
        set.insert(staff);
    }
}

impl Mixer {
    pub fn toggle_mute(&mut self, staff: usize) {
        toggle(&mut self.muted, staff);
    }

    pub fn toggle_solo(&mut self, staff: usize) {
        toggle(&mut self.solo, staff);
    }

    /// Keeps the buttons with their staves after these were rearranged, given the ids of the
    /// staves before and after.
    pub fn follow(&mut self, before: &[u32], after: &[u32]) {
        for set in [&mut self.muted, &mut self.solo] {
            let marked = |id: &u32| before.iter().position(|b| b == id).is_some_and(|i| set.contains(&i));
            *set = (0..after.len()).filter(|&i| marked(&after[i])).collect();
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Which entries of the score should not be heard. The buttons are set for the first voice of
    /// a staff and hold for all of them. Mute wins over solo.
    pub fn silent_staves(&self, staves: &[Staff]) -> Vec<bool> {
        (0..staves.len())
            .map(|i| group(staves, i).start)
            .map(|i| {
                self.muted.contains(&i) || (!self.solo.is_empty() && !self.solo.contains(&i))
            })
            .collect()
    }

    pub fn staves(&self, staves: &[Staff]) -> Vec<MixerStaff> {
        let rows = groups(staves).into_iter().map(|voices| (voices.start, &staves[voices.start]));
        rows.map(|(i, staff)| MixerStaff {
                staff_index: i,
                name: staff.name.clone(),
                program: staff.instrument.program.min(127),
                drums: plays_drums(&staff.instrument),
                muted: self.muted.contains(&i),
                solo: self.solo.contains(&i),
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Voice;

    fn score(patches: &[(u8, u8)]) -> Score {
        let mut score = Score::new_starter();
        let staff = score.staves[0].clone();
        score.staves = patches
            .iter()
            .map(|&(program, channel)| {
                let mut staff = staff.clone();
                staff.instrument.program = program;
                staff.instrument.channel = channel;
                staff
            })
            .collect();
        score
    }

    #[test]
    fn staves_saved_on_one_channel_keep_their_own_instruments() {
        let setups = channel_setups(&score(&[(40, 0), (56, 0), (0, DRUM_CHANNEL)]));
        let channels: BTreeSet<u8> = setups.iter().map(|s| s.channel).collect();
        assert_eq!(channels.len(), 3);
        assert!(!channels.contains(&DRUM_CHANNEL));
        let sounds: Vec<Sound> = setups.iter().map(ChannelSetup::sound).collect();
        assert_eq!(sounds, vec![Sound::Program(40), Sound::Program(56), Sound::Drums]);
    }

    #[test]
    fn large_scores_share_channels_by_instrument() {
        let patches: Vec<(u8, u8)> = (0..40).map(|i| (i % 12, 0)).collect();
        for (setup, (program, _)) in channel_setups(&score(&patches)).iter().zip(&patches) {
            assert_eq!(setup.program, *program);
        }
        // More instruments than channels still gives every staff a valid channel.
        let patches: Vec<(u8, u8)> = (0..40).map(|i| (i, 0)).collect();
        assert_eq!(channel_setups(&score(&patches)).len(), 40);
    }

    #[test]
    fn choosing_an_instrument_moves_a_staff_on_and_off_the_drum_channel() {
        let patch = MidiPatch {
            volume: 90,
            channel: 4,
            ..MidiPatch::default()
        };
        let flute = with_instrument(&patch, 9, 73, false);
        assert_eq!((flute.program, flute.channel, flute.volume), (73, 4, 90));
        let drums = with_instrument(&flute, 9, 73, true);
        assert!(plays_drums(&drums) && drums.volume == 90);
        let horn = with_instrument(&drums, 9, 60, false);
        assert!(!plays_drums(&horn) && horn.program == 60);
    }

    fn staves(count: usize) -> Vec<Staff> {
        score(&vec![(0, 0); count]).staves
    }

    #[test]
    fn voices_of_a_staff_share_a_row() {
        let mut staves = staves(3);
        staves[1].voice = Voice::Bottom;
        let mut mixer = Mixer::default();
        mixer.toggle_mute(0);
        assert_eq!(mixer.silent_staves(&staves), vec![true, true, false]);
        let rows: Vec<_> = mixer.staves(&staves).iter().map(|r| (r.staff_index, r.muted)).collect();
        assert_eq!(rows, [(0, true), (2, false)]);
    }

    #[test]
    fn mute_and_solo_decide_what_is_heard() {
        let mut mixer = Mixer::default();
        assert_eq!(mixer.silent_staves(&staves(3)), vec![false; 3]);
        mixer.toggle_mute(0);
        assert_eq!(mixer.silent_staves(&staves(3)), vec![true, false, false]);
        mixer.toggle_solo(0);
        mixer.toggle_solo(1);
        assert_eq!(mixer.silent_staves(&staves(3)), vec![true, false, true]);
        mixer.toggle_mute(0);
        assert_eq!(mixer.silent_staves(&staves(3)), vec![false, false, true]);
        mixer.follow(&[7, 8, 9], &[9, 5, 8, 7]);
        assert_eq!(mixer.silent_staves(&staves(4)), vec![true, true, false, false]);
        mixer.follow(&[9, 5, 8, 7], &[9, 5]);
        assert_eq!(mixer.silent_staves(&staves(2)), vec![false; 2]);
        mixer.reset();
        assert_eq!(mixer.silent_staves(&staves(3)), vec![false; 3]);
    }
}
