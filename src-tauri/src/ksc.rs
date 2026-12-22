use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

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
    Ok(env.score)
}

pub fn save_ksc_file(path: impl AsRef<Path>, score: &Score) -> Result<(), String> {
    let data = serialize_ksc(score)?;
    fs::write(path, data).map_err(|e| format!("Failed to write .ksc file: {e}"))
}

pub fn load_ksc_file(path: impl AsRef<Path>) -> Result<Score, String> {
    let raw = fs::read_to_string(path).map_err(|e| format!("Failed to read .ksc file: {e}"))?;
    deserialize_ksc(&raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Accidental, Articulations, Duration, NoteEvent, StaffItem};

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
        }));

        let encoded = serialize_ksc(&score).expect("serialize");
        let decoded = deserialize_ksc(&encoded).expect("deserialize");
        assert_eq!(score, decoded);
    }

    #[test]
    fn rejects_newer_format_version() {
        let bad = r#"{"format_version": 999, "score": {}}"#;
        assert!(deserialize_ksc(bad).is_err());
    }
}
