# Keystroke Composer — Technical Specification & Architecture

**Keystroke Composer** is a lightweight, keyboard-driven desktop sheet music composition and engraving application inspired by the speed and simplicity of NoteWorthy Composer. Built in **Rust** and **Tauri v2**, it targets instant startup (sub-200ms), minimal disk footprint (under 15 MB binary + SoundFont), and sub-millisecond input latency without touching a mouse.

---

## 1. Core Architectural Philosophy

To outperform heavy notation suites (MuseScore, Sibelius, Finale), the system strictly separates **data, layout, rendering, and audio**:

* **Rust Core (`src-tauri`):** Owns the canonical score AST, undo/redo command stack, file parsers/exporters (`.ksc`, `.nwc`, `.nwctxt`, `.musicxml`, `.mxl`, `.mid`), spatial layout engine, and real-time SoundFont audio engine.
* **Thin Frontend (`HTML5 Canvas` + `SMuFL`):** Uses zero heavy UI frameworks (Vanilla TypeScript or lightweight reactive primitives) rendering directly to a hardware-accelerated 2D `<canvas>` using the **Bravura** SMuFL music font.
* **Zero-Copy / Binary IPC:** Score state mutations happen in Rust; the backend streams only dirty-region layout primitives (glyph IDs + X/Y coordinates) to the frontend canvas, avoiding JSON serialization overhead on large scores.

---

## 2. Technology Stack & Crates

| Layer | Technology / Crate | Purpose & Justification |
| :--- | :--- | :--- |
| **App Shell** | **Tauri v2** | Uses native OS WebViews (WebView2 / WebKit) instead of bundling Chromium, keeping installer size ~5–8 MB. |
| **Music Font** | **SMuFL (Bravura)** | Industry-standard glyph layout metrics (`bravura_metadata.json` baked into Rust at compile time via `include_bytes!`). |
| **MusicXML** | `musicxml` (or `quick-xml`) | Full import/export support for uncompressed `.musicxml` and zipped `.mxl` files. |
| **NWC Parser** | Custom Rust parser + `flate2` | Parses `.nwctxt` (plain text) and binary `.nwc` (zlib-compressed v1.5–v2.75) streams into the native AST. |
| **MIDI Synthesis** | `rustysynth` + `cpal` | Pure-Rust, zero-external-C-dependency SoundFont2 (`.sf2`) synthesizer paired with cross-platform low-latency audio output (`cpal`). |
| **MIDI I/O** | `midly` + `midir` | Standard MIDI File (`.mid`) export/import plus live USB MIDI keyboard step-entry support. |

---

## 3. Canonical Data Model (Rust AST)

Inspired by NoteWorthy's stream-based staff architecture—which makes linear cursor navigation and keyboard editing blazingly fast—each staff stores an ordered sequence of **Staff Items** rather than deeply nested measure trees:

```rust
pub struct Score {
    pub metadata: ScoreMetadata, // Title, composer, copyright, page margins
    pub staves: Vec<Staff>,
    pub tempo_map: TempoMap,
}

pub struct Staff {
    pub name: String,
    pub instrument: MidiPatch,   // Bank, Program, Channel, Volume, Pan
    pub transposition: i8,       // Semitones (e.g., -2 for Bb Trombone/Trumpet)
    pub items: Vec<StaffItem>,   // Linear stream of musical events
}

pub enum StaffItem {
    Clef(ClefType),              // Treble, Bass, Alto, Tenor, Percussion
    KeySignature(i8),            // -7 (Cb) to +7 (C#)
    TimeSignature(u8, u8),       // Numerator, Denominator (plus compound flags)
    Barline(BarlineType),        // Single, Double, RepeatStart, RepeatEnd, Final
    Note(NoteEvent),             // Pitch, duration, dots, accidental, tie, slur, articulation
    Chord(Vec<NoteEvent>),       // Stacked simultaneous pitches sharing stem/duration
    Rest(Duration),
    Dynamic(DynamicMarking),     // ppp to fff, hairpin start/end
    Tempo(u16),                  // BPM
    Text(String),                // Lyrics, rehearsal marks, performance cues
}
```

