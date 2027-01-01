//! Opening, saving and exporting score files. Picks the format from the file extension.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::foreign::{import_finale, import_musescore};
use crate::ksc;
use crate::midi::export_midi;
use crate::model::Score;
use crate::musicxml::{export_musicxml, import_musicxml, pack_mxl, unpack_mxl};
use crate::nwc::{export_nwctxt, import_nwc};

/// Extension given to new scores, and to names typed without one.
pub const DEFAULT_EXTENSION: &str = "musicxml";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    MusicXml,
    CompressedMusicXml,
    Ksc,
    /// `.nwc` and `.nwctxt`: opened, and exported as a copy, but never the score's own file.
    NoteWorthy,
    /// `.mscz` and `.mscx`: only opened.
    MuseScore,
    /// `.musx`: only opened.
    Finale,
}

impl Format {
    /// Whether a score can have a file of this format as its own.
    fn can_save(self) -> bool {
        matches!(self, Self::MusicXml | Self::CompressedMusicXml | Self::Ksc)
    }

    fn of(path: &Path) -> Option<Self> {
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "musicxml" | "xml" => Some(Self::MusicXml),
            "mxl" => Some(Self::CompressedMusicXml),
            "ksc" => Some(Self::Ksc),
            "nwc" | "nwctxt" => Some(Self::NoteWorthy),
            "mscz" | "mscx" => Some(Self::MuseScore),
            "musx" => Some(Self::Finale),
            _ => None,
        }
    }
}

/// A score read from disk.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedDocument {
    pub score: Score,
    /// Where Save writes. `None` for formats the app can only read, so Save asks for a new name.
    pub save_path: Option<String>,
    /// Short phrases naming what the file has that the score could not keep, such as `lyrics (12)`.
    pub unsupported: Vec<String>,
}

pub fn load_document(path: &str) -> Result<LoadedDocument, String> {
    let file = Path::new(path);
    if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("mus")) {
        return Err("This file is from Finale 2012 or older, which Keystroke Composer can't open. \
                    Open it in a newer Finale and save it there first, or export it as MusicXML."
            .to_string());
    }
    let format = Format::of(file).ok_or("Keystroke Composer can't open this type of file")?;
    let bytes = fs::read(file).map_err(|e| format!("Could not read the file: {e}"))?;
    let (mut score, unsupported) = match format {
        Format::Ksc => {
            let text = String::from_utf8(bytes).map_err(|_| "Invalid .ksc file: not UTF-8 text")?;
            (ksc::deserialize_ksc(&text)?, Vec::new())
        }
        Format::MusicXml => {
            let import = import_musicxml(&bytes)?;
            (import.score, import.unsupported)
        }
        Format::CompressedMusicXml => {
            let import = import_musicxml(&unpack_mxl(&bytes)?)?;
            (import.score, import.unsupported)
        }
        Format::NoteWorthy => {
            let import = import_nwc(&bytes)?;
            (import.score, import.unsupported)
        }
        Format::MuseScore => {
            let import = import_musescore(&bytes)?;
            (import.score, import.unsupported)
        }
        Format::Finale => {
            let import = import_finale(&bytes)?;
            (import.score, import.unsupported)
        }
    };
    if score.staves.is_empty() {
        return Err("This score has no staves in it".to_string());
    }
    if score.metadata.title.is_empty() {
        if let Some(stem) = file.file_stem() {
            score.metadata.title = stem.to_string_lossy().into_owned();
        }
    }
    Ok(LoadedDocument {
        score,
        save_path: format.can_save().then(|| path.to_string()),
        unsupported,
    })
}

/// Adds the default extension to a name that lacks a known one.
///
/// The system's save dialog asks before replacing a file, but only for the name it was given, so
/// this refuses a changed name that is already taken.
pub fn resolve_save_path(path: &str) -> Result<String, String> {
    if Format::of(Path::new(path)).is_some() {
        return Ok(path.to_string());
    }
    let resolved = format!("{path}.{DEFAULT_EXTENSION}");
    if Path::new(&resolved).exists() {
        return Err(format!("{resolved} already exists, so nothing was saved"));
    }
    Ok(resolved)
}

/// Writes a score in the format its extension names.
pub fn save_document(path: &str, score: &Score) -> Result<(), String> {
    let file = Path::new(path);
    let bytes = match Format::of(file).ok_or("Unknown file type")? {
        Format::MusicXml => export_musicxml(score).into_bytes(),
        Format::CompressedMusicXml => pack_mxl(&export_musicxml(score))?,
        Format::Ksc => ksc::serialize_ksc(score)?.into_bytes(),
        Format::NoteWorthy => {
            return Err("A score can't be saved as a NoteWorthy file; use Export for a copy".to_string())
        }
        Format::MuseScore => {
            return Err("A score can't be saved as a MuseScore file. \
                        MuseScore opens MusicXML files, so save it as one of those."
                .to_string())
        }
        Format::Finale => {
            return Err("A score can't be saved as a Finale file. \
                        Finale opens MusicXML files, so save it as one of those."
                .to_string())
        }
    };
    write_replacing(file, &bytes).map_err(|e| format!("Could not save the file: {e}"))
}

