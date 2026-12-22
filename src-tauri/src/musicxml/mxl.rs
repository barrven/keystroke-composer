use std::io::{Cursor, Read, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const CONTAINER_PATH: &str = "META-INF/container.xml";
const SCORE_PATH: &str = "score.musicxml";
/// Guards against zip bombs; real scores are far smaller.
const MAX_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;

/// Wraps MusicXML text in a compressed `.mxl` container.
pub fn pack_mxl(xml: &str) -> Result<Vec<u8>, String> {
    let container = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<container>\n  <rootfiles>\n    \
         <rootfile full-path=\"{SCORE_PATH}\" \
         media-type=\"application/vnd.recordare.musicxml+xml\"/>\n  </rootfiles>\n</container>\n"
    );
    let write = || -> zip::result::ZipResult<Vec<u8>> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let deflated = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        zip.start_file("mimetype", stored)?;
        zip.write_all(b"application/vnd.recordare.musicxml")?;
        zip.start_file(CONTAINER_PATH, deflated)?;
        zip.write_all(container.as_bytes())?;
        zip.start_file(SCORE_PATH, deflated)?;
        zip.write_all(xml.as_bytes())?;
        Ok(zip.finish()?.into_inner())
    };
    write().map_err(|e| format!("Could not compress the score: {e}"))
}

/// Returns the bytes of the main MusicXML document inside an `.mxl` container.
pub fn unpack_mxl(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut zip = ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| format!("Not a valid compressed MusicXML file: {e}"))?;
    let container = read_entry(&mut zip, CONTAINER_PATH)?;
    let container = String::from_utf8_lossy(&container);
    let doc = roxmltree::Document::parse(container.trim_start_matches('\u{feff}'))
        .map_err(|e| format!("Invalid container in compressed MusicXML file: {e}"))?;
    let path = doc
        .descendants()
        .find(|n| n.tag_name().name() == "rootfile")
        .and_then(|n| n.attribute("full-path"))
        .ok_or("The compressed MusicXML file does not name its score")?;
    read_entry(&mut zip, path)
}

fn read_entry(zip: &mut ZipArchive<Cursor<&[u8]>>, path: &str) -> Result<Vec<u8>, String> {
    let entry = zip
        .by_name(path)
        .map_err(|e| format!("Could not read {path} in the compressed MusicXML file: {e}"))?;
    let mut data = Vec::new();
    entry
        .take(MAX_UNPACKED_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("Could not read {path} in the compressed MusicXML file: {e}"))?;
    if data.len() as u64 > MAX_UNPACKED_BYTES {
        return Err("The compressed MusicXML file is too large to open".to_string());
    }
    Ok(data)
}