*Why a linear stream?* Inserting a note, deleting a barline, or shifting rhythms left/right operates like a gap-buffer or piece-table text editor—keeping cursor movement and undo/redo deterministic and instant.

---

## 4. NoteWorthy-Style Keyboard Input Engine

The editor operates around a **persistent staff cursor** (showing horizontal time position and vertical diatonic staff line/space) with zero modal dialogs required during composition:

### Navigation & Pitch Selection
* **`Up` / `Down` Arrows:** Move cursor vertically by one diatonic staff step (line/space).
* **`Left` / `Right` Arrows:** Step horizontally through existing items; `Ctrl + Left/Right` jumps by measure.
* **`PageUp` / `PageDown`:** Switch active staff up/down.
* **`Enter`:** Insert a note at the current cursor pitch and selected duration (auditioning the pitch immediately via `rustysynth`).
* **`Ctrl + Enter`:** Add a notehead to the current position to build a **chord**.
* **`Spacebar`:** Insert a rest of the currently selected duration.
* **`Tab`:** Insert a barline.

### Duration, Modifiers & Articulations (Single Keystrokes)
* **Duration Keys:** `1` (Whole), `2` (Half), `3` (Quarter), `4` (Eighth), `5` (Sixteenth), `6` (Thirty-second).
* **Rhythm Modifiers:** `.` (Dotted), `Ctrl + .` (Double-dotted), `3` / `T` (Triplet toggle).
* **Accidentals:** `7` (Sharp `#`), `8` (Flat `b`), `9` (Natural), `0` (Double Sharp/Flat cycle).
* **Connections & Articulations:** `;` (Tie), `/` (Slur), `'` (Staccato), `>` (Accent), `_` (Tenuto).
* **Playback Audition:** `F5` (Play from beginning), `Shift + F5` (Play from cursor), `Esc` (Stop playback).

---

## 5. File Format Import & Export Pipeline

All external formats translate into and out of the canonical `Score` struct via lossless-as-possible adapters:

1. **Default Format:** scores are saved as MusicXML (`.musicxml`); see `STATUS.md`. The native `.ksc` below remains supported.
   **Native Format (`.ksc`):** Compact, versioned binary format (`bincode` or `postcard` + `zstd`) or human-readable UTF-8 text format for instant load/save and Git friendliness.
2. **NoteWorthy Composer (`.nwctxt` & `.nwc`):**
   * **Phase 1 (`.nwctxt`):** Plain-text line-by-line parser (`!NoteWorthyComposer(2.75)` tokens like `|Note|Dur:4th|Pos:0`). Fast to implement and 100% round-trip exportable.
   * **Phase 2 (`.nwc` binary):** Decompress zlib payload (`[NWZ]` header) and map binary opcodes to the same token stream.
3. **MusicXML (`.musicxml` & `.mxl`):**
   * Convert linear `StaffItem` streams into measure-grouped `ScorePartwise` structures on export, and flatten measures back into linear streams on import.
4. **Standard MIDI (`.mid`):**
   * Export with accurate tempo maps, track names, GM program changes, and dynamic velocity scaling (`ppp` = 25 to `fff` = 120).

---

## 6. NoteWorthy Composer (`.nwctxt` & `.nwc`) Format & Parser Specification

NoteWorthy Composer uses two tightly coupled formats: **`.nwctxt`** (a line-oriented plain-text serialization introduced in NWC 2.x) and **`.nwc`** (the legacy binary format, optionally wrapped in a Zlib `[NWZ]` container). Building the Rust importer/exporter around `.nwctxt` first—and translating binary `.nwc` records into the same intermediate token stream—provides unified parsing logic.

### 6.1 `.nwctxt` Plain-Text Format Structure

An `.nwctxt` file is a UTF-8 or Windows-1252 line-delimited stream where every musical object or metadata header occupies a single line starting with `!` (file headers/footers) or `|` (score items).

