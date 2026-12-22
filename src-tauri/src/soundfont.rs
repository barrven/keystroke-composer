//! A small built-in piano-like SoundFont, synthesized at startup.
//!
//! It means the app always makes sound with no bundled binary asset or third-party license.
//! It has one preset, which `rustysynth` falls back to for every MIDI program.

use std::f64::consts::TAU;

const SAMPLE_RATE: f64 = 44_100.0;
/// Length of the struck part of each sample before it settles into its loop.
const STRIKE_SECONDS: f64 = 1.2;
const LOWEST_ROOT: u8 = 24;
const HIGHEST_ROOT: u8 = 96;
/// Semitones between sampled notes.
const ROOT_SPACING: u8 = 6;
/// Zero samples the SF2 format requires after each sample.
const SAMPLE_PADDING: usize = 46;

// SF2 generator ids
const GEN_REVERB_SEND: u16 = 16;
const GEN_VOL_DECAY: u16 = 36;
const GEN_VOL_SUSTAIN: u16 = 37;
const GEN_VOL_RELEASE: u16 = 38;
const GEN_KEY_TO_VOL_DECAY: u16 = 40;
const GEN_INSTRUMENT: u16 = 41;
const GEN_KEY_RANGE: u16 = 43;
const GEN_SAMPLE_ID: u16 = 53;
const GEN_SAMPLE_MODES: u16 = 54;

struct StruckString {
    pcm: Vec<i16>,
    loop_start: usize,
    loop_end: usize,
    sample_rate: u32,
}

