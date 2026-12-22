#!/usr/bin/env python3
"""Builds src-tauri/assets/soundfont/fluidr3-gm-mono.sf3 from FluidR3_GM.sf2.

    pip install numpy soundfile
    python3 tools/build_soundfont.py FluidR3_GM.sf2 src-tauri/assets/soundfont/fluidr3-gm-mono.sf3

FluidR3_GM.sf2 (148 MB, MIT license) is in the Debian/Ubuntu package `fluid-soundfont-gm`.

What changes: only the 128 General MIDI instruments and the standard drum kit are kept, stereo
samples are reduced to their left channel, samples are compressed with Ogg Vorbis (the "SF3"
convention MuseScore uses), and modulators, which `rustysynth` ignores, are dropped. Instruments
that stop partway up the keyboard are extended, so that no note is silent.
"""

import io
import struct
import sys
from concurrent.futures import ProcessPoolExecutor

import numpy as np
import soundfile

QUALITY = 0.2  # libvorbis scale, 0 to 1
# Vorbis headers alone take about 4 kB, so very short samples stay as plain PCM.
SHORTEST_COMPRESSED = 6000

GEN_PAN, GEN_INSTRUMENT, GEN_KEY_RANGE, GEN_VEL_RANGE, GEN_SAMPLE = 17, 41, 43, 44, 53
# Key and velocity range, coarse and fine tuning.
SAME_IN_BOTH_CHANNELS = (GEN_KEY_RANGE, GEN_VEL_RANGE, 51, 52)
COMPRESSED = 0x10
DRUM_BANK = 128


def read_chunks(data, start, end):
    while start < end:
        name, size = struct.unpack_from("<4sI", data, start)
        if name == b"LIST":
            yield from read_chunks(data, start + 12, start + 8 + size)
        else:
            yield name, data[start + 8 : start + 8 + size]
        start += 8 + size + (size & 1)


def chunk(name, body):
    return struct.pack("<4sI", name, len(body)) + body + b"\0" * (len(body) & 1)


def encode(args):
    pcm, rate = args
    if len(pcm) < SHORTEST_COMPRESSED:
        return None
    out = io.BytesIO()
    with soundfile.SoundFile(
        out, "w", rate, 1, "VORBIS", format="OGG", compression_level=1 - QUALITY
    ) as f:
        for i in range(0, len(pcm), 65536):  # libsndfile can crash on very large writes
            f.write(pcm[i : i + 65536])
    decoded, _ = soundfile.read(io.BytesIO(out.getvalue()), dtype="int16")
    assert len(decoded) == len(pcm), "Vorbis changed the sample length"
    return out.getvalue()


def fill_key_gaps(zones):
    """Stretches the nearest zones over keys that no zone covers."""
    ranges = [g for zone in zones for g in zone if g[0] == GEN_KEY_RANGE]
    split = lambda g: (g[1] & 255, g[1] >> 8)
    covered = {key for g in ranges for key in range(split(g)[0], split(g)[1] + 1)}
    if any(GEN_SAMPLE in dict(z) and GEN_KEY_RANGE not in dict(z) for z in zones):
        return
    gaps = [key for key in range(128) if key not in covered]
    while gaps:
        first = last = gaps.pop(0)
        while gaps and gaps[0] == last + 1:
            last = gaps.pop(0)
        for g in ranges:
            low, high = split(g)
            if high == first - 1:
                g[1] = low | last << 8
            elif first == 0 and low == last + 1:
                g[1] = first | high << 8