```text
!NoteWorthyComposer(2.75)
|Editor|ActiveStaff:1|CaretIndex:12|SelectIndex:0|CaretPos:0
|SongInfo|Title:"Brass Fanfare"|Author:"Arranger"|Copyright1:""|Copyright2:""
|PgSetup|StaffSize:16|Zoom:4|TitlePage:Y|JustifyVertically:Y|PrintSystemSepMark:N|ExtendLastSystem:N|DurationPadding:Y|PageNumbers:0|StaffLabels:FirstSystem|BarNumbers:Circled|StartingBar:1
|Font|Style:StaffItalic|Typeface:"Times New Roman"|Size:10|Bold:N|Italic:Y|CharSet:0
|AddStaff|Name:"Trombone 1"|Label:"Tbn. 1"|Group:"Brass"
|StaffProperties|EndingBar:Section Close|Visible:Y|BoundaryTop:12|BoundaryBottom:12|Lines:5|Color:Default
|StaffInstrument|Name:"Trombone"|Patch:57|Trans:0|DynVel:10,30,45,60,75,92,108,127
|Clef|Type:Bass
|Key|Signature:Bb,Eb|Tonic:Bb
|TimeSig|Signature:4/4
|Tempo|Base:Quarter|Tempo:120|Pos:6|Visibility:Never
|Dynamic|Style:f|Pos:-7
|Note|Dur:4th|Pos:0|Opts:Stem=Up,Beam=First
|Note|Dur:4th|Pos:2|Opts:Stem=Up,Beam=End
|Chord|Dur:Half|Pos:-3,0,2|Opts:Stem=Up
|Rest|Dur:4th
|Bar
!NoteWorthyComposer-End
```

#### Key Structural Rules in `.nwctxt`
* **Stream-Order Scoping:** `|AddStaff` switches the parser's active target staff. Every subsequent `|Clef`, `|Note`, `|Rest`, and `|Bar` appends to that staff until the next `|AddStaff` line.
* **Pipe-Delimited Key-Value Pairs:** Fields are separated by `|`, with `Key:Value` syntax. Strings are double-quoted (`"..."`), and escaped quotes/newlines inside text objects use `\n`, `\r`, `\"`, and `\\`.
* **Diatonic `Pos` Coordinate System:** Note vertical positions (`Pos`) are signed integers representing diatonic steps relative to the **center line (line 3) of the current clef** (`0` = center line; `+1` = space above; `-1` = space below):
  * *Bass Clef:* `Pos:0` = D3 (`MIDI 50`)
  * *Treble Clef:* `Pos:0` = B4 (`MIDI 71`)
  * *Alto Clef:* `Pos:0` = C4 (`MIDI 60`)
  * *Tenor Clef:* `Pos:0` = A3 (`MIDI 57`)
* **Compound Duration & Options (`Dur` & `Opts`):**
  * `Dur` is comma-delimited: e.g., `Dur:4th,Dotted,Triplet=First,Slur`.
  * `Opts` is comma-delimited `Key=Value` flags: e.g., `Opts:Stem=Up,Beam=First,Muted`.
* **Accidentals & Ties Attached to Position:** Inside `Pos`, accidentals precede the integer: `#0` (sharp), `b-2` (flat), `n1` (natural), `x3` (double sharp), `v-1` (double flat). Tied notes append `^` (e.g., `Pos:0^` or `Pos:#2^`).

### 6.2 Binary `.nwc` File Format Structure

Binary `.nwc` files (versions `1.50` through `2.75`) come in two outer wrappers:

1. **Compressed (`[NWZ]`):** Starts with the 6-byte magic header `[NWZ]\0` (`5B 4E 57 5A 5D 00`), followed immediately by a standard **RFC 1950 Zlib** compressed stream. Decompressing via `flate2::read::ZlibDecoder` yields the uncompressed `[NoteWorthy ArtWare]` binary payload.
2. **Uncompressed (`[NoteWorthy ArtWare]`):** Starts directly with the raw binary header.

