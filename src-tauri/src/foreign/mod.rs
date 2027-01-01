//! Opening files of other notation programs, by converting them to MusicXML.
//!
//! Each format is first read into a [`piece::Piece`], which is then written as MusicXML and read
//! by `musicxml::import_converted`. That way, building staves, voices, slurs and accidentals is
//! the same for all of them.
//!
//! - Finale 2014 to 27 (`.musx`): zipped, scrambled and packed XML. See `finale`.
//! - MuseScore 2 to 4 (`.mscz`, `.mscx`): XML, by itself or zipped. See `musescore`.

mod finale;
mod musescore;
mod piece;

use std::io::{Cursor, Read};

use roxmltree::Node;
use zip::ZipArchive;

use crate::musicxml::{import_converted, MusicXmlImport};
use piece::{Losses, Piece};

/// Guards against zip bombs; real scores are far smaller.
const MAX_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;

/// Opens a MuseScore file, zipped or not.
pub fn import_musescore(bytes: &[u8]) -> Result<MusicXmlImport, String> {
    let mut losses = Losses::default();
    let piece = musescore::read(bytes, &mut losses)?;
    convert(&piece, losses)
}

/// Opens a Finale file (`.musx`).
pub fn import_finale(bytes: &[u8]) -> Result<MusicXmlImport, String> {
    let mut losses = Losses::default();
    let piece = finale::read(bytes, &mut losses)?;
    convert(&piece, losses)
}

fn convert(piece: &Piece, mut losses: Losses) -> Result<MusicXmlImport, String> {
    let mut import = import_converted(&piece::to_musicxml(piece, &mut losses))?;
    let mut unsupported = losses.phrases();
    unsupported.append(&mut import.unsupported);
    import.unsupported = unsupported;
    Ok(import)
}

type Zip<'a> = ZipArchive<Cursor<&'a [u8]>>;

fn read_entry(zip: &mut Zip, name: &str) -> Result<Vec<u8>, String> {
    let entry = zip.by_name(name).map_err(|e| format!("Could not read {name} in the file: {e}"))?;
    let mut data = Vec::new();
    entry
        .take(MAX_UNPACKED_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|e| format!("Could not read {name} in the file: {e}"))?;
    if data.len() as u64 > MAX_UNPACKED_BYTES {
        return Err("The file is too large to open".to_string());
    }
    Ok(data)
}

fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    node.children().find(|n| n.has_tag_name(name))
}

fn children<'a: 'i, 'i>(node: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    node.children().filter(move |n| n.has_tag_name(name))
}

/// The trimmed text of a child, if there is one.
fn value<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    child(node, name).map(|n| n.text().unwrap_or_default().trim())
}

#[cfg(test)]
mod tests;