/// Additive synthesis of a struck string: higher partials are quieter and die away faster.
fn synthesize(root: u8) -> StruckString {
    let freq = 440.0 * 2f64.powf((root as f64 - 69.0) / 12.0);
    // A whole number of samples per period makes the loop seamless; the sample rate absorbs
    // the rounding so the pitch stays exact.
    let period = (SAMPLE_RATE / freq).round() as usize;
    let sample_rate = freq * period as f64;
    let loop_start = (STRIKE_SECONDS * sample_rate) as usize / period * period;
    let loop_end = loop_start + period * (64 / period + 1);
    let len = loop_end + 8; // the format wants a few valid samples past the loop

    let mut mix = vec![0f64; len];
    for h in 1..=24u32 {
        let h = h as f64;
        if h * freq > 10_000.0 {
            break;
        }
        // Strike point one-eighth along the string, as on a real piano, thins every 8th partial.
        let level = (0.15 + (h * TAU / 16.0).sin().abs()) / h.powf(1.35);
        let decay = (1.8 / (1.0 + 0.45 * (h - 1.0))) * (261.6 / freq).powf(0.35);
        let step = TAU * h / period as f64;
        let fade = (-1.0 / (decay * sample_rate)).exp();
        let mut amp = level;
        for (i, out) in mix.iter_mut().enumerate() {
            *out += amp * (step * (i % period) as f64).sin();
            if i < loop_start {
                amp *= fade;
            }
        }
    }

    let peak = mix.iter().fold(1e-9f64, |m, v| m.max(v.abs()));
    StruckString {
        pcm: mix.iter().map(|v| (v / peak * 26_000.0) as i16).collect(),
        loop_start,
        loop_end,
        sample_rate: sample_rate.round() as u32,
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

fn name20(name: &str) -> [u8; 20] {
    let mut out = [0; 20];
    out[..name.len()].copy_from_slice(name.as_bytes());
    out
}

fn put(out: &mut Vec<u8>, values: &[u16]) {
    values.iter().for_each(|v| out.extend_from_slice(&v.to_le_bytes()));
}

fn timecents(seconds: f64) -> u16 {
    (1200.0 * seconds.log2()).round() as i16 as u16
}

/// Builds the complete `.sf2` file in memory.
pub fn built_in_soundfont() -> Vec<u8> {
    let mut wave: Vec<i16> = Vec::new();
    let (mut shdr, mut ibag, mut igen) = (Vec::new(), Vec::new(), Vec::new());
    let mut generators = 0u16;

    let roots = (LOWEST_ROOT..=HIGHEST_ROOT).step_by(ROOT_SPACING as usize);
    for (index, root) in roots.enumerate() {
        let sample = synthesize(root);
        let start = wave.len();
        wave.extend_from_slice(&sample.pcm);

        shdr.extend_from_slice(&name20(&format!("Strike {root}")));
        for v in [
            start,
            wave.len(),
            start + sample.loop_start,
            start + sample.loop_end,
            sample.sample_rate as usize,
        ] {
            shdr.extend_from_slice(&(v as u32).to_le_bytes());
        }
        shdr.extend_from_slice(&[root, 0]);
        put(&mut shdr, &[0, 1]); // no linked sample, mono
        wave.extend_from_slice(&[0; SAMPLE_PADDING]);

        let half = ROOT_SPACING / 2;
        let low = if root == LOWEST_ROOT { 0 } else { root - half };
        let high = if root == HIGHEST_ROOT { 127 } else { root + half - 1 };
        let zone = [
            (GEN_KEY_RANGE, u16::from_le_bytes([low, high])), // must come first
            (GEN_REVERB_SEND, 120),
            (GEN_VOL_DECAY, timecents(14.0)),
            (GEN_VOL_SUSTAIN, 1000),
            (GEN_VOL_RELEASE, timecents(0.35)),
            (GEN_KEY_TO_VOL_DECAY, 40), // higher notes ring for less time
            (GEN_SAMPLE_MODES, 1),
            (GEN_SAMPLE_ID, index as u16), // must come last
        ];
        put(&mut ibag, &[generators, 0]);
        for (id, amount) in zone {
            put(&mut igen, &[id, amount]);
        }
        generators += zone.len() as u16;
    }
    let zones = (ibag.len() / 4) as u16;

    // Every table ends with a terminator record.
    shdr.extend_from_slice(&name20("EOS"));
    shdr.extend_from_slice(&[0; 26]);
    put(&mut ibag, &[generators, 0]);
    put(&mut igen, &[0, 0]);

    let mut inst = name20("Built-in Piano").to_vec();
    put(&mut inst, &[0]);
    inst.extend_from_slice(&name20("EOI"));
    put(&mut inst, &[zones]);

    let mut phdr = Vec::new();
    for (name, bag) in [("Built-in Piano", 0u16), ("EOP", 1)] {
        phdr.extend_from_slice(&name20(name));
        put(&mut phdr, &[0, 0, bag]); // program, bank, first zone
        phdr.extend_from_slice(&[0; 12]);
    }
    let (mut pbag, mut pgen) = (Vec::new(), Vec::new());
    put(&mut pbag, &[0, 0, 1, 0]);
    put(&mut pgen, &[GEN_INSTRUMENT, 0, 0, 0]);

    let pcm: Vec<u8> = wave.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut body = b"sfbk".to_vec();
    body.extend(list(
        b"INFO",
        &[
            chunk(b"ifil", &[2, 0, 1, 0]),
            chunk(b"isng", b"EMU8000\0"),
            chunk(b"INAM", b"Keystroke Composer Built-in\0"),
        ],
    ));
    body.extend(list(b"sdta", &[chunk(b"smpl", &pcm)]));
    body.extend(list(
        b"pdta",
        &[
            chunk(b"phdr", &phdr),
            chunk(b"pbag", &pbag),
            chunk(b"pmod", &[0; 10]),
            chunk(b"pgen", &pgen),
            chunk(b"inst", &inst),
            chunk(b"ibag", &ibag),
            chunk(b"imod", &[0; 10]),
            chunk(b"igen", &igen),
            chunk(b"shdr", &shdr),
        ],
    ));
    chunk(b"RIFF", &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_soundfont_loads_and_covers_every_key() {
        let bytes = built_in_soundfont();
        let font = rustysynth::SoundFont::new(&mut bytes.as_slice()).expect("valid sf2");
        let regions = font.get_instruments()[0].get_regions();
        for key in 0..128 {
            let matches = regions.iter().filter(|r| r.contains(key, 80)).count();
            assert_eq!(matches, 1, "key {key}");
        }
    }

    #[test]
    fn loops_are_seamless() {
        for root in [24, 60, 96] {
            let s = synthesize(root);
            for i in 0..8 {
                let (a, b) = (s.pcm[s.loop_start + i] as i32, s.pcm[s.loop_end + i] as i32);
                assert!((a - b).abs() <= 1, "root {root}: {a} vs {b}");
            }
        }
    }
}
