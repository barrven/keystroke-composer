//! Opens sheet music from PDF files. The reading is done by the `omr` crate, which has its own
//! license (`omr/LICENSE.md`): only call it here, and keep its code out of the app's.

use std::fs;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;

use omr::models::Models;
pub use omr::Progress;

use crate::document::LoadedDocument;
use crate::musicxml::import_musicxml;

/// The largest file that is read, so that a wrong one can't fill the memory.
const LARGEST_FILE: u64 = 500_000_000;

/// Reads a PDF file with the networks in `models`. `progress` returns whether to go on; `None`
/// means that it told to stop.
pub fn load_pdf(
    path: &Path,
    models: &Path,
    progress: impl FnMut(Progress) -> bool,
) -> Result<Option<LoadedDocument>, String> {
    let could_not_read = |e| format!("Could not read the file: {e}");
    if fs::metadata(path).map_err(could_not_read)?.len() > LARGEST_FILE {
        return Err("This PDF file is too large".to_string());
    }
    let bytes = fs::read(path).map_err(could_not_read)?;
    // A damaged file may be more than the PDF library can take. The open score must survive that.
    let read = catch_unwind(AssertUnwindSafe(|| {
        let models = Models::load(models)?;
        omr::read_pdf(bytes, &models, progress)
    }));
    let xml = match read {
        Ok(Ok(xml)) => xml,
        Ok(Err(omr::Error::Canceled)) => return Ok(None),
        Ok(Err(error)) => return Err(error.to_string()),
        Err(_) => return Err("This PDF file could not be read".to_string()),
    };
    let import = import_musicxml(xml.as_bytes())?;
    let mut score = import.score;
    if score.metadata.title.is_empty() {
        score.metadata.title =
            path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    }
    Ok(Some(LoadedDocument {
        score,
        save_path: None,
        unsupported: import.unsupported,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Voice;

    fn folder() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("omr")
    }

    #[test]
    fn a_hymn_opens_as_a_new_score() {
        let file = folder().join("tests/amazing-grace.pdf");
        let loaded = load_pdf(&file, &folder().join("models"), |_| true).unwrap().unwrap();
        assert_eq!(loaded.score.metadata.title, "Amazing Grace");
        assert_eq!(loaded.score.metadata.lyricist, "John Newton, 1779");
        assert_eq!(loaded.unsupported, Vec::<String>::new());
        assert_eq!(loaded.save_path, None, "Save must not replace the PDF file");
        assert_eq!(loaded.score.staves[0].name, "Staff 1");
        let mut staves = loaded.score.staves.iter().filter(|staff| staff.voice == Voice::Top);
        assert!(staves.all(|staff| staff.items.len() > 40));
    }

    #[test]
    fn rehearsal_marks_come_along_and_addresses_are_not_lyrics() {
        let file = folder().join("tests/rehearsal-marks.pdf");
        let loaded = load_pdf(&file, &folder().join("models"), |_| true).unwrap().unwrap();
        let marks: Vec<(usize, String)> = crate::rehearsal::of(&loaded.score).into_iter().collect();
        assert_eq!(marks, [(2, "A".to_string()), (6, "B".to_string())]);
        assert_eq!(loaded.unsupported, Vec::<String>::new());
        let saved = serde_json::to_string(&loaded.score).unwrap();
        assert!(saved.contains("12 Example Road, Sampletown, Somewhere 10994"), "as one text");
    }

    #[test]
    fn players_get_staves_for_their_instruments() {
        // Two pages with the same title, one for each player.
        let file = folder().join("tests/two-parts.pdf");
        let loaded = load_pdf(&file, &folder().join("models"), |_| true).unwrap().unwrap();
        let staves = loaded.score.staves.iter();
        let staves: Vec<_> = staves.map(|s| (s.name.as_str(), s.instrument.program, s.transposition)).collect();
        assert_eq!(staves, [("Trumpet in B♭", 56, -2), ("Horn in F", 60, -7)]);
        assert_eq!(loaded.unsupported, Vec::<String>::new());
    }

    #[test]
    fn problems_are_explained() {
        let hymn = folder().join("tests/amazing-grace.pdf");
        assert_eq!(load_pdf(&hymn, &folder().join("models"), |_| false), Ok(None));
        let error = load_pdf(&hymn, &folder().join("no models"), |_| true).unwrap_err();
        assert!(error.contains("segmentation.onnx"), "{error}");
        let error = load_pdf(&folder().join("LICENSE.md"), &folder().join("models"), |_| true);
        assert_eq!(error, Err("This is not a valid PDF file.".to_string()));
    }
}
