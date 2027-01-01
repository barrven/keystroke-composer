use serde::{Deserialize, Serialize};

use crate::bar_rests;
use crate::model::Score;

pub const KSC_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct KscEnvelope {
    format_version: u32,
    score: Score,
}

/// Serializes a score into versioned, Git-friendly UTF-8 `.ksc` JSON.
pub fn serialize_ksc(score: &Score) -> Result<String, String> {
    let env = KscEnvelope {
        format_version: KSC_FORMAT_VERSION,
        score: score.clone(),
    };
    serde_json::to_string_pretty(&env).map_err(|e| format!("Failed to serialize .ksc: {e}"))
}

/// Parses a `.ksc` UTF-8 string back into a canonical `Score`.
pub fn deserialize_ksc(raw: &str) -> Result<Score, String> {
    let env: KscEnvelope =
        serde_json::from_str(raw).map_err(|e| format!("Invalid .ksc file: {e}"))?;
    if env.format_version > KSC_FORMAT_VERSION {
        return Err(format!(
            "Unsupported .ksc version {} (max supported: {})",
            env.format_version, KSC_FORMAT_VERSION
        ));
    }
    let mut score = env.score;
    for staff in &mut score.staves {
        bar_rests::update(&mut staff.items);
    }
    Ok(score)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lyrics::Lyric;
    use crate::model::{Accidental, Articulations, BeamMode, Duration, NoteEvent, StaffItem};

    #[test]
    fn ksc_round_trips_score_losslessly() {
        let mut score = Score::new_starter();
        score.metadata.title = "Brass Fanfare".to_string();
        score.staves[0].items.push(StaffItem::Note(NoteEvent {
            pos: 2,
            duration: Duration::default(),
            accidental: Some(Accidental::Sharp),
            tie: true,
            slur: false,
            articulations: Articulations {
                staccato: true,
                accent: false,
                tenuto: false,
            },
            beam: BeamMode::Join,
            stem: Default::default(),
            grace: true,
            cue: false,
            lyrics: vec![Lyric { text: "la".to_string(), ..Lyric::default() }],
        }));

        let encoded = serialize_ksc(&score).expect("serialize");
        let decoded = deserialize_ksc(&encoded).expect("deserialize");
        assert_eq!(score, decoded);
    }

    #[test]
    fn opens_scores_saved_before_beaming_existed() {
        let raw = r#"{"format_version": 1, "score": {
            "metadata": {"title": "Old", "composer": "", "copyright": "", "margin_top": 56.0,
                "margin_left": 48.0, "margin_right": 48.0, "margin_bottom": 48.0},
            "staves": [{"name": "Treble", "transposition": 0,
                "instrument": {"bank": 0, "program": 0, "channel": 0, "volume": 100, "pan": 64},
                "items": [{"kind": "Note", "data": {"pos": 0,
                    "duration": {"base": "Eighth", "dots": 0, "triplet": false},
                    "accidental": null, "tie": false, "slur": false,
                    "articulations": {"staccato": false, "accent": false, "tenuto": false}}}]}],
            "tempo_map": {"base_bpm": 120, "changes": []}}}"#;
        let score = deserialize_ksc(raw).expect("old file opens");
        assert_eq!(score.staves[0].items[0].beam_mode(), BeamMode::Auto);
        // Automatic beaming adds nothing to the file.
        assert!(!serialize_ksc(&score).unwrap().contains("beam"));
    }

    #[test]
    fn a_tempo_without_words_is_saved_as_a_number() {
        use crate::model::{StaffItem, TempoMark};
        let plain = StaffItem::tempo(90);
        let described = StaffItem::Tempo(TempoMark { bpm: 90, words: "Andante".into() });
        let json = |item: &StaffItem| serde_json::to_string(item).unwrap();
        assert_eq!(json(&plain), r#"{"kind":"Tempo","data":90}"#);
        for item in [plain, described] {
            assert_eq!(serde_json::from_str::<StaffItem>(&json(&item)).unwrap(), item);
        }
    }

    #[test]
    fn triplets_are_saved_as_before_and_other_tuplets_come_back() {
        use crate::tuplets::Tuplet;
        let json = |tuplet| serde_json::to_string(&Duration { tuplet, ..Duration::default() }).unwrap();
        assert_eq!(json(Some(Tuplet::TRIPLET)), r#"{"base":"Quarter","dots":0,"triplet":true}"#);
        for tuplet in [None, Some(Tuplet::TRIPLET), Tuplet::new(5, 4)] {
            assert_eq!(serde_json::from_str::<Duration>(&json(tuplet)).unwrap().tuplet, tuplet);
        }
        let broken = r#"{"base":"Quarter","dots":0,"triplet":false,"tuplet":{"actual":0,"normal":4}}"#;
        assert_eq!(serde_json::from_str::<Duration>(broken).unwrap().tuplet, None);
    }

    #[test]
    fn rejects_newer_format_version() {
        let bad = r#"{"format_version": 999, "score": {}}"#;
        assert!(deserialize_ksc(bad).is_err());
    }
}