/// Formats for other programs. Exporting leaves the score's own file and unsaved changes alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum ExportFormat {
    /// NoteWorthy's text format, `.nwctxt`.
    NoteWorthy,
    Midi,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Exported {
    pub path: String,
    /// Short phrases for what will be different in the other program.
    pub differences: Vec<String>,
}

pub fn export_document(path: &str, score: &Score, format: ExportFormat) -> Result<Exported, String> {
    let (extension, bytes, differences) = match format {
        ExportFormat::NoteWorthy => {
            let export = export_nwctxt(score);
            ("nwctxt", export.text.into_bytes(), export.differences)
        }
        ExportFormat::Midi => ("mid", export_midi(score)?, Vec::new()),
    };
    let path = resolve_export_path(path, extension)?;
    write_replacing(Path::new(&path), &bytes)
        .map_err(|e| format!("Could not export the file: {e}"))?;
    Ok(Exported { path, differences })
}

/// Adds `extension` to a name that lacks it. Refuses a changed name that is already taken, because
/// the save dialog only asked about the original one.
pub fn resolve_export_path(path: &str, extension: &str) -> Result<String, String> {
    let has_extension = Path::new(path)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension));
    if has_extension {
        return Ok(path.to_string());
    }
    let resolved = format!("{path}.{extension}");
    if Path::new(&resolved).exists() {
        return Err(format!("{resolved} already exists, so nothing was exported"));
    }
    Ok(resolved)
}

/// Writes to a neighboring file first, so a failed save never damages the existing score.
pub(crate) fn write_replacing(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let temp: PathBuf = path.with_file_name(name);
    let result = fs::write(&temp, bytes).and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kc-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn every_format_saves_and_reopens() {
        let dir = temp_dir("formats");
        let mut score = Score::new_starter();
        score.metadata.title = "Fanfare".to_string();
        for name in ["a.musicxml", "b.XML", "c.mxl", "d.ksc"] {
            let path = dir.join(name).to_string_lossy().into_owned();
            save_document(&path, &score).unwrap();
            save_document(&path, &score).unwrap(); // replacing an existing file works too
            let loaded = load_document(&path).unwrap();
            assert_eq!(loaded.score, score, "{name}");
            assert_eq!(loaded.save_path, Some(path));
            assert!(loaded.unsupported.is_empty());
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 4, "temp files left behind");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn save_names_get_the_default_extension_without_replacing_files() {
        let dir = temp_dir("names");
        let typed = dir.join("Symphony No. 5").to_string_lossy().into_owned();
        let resolved = resolve_save_path(&typed).unwrap();
        assert_eq!(resolved, format!("{typed}.musicxml"));
        assert_eq!(resolve_save_path("x.ksc").unwrap(), "x.ksc");

        fs::write(&resolved, "existing").unwrap();
        assert!(resolve_save_path(&typed).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn noteworthy_files_open_but_are_never_written() {
        let dir = temp_dir("nwc");
        let path = dir.join("song.nwctxt").to_string_lossy().into_owned();
        let text = "!NoteWorthyComposer(2.75)\n|AddStaff|Name:\"Flute\"\n|Clef|Type:Treble\n\
                    |Note|Dur:4th|Pos:0\n!NoteWorthyComposer-End\n";
        fs::write(&path, text).unwrap();
        let loaded = load_document(&path).unwrap();
        assert_eq!(loaded.save_path, None);
        assert!(save_document(&path, &loaded.score).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn other_programs_files_are_never_written() {
        let dir = temp_dir("mscx");
        let path = dir.join("Song.mscx").to_string_lossy().into_owned();
        let text = "<museScore version=\"3.02\"><Score><Part><Staff/></Part>\
                    <Staff><Measure><voice/></Measure></Staff></Score></museScore>";
        fs::write(&path, text).unwrap();
        let loaded = load_document(&path).unwrap();
        assert_eq!((loaded.save_path, loaded.score.metadata.title.as_str()), (None, "Song"));
        assert!(save_document(&path, &loaded.score).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
        let finale = dir.join("Song.musx").to_string_lossy().into_owned();
        assert!(save_document(&finale, &loaded.score).is_err() && !Path::new(&finale).exists());
        fs::write(dir.join("Old.MUS"), "ENIGMA").unwrap();
        let error = load_document(&dir.join("Old.MUS").to_string_lossy()).unwrap_err();
        assert!(error.contains("Finale 2012"), "{error}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn exports_get_their_extension_and_never_replace_unasked() {
        let dir = temp_dir("export");
        let score = Score::new_starter();
        let typed = dir.join("Op. 5").to_string_lossy().into_owned();
        for (format, extension, start) in [
            (ExportFormat::NoteWorthy, "nwctxt", &b"!NoteWorthyComposer(2.75)"[..]),
            (ExportFormat::Midi, "mid", b"MThd"),
        ] {
            let exported = export_document(&typed, &score, format).unwrap();
            assert_eq!(exported.path, format!("{typed}.{extension}"));
            assert!(fs::read(&exported.path).unwrap().starts_with(start));
            assert!(export_document(&typed, &score, format).is_err());
            // Picking the full name is a choice to replace it.
            assert!(export_document(&exported.path, &score, format).is_ok());
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn unknown_types_are_refused() {
        assert!(load_document("song.pdf").is_err());
        assert!(save_document("song.pdf", &Score::new_starter()).is_err());
    }
}