> **Corrections from real files** (`src-tauri/src/nwc/binary.rs` is the reference; the sketch and table below are approximate):
> - `2.75` files hold a complete embedded `.nwctxt` document after the header, not an object stream.
> - The magic is `[NoteWorthy ArtWare]\0\0\0[NoteWorthy Composer]\0`, then the version.
> - Vertical positions have the opposite sign to `.nwctxt`, MIDI patches are stored one higher, and the stored object count is two higher than the real one.
> - From `1.70` every object has a color/visibility byte after its opcode.
> - Barline styles include local repeats, and `2.05` inserts two broken styles at `2` and `3`.

#### Binary Layout Overview
```text
┌──────────────────────────────────────────────────────────┐
│ Optional [NWZ]\0 Header (6 bytes) -> Zlib Payload        │
├──────────────────────────────────────────────────────────┤
│ File Header:                                             │
│   Magic: "[NoteWorthy ArtWare]\0\0\0" (23 bytes)          │
│   Format Version: u16 LE (e.g., 0x024B = v2.75)          │
│   Registered User / Company strings (null-terminated)    │
├──────────────────────────────────────────────────────────┤
│ Song Metadata & Page Setup:                              │
│   Title, Author, Lyricist, Copyright1, Copyright2 (NUL)  │
│   Margins, Staff Size, Measure Numbering, Font Table     │
├──────────────────────────────────────────────────────────┤
│ Staff Loop (count: u8 / u16 LE):                         │
│   Staff Header (Name, Label, Group, MIDI Patch, Channel) │
│   Token Count (u16 LE)                                   │
│   ┌────────────────────────────────────────────────────┐ │
│   │ Staff Object Stream (repeated Token Count times):  │ │
│   │   [Opcode: u16 LE] [Flags/Bytes per Opcode spec]   │ │
│   └────────────────────────────────────────────────────┘ │
└──────────────────────────────────────────────────────────┘
```

#### Common Binary Object Opcodes (v2.x)
Each staff item begins with a 2-byte (`u16` little-endian) object type ID:

| Opcode (`u16`) | Object Type | Payload Layout Highlights |
| :--- | :--- | :--- |
| `0x0000` | **Clef** | Clef type byte (`0`=Treble, `1`=Bass, `2`=Alto, `3`=Tenor), octave shift (`0`, `OctaveUp`, `OctaveDown`) |
| `0x0001` | **KeySignature** | Bitmask for flat keys (`u8`), bitmask for sharp keys (`u8`) |
| `0x0002` | **Barline** | Style (`0`=Single, `1`=Double, `2`=SectionOpen, `3`=SectionClose, `4`=MasterRepeatOpen, `5`=MasterRepeatClose, `6`=Transparent), repeat count (`u8`) |
| `0x0003` | **Ending** | Bitmask of ending numbers (`1`–`8`) |
| `0x0004` | **Instrument** | Patch (`u8`), Bank (`u16`), Velocity dynamics table (`[u8; 8]`) |
| `0x0005` | **TimeSignature** | Beat count (`u8`), beat value exponent (`0`=Whole, `1`=Half, `2`=Quarter, `3`=Eighth, `4`=16th, `5`=32nd), display style (`Standard`, `Common`, `AllaBreve`) |
| `0x0006` | **Tempo** | Vertical pos (`i8`), placement (`u8`), base note (`u8`), BPM (`u16 LE`), optional text string |
| `0x0007` | **Dynamic** | Vertical pos (`i8`), placement (`u8`), style (`0`=`ppp` .. `7`=`fff`), override velocity/volume |
| `0x0008` | **Note** | Duration exponent (`u8`), data bitfield (`u16`: dots, stem dir, beam state, tie, slur, staccato, accent), vertical `Pos` (`i8`), accidental (`u8`) |
| `0x0009` | **Rest** | Duration exponent (`u8`), data bitfield (`u16`), vertical offset (`i8`) |
| `0x000A` | **NoteChord** | Stem/beam header + child note count (`u8`) + array of Note payloads |
| `0x000B` | **SustainPedal** | Vertical pos (`i8`), placement, status (`Down` / `Up`) |
| `0x000C` | **Flow** | Style (`Coda`, `Segno`, `Fine`, `ToCoda`, `DaCapo`, `DalSegno`, etc.) |
| `0x000D` | **MPC** | MIDI Controller change (`Controller: u8`, `Value: u8`) |
| `0x000E` | **TempoVariance** | Fermata, Accelerando, Ritardando, Breath Mark |
| `0x000F` | **DynamicVariance** | Crescendo, Diminuendo, Sforzando |
| `0x0010` | **PerformanceStyle** | *Ad Lib*, *Animato*, *Cantabile*, *Dolce*, *Espressivo*, *Legato*, *Marcato*, etc. |
| `0x0011` | **Text** | Vertical pos (`i8`), placement, font index (`u8`), null-terminated text |
| `0x0012` | **RestChord** | Rest duration + simultaneous note list (for polyphonic single-staff writing) |

