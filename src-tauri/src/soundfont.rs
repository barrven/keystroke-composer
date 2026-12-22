//! The bundled General MIDI sounds: a compressed SoundFont that is unpacked one instrument at a
//! time, so the app starts fast and only keeps the instruments a score uses in memory.
//!
//! The file follows the SF3 convention (SF2 with Ogg Vorbis samples). `rustysynth` reads plain SF2
//! only, so [`Bank::sf2_with`] writes one that holds just the wanted presets. The file is made by
//! `tools/build_soundfont.py`.

use std::collections::{BTreeSet, HashMap};
use std::thread;

use lewton::inside_ogg::OggStreamReader;

static BUNDLED: &[u8] = include_bytes!("../assets/soundfont/fluidr3-gm-mono.sf3");

/// Bank number of drum kits, as SoundFonts store them.
pub const DRUM_BANK: u16 = 128;

const GEN_INSTRUMENT: u16 = 41;
const GEN_SAMPLE_ID: u16 = 53;
const COMPRESSED: u16 = 0x10;
/// Zero samples the SF2 format requires after each sample.
const SAMPLE_PADDING: usize = 46;

const PRESET_RECORD: usize = 38;
const INSTRUMENT_RECORD: usize = 22;
const SAMPLE_RECORD: usize = 46;

/// One of the bundled sounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sound {
    /// A General MIDI program, 0 to 127.
    Program(u8),
    Drums,
}

impl Sound {
    /// What the bundled font plays for a bank and program. It has no bank variations.
    pub fn from_bank(bank: u16, program: u8) -> Self {
        if bank >= DRUM_BANK {
            Sound::Drums
        } else {
            Sound::Program(program.min(127))
        }
    }

    fn preset(self) -> (u16, u16) {
        match self {
            Sound::Program(program) => (0, program as u16),
            Sound::Drums => (DRUM_BANK, 0),
        }
    }
}

/// The parts of a SoundFont file, still compressed.
pub struct Bank<'a> {
    chunks: HashMap<[u8; 4], &'a [u8]>,
}

fn u16_at(data: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([data[at], data[at + 1]])
}

fn u32_at(data: &[u8], at: usize) -> usize {
    u32::from_le_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize
}

fn collect_chunks<'a>(mut data: &'a [u8], out: &mut HashMap<[u8; 4], &'a [u8]>) {
    while data.len() >= 8 {
        let id = [data[0], data[1], data[2], data[3]];
        let end = (8 + u32_at(data, 4)).min(data.len());
        let body = &data[8..end];
        if &id == b"LIST" && body.len() >= 4 {
            collect_chunks(&body[4..], out);
        } else {
            out.insert(id, body);
        }
        data = &data[(end + end % 2).min(data.len())..];
    }
}

fn chunk(id: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 9);
    out.extend_from_slice(id);
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend_from_slice(body);
    if body.len() % 2 == 1 {
        out.push(0);
    }
    out
}

fn list(kind: &[u8; 4], chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut body = kind.to_vec();
    chunks.iter().for_each(|c| body.extend_from_slice(c));
    chunk(b"LIST", &body)
}

/// New numbers for the records that are kept, in the order they were first needed.
#[derive(Default)]
struct Renumbered {
    old: Vec<usize>,
}

impl Renumbered {
    fn keep(&mut self, old: usize) -> u16 {
        let index = self.old.iter().position(|&o| o == old).unwrap_or_else(|| {
            self.old.push(old);
            self.old.len() - 1
        });
        index as u16
    }
}

/// Zone tables (`pbag`/`pgen` or `ibag`/`igen`) being written.
#[derive(Default)]
struct Zones {
    bags: Vec<u8>,
    gens: Vec<u8>,
}

impl Zones {
    fn count(&self) -> u16 {
        (self.bags.len() / 4) as u16
    }

    fn start_zone(&mut self) {
        let first = (self.gens.len() / 4) as u16;
        self.bags.extend_from_slice(&first.to_le_bytes());
        self.bags.extend_from_slice(&[0, 0]);
    }

    /// Copies zones `range`, renumbering what the generator `link` points to.
    fn copy(
        &mut self,
        bags: &[u8],
        gens: &[u8],
        range: std::ops::Range<usize>,
        link: u16,
        targets: &mut Renumbered,
    ) {
        for zone in range {
            self.start_zone();
            for g in u16_at(bags, zone * 4) as usize..u16_at(bags, zone * 4 + 4) as usize {
                let (id, mut amount) = (u16_at(gens, g * 4), u16_at(gens, g * 4 + 2));
                if id == link {
                    amount = targets.keep(amount as usize);
                }
                self.gens.extend_from_slice(&id.to_le_bytes());
                self.gens.extend_from_slice(&amount.to_le_bytes());
            }
        }
    }