def main(source, target):
    data = open(source, "rb").read()
    chunks = dict(read_chunks(data, 12, len(data)))
    records = lambda name, fmt: list(struct.iter_unpack(fmt, chunks[name]))
    presets = records(b"phdr", "<20sHHHIII")
    instruments = records(b"inst", "<20sH")
    samples = records(b"shdr", "<20sIIIIIBbHH")
    wave = np.frombuffer(chunks[b"smpl"], dtype="<i2")

    def zones(bags, gens, first, last):
        return [[list(g) for g in gens[bags[z][0] : bags[z + 1][0]]] for z in range(first, last)]

    pbag, pgen = records(b"pbag", "<HH"), records(b"pgen", "<HH")
    ibag, igen = records(b"ibag", "<HH"), records(b"igen", "<HH")

    new_instruments, instrument_ids = [], {}
    new_samples, sample_ids = [], {}

    def keep_sample(old):
        if old not in sample_ids:
            sample_ids[old] = len(new_samples)
            new_samples.append(samples[old])
        return sample_ids[old]

    def stereo_partners(all_zones):
        """Maps each right-channel zone to the left-channel zone that can stand in for it."""
        sides = {"L": {}, "R": {}}
        for index, zone in enumerate(all_zones):
            g = dict(zone)
            if GEN_SAMPLE not in g:
                continue
            name = samples[g[GEN_SAMPLE]][0].split(b"\0")[0].decode("latin1").rstrip(" )")
            pan = struct.unpack("<h", struct.pack("<H", g.get(GEN_PAN, 0)))[0]
            side = "L" if pan < 0 else "R" if pan > 0 else None
            if side and name.endswith(side):
                key = (name[:-1], *(g.get(k) for k in SAME_IN_BOTH_CHANNELS))
                sides[side].setdefault(key, index)
        return {right: sides["L"][k] for k, right in sides["R"].items() if k in sides["L"]}

    def keep_instrument(old, bank):
        if old in instrument_ids:
            return instrument_ids[old]
        all_zones = zones(ibag, igen, instruments[old][1], instruments[old + 1][1])
        dropped = stereo_partners(all_zones)
        kept = []
        for index, zone in enumerate(all_zones):
            if index in dropped:
                continue
            if index in dropped.values():
                # Overrides any pan from the global zone; the sample id must stay last.
                zone = [g for g in zone if g[0] != GEN_PAN]
                zone.insert(-1, [GEN_PAN, 0])
            if zone and zone[-1][0] == GEN_SAMPLE:
                zone[-1][1] = keep_sample(zone[-1][1])
            kept.append(zone)
        if bank != DRUM_BANK:
            fill_key_gaps(kept)
        instrument_ids[old] = len(new_instruments)
        new_instruments.append((instruments[old][0], kept))
        return instrument_ids[old]

    new_presets = []
    for i, p in enumerate(presets[:-1]):
        name, program, bank, first = p[:4]
        if bank != 0 and (bank, program) != (DRUM_BANK, 0):
            continue
        kept = []
        for zone in zones(pbag, pgen, first, presets[i + 1][3]):
            if zone and zone[-1][0] == GEN_INSTRUMENT:
                zone[-1][1] = keep_instrument(zone[-1][1], bank)
            kept.append(zone)
        new_presets.append((name, program, bank, kept))
    new_presets.sort(key=lambda p: (p[2], p[1]))

    pcm = [wave[s[1] : s[2]] for s in new_samples]
    with ProcessPoolExecutor() as pool:
        encoded = list(pool.map(encode, [(x, s[5]) for x, s in zip(pcm, new_samples)], chunksize=8))

    smpl, shdr = bytearray(), bytearray()
    for sample, raw, ogg in zip(new_samples, pcm, encoded):
        name, start, end, loop_start, loop_end, rate, pitch, correction, _, _ = sample
        smpl += b"\0" * (len(smpl) % 2)
        if ogg:
            # SF3: byte offsets into the chunk, and loop points relative to the sample.
            at = (len(smpl), len(smpl) + len(ogg), loop_start - start, loop_end - start)
            smpl += ogg
        else:
            base = len(smpl) // 2
            at = (base, base + len(raw), base + loop_start - start, base + loop_end - start)
            smpl += raw.tobytes() + bytes(92)
        kind = 1 | (COMPRESSED if ogg else 0)
        shdr += struct.pack("<20sIIIIIBbHH", name, *at, rate, pitch, correction, 0, kind)
    shdr += struct.pack("<20s26x", b"EOS")

    def pack_zones(owners):
        bags, gens, starts = bytearray(), bytearray(), []
        for owner in owners:
            starts.append(len(bags) // 4)
            for zone in owner[-1]:
                bags.extend(struct.pack("<HH", len(gens) // 4, 0))
                for g in zone:
                    gens.extend(struct.pack("<HH", *g))
        starts.append(len(bags) // 4)
        bags.extend(struct.pack("<HH", len(gens) // 4, 0))
        gens.extend(bytes(4))
        return bytes(bags), bytes(gens), starts

    pbags, pgens, pstart = pack_zones(new_presets)
    ibags, igens, istart = pack_zones(new_instruments)
    phdr = b"".join(
        struct.pack("<20sHHHIII", p[0], p[1], p[2], at, 0, 0, 0) for p, at in zip(new_presets, pstart)
    ) + struct.pack("<20sHHHIII", b"EOP", 0, 0, pstart[-1], 0, 0, 0)
    inst = b"".join(
        struct.pack("<20sH", i[0], at) for i, at in zip(new_instruments, istart)
    ) + struct.pack("<20sH", b"EOI", istart[-1])

    notice = b"Reduced from FluidR3 GM by Frank Wen, MIT license. See LICENSE.txt.\0"
    info = [
        chunk(b"ifil", struct.pack("<HH", 3, 0)),
        chunk(b"isng", b"EMU8000\0"),
        chunk(b"INAM", b"FluidR3 GM Mono (reduced)\0"),
        chunk(b"ICOP", b"Copyright (c) 2000-2002, 2008 Frank Wen\0"),
        chunk(b"ICMT", notice),
    ]
    pdta = [
        chunk(b"phdr", phdr), chunk(b"pbag", pbags), chunk(b"pmod", bytes(10)), chunk(b"pgen", pgens),
        chunk(b"inst", inst), chunk(b"ibag", ibags), chunk(b"imod", bytes(10)), chunk(b"igen", igens),
        chunk(b"shdr", bytes(shdr)),
    ]  # fmt: skip
    body = b"sfbk" + b"".join(
        chunk(b"LIST", kind + b"".join(parts))
        for kind, parts in ((b"INFO", info), (b"sdta", [chunk(b"smpl", bytes(smpl))]), (b"pdta", pdta))
    )
    with open(target, "wb") as f:
        f.write(chunk(b"RIFF", body))
    total = sum(len(x) for x in pcm) * 2
    print(f"{len(new_presets)} presets, {len(new_samples)} samples ({sum(map(bool, encoded))} compressed)")
    print(f"{total / 1e6:.1f} MB of samples -> {(len(body) + 8) / 1e6:.1f} MB")


if __name__ == "__main__":
    main(*sys.argv[1:3])
