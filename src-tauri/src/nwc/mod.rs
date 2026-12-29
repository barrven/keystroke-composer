//! NoteWorthy Composer import (`.nwctxt` and `.nwc`) and export (`.nwctxt`, see `export`).
//!
//! Every variant is first turned into the same list of [`records::Record`]s, using the names and
//! value syntax of the `.nwctxt` format, and `convert` then builds a `Score` from them:
//!
//! - `.nwctxt`: plain text, read by `text`.
//! - `.nwc` from 2.75: a binary header followed by a complete `.nwctxt` document.
//! - `.nwc` from 1.55 to 2.05: a real binary object stream, read by `binary`.
//!
//! `.nwc` files are usually wrapped in an `[NWZ]` header plus a zlib stream.

mod binary;
mod convert;
mod export;
mod records;
mod split;
mod text;

use std::borrow::Cow;
use std::io::Read;

use flate2::read::ZlibDecoder;

use crate::jumps::FlowMark;
use crate::model::Score;

pub use export::{export_nwctxt, NwcExport};

const COMPRESSED_MAGIC: &[u8] = b"[NWZ]\0";
const TEXT_MAGIC: &[u8] = b"!NoteWorthyComposer";
/// NoteWorthy's names for repeat directions.
const FLOW_STYLES: [(&str, FlowMark); 10] = [
    ("Coda", FlowMark::Coda),
    ("Segno", FlowMark::Segno),
    ("Fine", FlowMark::Fine),
    ("ToCoda", FlowMark::ToCoda),
    ("DaCapo", FlowMark::DaCapo),
    ("DCalCoda", FlowMark::DaCapoAlCoda),
    ("DCalFine", FlowMark::DaCapoAlFine),
    ("DalSegno", FlowMark::DalSegno),
    ("DSalCoda", FlowMark::DalSegnoAlCoda),
    ("DSalFine", FlowMark::DalSegnoAlFine),
];

/// Real files unpack to well under 1 MB; this only guards against corrupt or hostile input.
const MAX_UNPACKED_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct NwcImport {
    pub score: Score,
    /// Short phrases for what the score model could not hold, e.g. `"grace notes (12)"`.
    pub unsupported: Vec<String>,
}

/// Imports a `.nwctxt` or `.nwc` file, telling them apart by content.
pub fn import_nwc(bytes: &[u8]) -> Result<NwcImport, String> {
    let bytes = unpack(bytes)?;
    let records = if let Some(start) = find(&bytes, TEXT_MAGIC) {
        text::parse(&decode_text(&bytes[start..]))
    } else if bytes.starts_with(binary::MAGIC) {
        binary::parse(&bytes)?
    } else {
        return Err("This is not a NoteWorthy Composer file.".to_string());
    };
    convert::to_score(&records)
}

fn unpack(bytes: &[u8]) -> Result<Cow<'_, [u8]>, String> {
    let Some(compressed) = bytes.strip_prefix(COMPRESSED_MAGIC) else {
        return Ok(Cow::Borrowed(bytes));
    };
    let mut out = Vec::new();
    ZlibDecoder::new(compressed)
        .take(MAX_UNPACKED_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|e| format!("The NoteWorthy file is damaged and could not be unpacked: {e}"))?;
    if out.len() as u64 > MAX_UNPACKED_BYTES {
        return Err("The NoteWorthy file is too large to open.".to_string());
    }
    Ok(Cow::Owned(out))
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Decodes UTF-8, falling back to Windows-1252 (what older Western versions wrote).
fn decode_text(bytes: &[u8]) -> String {
    // Windows-1252 differs from Latin-1 only in 0x80..=0x9F.
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_string(),
        Err(_) => bytes
            .iter()
            .map(|&b| match b {
                0x80..=0x9F => HIGH[(b - 0x80) as usize],
                _ => b as char,
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests;