    fn finish(&mut self) {
        self.start_zone();
        self.gens.extend_from_slice(&[0; 4]);
    }
}

struct Sample {
    pcm: Vec<i16>,
    /// Relative to the start of the sample.
    loop_start: usize,
    loop_end: usize,
}

fn decode_vorbis(ogg: &[u8]) -> Result<Vec<i16>, String> {
    let fail = |e| format!("Could not unpack an instrument sound: {e}");
    let mut reader = OggStreamReader::new(std::io::Cursor::new(ogg)).map_err(fail)?;
    let mut pcm = Vec::new();
    while let Some(packet) = reader.read_dec_packet_itl().map_err(fail)? {
        pcm.extend_from_slice(&packet);
    }
    Ok(pcm)
}

impl Bank<'static> {
    pub fn bundled() -> Self {
        Self::parse(BUNDLED)
    }
}

impl<'a> Bank<'a> {
    fn parse(file: &'a [u8]) -> Self {
        let mut chunks = HashMap::new();
        collect_chunks(file.get(12..).unwrap_or_default(), &mut chunks);
        Self { chunks }
    }

    fn table(&self, id: &[u8; 4]) -> &'a [u8] {
        self.chunks.get(id).copied().unwrap_or_default()
    }

    fn sample(&self, index: usize) -> Result<Sample, String> {
        let header = &self.table(b"shdr")[index * SAMPLE_RECORD..][..SAMPLE_RECORD];
        let [start, end, loop_start, loop_end] = [20, 24, 28, 32].map(|at| u32_at(header, at));
        let smpl = self.table(b"smpl");
        if u16_at(header, 44) & COMPRESSED != 0 {
            // Byte offsets, and loop points that are already relative.
            return Ok(Sample {
                pcm: decode_vorbis(&smpl[start..end])?,
                loop_start,
                loop_end,
            });
        }
        Ok(Sample {
            pcm: smpl[start * 2..end * 2]
                .chunks_exact(2)
                .map(|b| i16::from_le_bytes([b[0], b[1]]))
                .collect(),
            loop_start: loop_start - start,
            loop_end: loop_end - start,
        })
    }

    /// Unpacks samples on all cores; a full orchestra has several hundred.
    fn samples(&self, indices: &[usize]) -> Result<Vec<Sample>, String> {
        let workers = thread::available_parallelism().map_or(1, |n| n.get());
        thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|w| {
                    scope.spawn(move || {
                        let mine = indices.iter().skip(w).step_by(workers);
                        mine.map(|&i| self.sample(i)).collect::<Vec<_>>()
                    })
                })
                .collect();
            let mut parts = Vec::new();
            for handle in handles {
                let part = handle
                    .join()
                    .map_err(|_| "Could not unpack the instrument sounds".to_string())?;
                parts.push(part.into_iter());
            }
            (0..indices.len())
                .map(|i| parts[i % workers].next().expect("one result per sample"))
                .collect()
        })
    }

    /// Writes an uncompressed `.sf2` file holding only `sounds`.
    pub fn sf2_with(&self, sounds: &BTreeSet<Sound>) -> Result<Vec<u8>, String> {
        let presets = self.table(b"phdr");
        let instruments = self.table(b"inst");
        let mut used_instruments = Renumbered::default();
        let mut used_samples = Renumbered::default();

        let mut phdr = Vec::new();
        let mut preset_zones = Zones::default();
        for (i, record) in presets.chunks_exact(PRESET_RECORD).enumerate() {
            let is_last = (i + 1) * PRESET_RECORD == presets.len();
            let id = (u16_at(record, 22), u16_at(record, 20));
            if !is_last && !sounds.iter().any(|s| s.preset() == id) {
                continue;
            }
            let mut record = record.to_vec();
            let first = u16_at(&record, 24) as usize;
            record[24..26].copy_from_slice(&preset_zones.count().to_le_bytes());
            phdr.extend_from_slice(&record);
            if !is_last {
                let end = u16_at(presets, (i + 1) * PRESET_RECORD + 24) as usize;
                preset_zones.copy(
                    self.table(b"pbag"),
                    self.table(b"pgen"),
                    first..end,
                    GEN_INSTRUMENT,
                    &mut used_instruments,
                );
            }
        }
        preset_zones.finish();

        let mut inst = Vec::new();
        let mut instrument_zones = Zones::default();
        let last = instruments.len() / INSTRUMENT_RECORD - 1;
        for &i in used_instruments.old.iter().chain([&last]) {
            let at = i * INSTRUMENT_RECORD;
            inst.extend_from_slice(&instruments[at..at + 20]);
            inst.extend_from_slice(&instrument_zones.count().to_le_bytes());
            if i != last {
                let first = u16_at(instruments, at + 20) as usize;
                let end = u16_at(instruments, at + INSTRUMENT_RECORD + 20) as usize;
                instrument_zones.copy(
                    self.table(b"ibag"),
                    self.table(b"igen"),
                    first..end,
                    GEN_SAMPLE_ID,
                    &mut used_samples,
                );
            }
        }
        instrument_zones.finish();

        let mut smpl: Vec<u8> = Vec::new();
        let mut shdr = Vec::new();
        let headers = self.table(b"shdr");
        for (&i, sample) in used_samples.old.iter().zip(self.samples(&used_samples.old)?) {
            let mut header = headers[i * SAMPLE_RECORD..][..SAMPLE_RECORD].to_vec();
            let start = smpl.len() / 2;
            let points = [0, sample.pcm.len(), sample.loop_start, sample.loop_end];
            for (at, point) in [20, 24, 28, 32].into_iter().zip(points) {
                header[at..at + 4].copy_from_slice(&((start + point) as u32).to_le_bytes());
            }
            header[44..46].copy_from_slice(&1u16.to_le_bytes()); // plain mono
            shdr.extend_from_slice(&header);
            smpl.extend(sample.pcm.iter().flat_map(|s| s.to_le_bytes()));
            smpl.extend_from_slice(&[0; SAMPLE_PADDING * 2]);
        }
        shdr.extend_from_slice(&headers[headers.len() - SAMPLE_RECORD..]);

        let no_modulators = [0; 10];
        let mut body = b"sfbk".to_vec();
        body.extend(list(
            b"INFO",
            &[
                chunk(b"ifil", &[2, 0, 1, 0]),
                chunk(b"isng", b"EMU8000\0"),
                chunk(b"INAM", self.table(b"INAM")),
            ],
        ));
        body.extend(list(b"sdta", &[chunk(b"smpl", &smpl)]));
        drop(smpl);
        body.extend(list(
            b"pdta",
            &[
                chunk(b"phdr", &phdr),
                chunk(b"pbag", &preset_zones.bags),
                chunk(b"pmod", &no_modulators),
                chunk(b"pgen", &preset_zones.gens),
                chunk(b"inst", &inst),
                chunk(b"ibag", &instrument_zones.bags),
                chunk(b"imod", &no_modulators),
                chunk(b"igen", &instrument_zones.gens),
                chunk(b"shdr", &shdr),
            ],
        ));
        Ok(chunk(b"RIFF", &body))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustysynth::SoundFont;

    fn load(sounds: &[Sound]) -> SoundFont {
        let bytes = Bank::bundled()
            .sf2_with(&sounds.iter().copied().collect())
            .expect("unpacked");
        SoundFont::new(&mut bytes.as_slice()).expect("valid sf2")
    }

    #[test]
    fn unpacks_only_the_wanted_sounds() {
        let font = load(&[Sound::Program(56), Sound::Drums]);
        let ids: Vec<_> = font
            .get_presets()
            .iter()
            .map(|p| (p.get_bank_number(), p.get_patch_number()))
            .collect();
        assert_eq!(ids, vec![(0, 56), (128, 0)]);
        assert!(font.get_wave_data().len() < load(&[Sound::Drums]).get_wave_data().len() * 2);
    }

    #[test]
    fn every_general_midi_sound_covers_every_key() {
        let all: Vec<Sound> = (0..128).map(Sound::Program).chain([Sound::Drums]).collect();
        let font = load(&all);
        assert_eq!(font.get_presets().len(), all.len());
        let (instruments, wave) = (font.get_instruments(), font.get_wave_data());
        for preset in font.get_presets() {
            // The drum kit has nothing below or above these keys.
            let drums = preset.get_bank_number() == 128;
            for key in if drums { 35..=81 } else { 0..=127 } {
                let mut regions = preset
                    .get_regions()
                    .iter()
                    .filter(|r| r.contains(key, 80))
                    .flat_map(|r| instruments[r.get_instrument_id()].get_regions())
                    .filter(|r| r.contains(key, 80));
                let sounding = regions.any(|r| {
                    let range = r.get_sample_start() as usize..r.get_sample_end() as usize;
                    wave[range].iter().any(|v| v.abs() > 500)
                });
                assert!(sounding, "{} is silent at key {key}", preset.get_name());
            }
        }
    }
}