### 6.3 Rust Parser & Diatonic Pitch Resolution Reference

Normalize both `.nwctxt` and `.nwc` into a shared intermediate token representation (`NwcRecord<'a>`) before resolving diatonic positions into concrete MIDI pitches:

```rust
use std::collections::HashMap;
use std::io::Read;
use flate2::read::ZlibDecoder;

#[derive(Debug, Clone)]
pub struct NwcRecord<'a> {
    pub kind: &'a str,
    pub fields: HashMap<&'a str, &'a str>,
}

/// Transparently decompresses [NWZ] binary files or reads raw bytes.
pub fn unpack_nwc_bytes(raw: &[u8]) -> Result<Vec<u8>, std::io::Error> {
    if raw.starts_with(b"[NWZ]\0") {
        let mut decoder = ZlibDecoder::new(&raw[6..]);
        let mut out = Vec::with_capacity(raw.len() * 4);
        decoder.read_to_end(&mut out)?;
        Ok(out)
    } else {
        Ok(raw.to_vec())
    }
}

/// Zero-copy line parser for .nwctxt records: `|Note|Dur:4th|Pos:#0^`
pub fn parse_nwctxt_line(line: &str) -> Option<NwcRecord<'_>> {
    let trimmed = line.trim();
    if !trimmed.starts_with('|') {
        return None;
    }
    let mut parts = trimmed[1..].split('|');
    let kind = parts.next()?;
    let mut fields = HashMap::new();

    for part in parts {
        if let Some((k, v)) = part.split_once(':') {
            fields.insert(k, v.trim_matches('"'));
        } else {
            fields.insert(part, "");
        }
    }
    Some(NwcRecord { kind, fields })
}

#[derive(Copy, Clone, Debug)]
pub enum NwcClef {
    Treble,
    Bass,
    Alto,
    Tenor,
}

impl NwcClef {
    /// Returns the diatonic step (C0 = 0) of the center staff line (Pos = 0).
    pub fn center_diatonic_step(self) -> i32 {
        match self {
            NwcClef::Treble => 4 * 7 + 6, // B4 (4 octaves * 7 steps + B=6)
            NwcClef::Bass   => 3 * 7 + 1, // D3
            NwcClef::Alto   => 4 * 7 + 0, // C4
            NwcClef::Tenor  => 3 * 7 + 5, // A3
        }
    }
}

pub struct StaffPitchState {
    pub clef: NwcClef,
    pub key_accidentals: [i8; 7],           // C, D, E, F, G, A, B (-1, 0, +1)
    pub measure_accidentals: [Option<i8>; 7], // Reset on every `|Bar`
}

impl StaffPitchState {
    pub fn reset_measure(&mut self) {
        self.measure_accidentals = [None; 7];
    }

