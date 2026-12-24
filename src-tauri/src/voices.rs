//! Up to three voices on one staff, each with its own rhythm.
//!
//! A voice is a `Staff` entry of its own that follows the one it shares its lines with, so
//! everything that works on item streams (editing, beats, playback) works on voices too. The
//! first entry of a group is the staff itself: name, instrument, transposition, clefs and
//! signatures are its own, and the other entries repeat them.

use std::ops::Range;

use crate::model::{Score, Staff};

/// Whether the entry at `index` is drawn on the lines of the one before it.
pub fn shares_staff(staves: &[Staff], index: usize) -> bool {
    index > 0 && staves.get(index).is_some_and(|s| s.voice > staves[index - 1].voice)
}

/// The entries that share a staff with the one at `index`, itself included. Adding, moving and
/// removing staves must keep them together.
pub fn group(staves: &[Staff], index: usize) -> Range<usize> {
    let start = (0..=index).rev().find(|&i| !shares_staff(staves, i)).unwrap_or(0);
    let end = (index + 1..staves.len()).find(|&i| !shares_staff(staves, i)).unwrap_or(staves.len());
    start..end
}

/// Every staff as it is drawn, as the entries that share it.
pub fn groups(staves: &[Staff]) -> Vec<Range<usize>> {
    let starts = (0..staves.len()).filter(|&i| !shares_staff(staves, i));
    starts.map(|i| group(staves, i)).collect()
}

/// Gives the other voices of a staff the name, instrument and transposition of its first one.
pub fn sync(score: &mut Score) {
    for i in 1..score.staves.len() {
        if shares_staff(&score.staves, i) {
            let (before, staff) = score.staves.split_at_mut(i);
            let first = &before[i - 1];
            staff[0].name.clone_from(&first.name);
            staff[0].instrument.clone_from(&first.instrument);
            staff[0].transposition = first.transposition;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Voice;

    #[test]
    fn voices_follow_the_staff_they_share() {
        let mut score = Score::new_starter();
        assert_eq!(groups(&score.staves), [0..1, 1..2]);
        for voice in [Voice::Bottom, Voice::Middle] {
            let staff = Staff { voice, name: String::new(), ..score.staves[0].clone() };
            score.staves.insert(1, staff);
        }
        assert_eq!(groups(&score.staves), [0..3, 3..4]);
        assert_eq!(group(&score.staves, 2), 0..3);
        sync(&mut score);
        assert_eq!(score.staves[2].name, "Treble");
        assert_eq!(score.staves[3].name, "Bass");
        // Without the first voice, the next one takes over the staff.
        score.staves.remove(0);
        assert_eq!(groups(&score.staves), [0..2, 2..3]);
    }
}