    /// Converts NWC `Pos` + optional explicit accidental into a MIDI note number.
    pub fn resolve_midi(&mut self, pos: i32, explicit_acc: Option<i8>) -> u8 {
        const SEMITONES: [i32; 7] = [0, 2, 4, 5, 7, 9, 11]; // C D E F G A B
        let abs_step = self.clef.center_diatonic_step() + pos;
        let octave = abs_step.div_euclid(7);
        let step_idx = abs_step.rem_euclid(7) as usize;

        if let Some(acc) = explicit_acc {
            self.measure_accidentals[step_idx] = Some(acc);
        }

        let active_acc = self.measure_accidentals[step_idx]
            .unwrap_or(self.key_accidentals[step_idx]);

        let midi = (octave + 1) * 12 + SEMITONES[step_idx] + (active_acc as i32);
        midi.clamp(0, 127) as u8
    }
}
```

### 6.4 Subtle NWC Edge Cases
* **`RestChord` Objects:** NoteWorthy allows a single staff to hold a rest and a note simultaneously at the same horizontal slot (for two-voice polyphony on one staff). Map `RestChord` into a polyphonic voice layer or simultaneous `StaffItem` group so rhythms don't drift out of bar sync.
* **Ties Across Barlines:** When a note has `^` (`Pos:0^`), its tied partner in the next measure inherits the active accidental from the previous measure even after `reset_measure()` runs—track active tied pitches in a `HashMap<i32, i8>` keyed by `abs_step` until the tie chain terminates.
* **Implicit `Pos` on Chords:** In `Pos:-3,0,#2`, the comma-separated list is ordered bottom-to-top, and each entry carries its own accidental and tie (`^`) suffix independently.
* **Legacy Version Differences (`< v2.00`):** Binary `.nwc` files from NWC 1.55–1.75 pack note durations and flags into 1-byte fields instead of 2-byte fields; branch on the 2-byte header version (`0x014B` vs `0x0200+`) right after reading the magic string.

---

## 7. Low-Latency Audio & Playback Engine

* **Bundled SoundFont:** Ship a curated, lightweight General MIDI SoundFont (~3–6 MB, such as *TimGM6mb.sf2* or a custom compressed `.sf2` with strong brass, woodwind, string, and piano samples) plus support for loading user-supplied `.sf2` files.
* **Lock-Free Audio Thread:** `cpal` runs on a dedicated real-time audio thread pulling PCM frames from `rustysynth`. Playback control commands (`Play`, `Seek`, `NotePreview`, `MuteStaff`, `SoloStaff`) communicate via a lock-free ring buffer (`rtrb` or `crossbeam-channel`).
* **Visual Playhead Sync:** The audio thread publishes the current playback tick to an `AtomicU64`, allowing the frontend `requestAnimationFrame` loop to smoothly scroll and highlight active notes at 60/120 FPS with zero IPC bottleneck.

---

## 8. Binary Size & Performance Budget

Configure `src-tauri/Cargo.toml` for maximum runtime speed and minimal footprint:

```toml
[profile.release]
opt-level = 3          # Prioritize runtime rendering & audio DSP speed
lto = "fat"            # Whole-program link-time optimization
codegen-units = 1      # Maximum LLVM optimization
panic = "abort"        # Strip unwinding tables
strip = true           # Strip debug symbols
```

* **Target Cold Startup:** < 150 ms to interactive canvas.
* **Target Idle RAM:** < 45 MB (including WebView process).
* **Target Installer Footprint:** < 12 MB (app binary + Bravura SMuFL font + default `.sf2` SoundFont).

---

## 9. Phased Implementation Roadmap

1. **Milestone 1 — Core Canvas & Keyboard Entry:** Tauri v2 shell, `Score` AST, Bravura SMuFL glyph renderer on HTML5 Canvas, full NoteWorthy keyboard navigation/entry, and native `.ksc` save/load.
2. **Milestone 2 — SoundFont Audio Engine:** Integrate `rustysynth` + `cpal` for live note auditioning on entry, full score playback, staff mute/solo, and live playhead tracking.
3. **Milestone 3 — NoteWorthy Interoperability:** Complete `.nwctxt` importer/exporter, followed by binary `.nwc` decompression and opcode parsing.
4. **Milestone 4 — MusicXML & MIDI Interop:** Full `.musicxml` / `.mxl` import/export, `.mid` export, and high-DPI PDF/SVG print engraving.