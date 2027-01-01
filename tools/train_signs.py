#!/usr/bin/env python3
"""Trains src-tauri/omr/models/signs.onnx, which finds clefs and accidentals for the PDF import.

    pip install torch onnx numpy opencv-python-headless pillow fonttools
    python3 tools/train_signs.py <folder with fonts> src-tauri/omr/models/signs.onnx [minutes]

The folder holds the music fonts Bravura.otf, Leland.otf, Petaluma.otf and emmentaler-20.otf (in the
Debian/Ubuntu package `lilypond-data`). All are under the SIL Open Font License. Words are drawn
with the fonts in /usr/share/fonts.

It learns only from pictures that this script draws: random signs, notes, rests and words on a
staff, with the blur, noise and gaps of bad copies. Nobody's sheet music is used. The signs are
set closer, stranger and in rarer combinations than in real music, so that the network looks at
their shapes and not at what usually comes next. Half an hour on four cores is enough.

The size of the pictures and the order of the signs have to match src-tauri/omr/src/signs.rs.
"""

import glob
import math
import random
import sys
import time
from concurrent.futures import ProcessPoolExecutor
from functools import lru_cache

import cv2
import numpy as np
import torch
import torch.nn.functional as F
from fontTools.ttLib import TTFont
from PIL import Image, ImageDraw, ImageFont
from torch import nn

WIDTH, HEIGHT = 320, 144
UNIT = 10  # pixels between two staff lines
TOP_LINE = 52
STRIDE = 4  # pixels for each place that the network tells about
SIGNS = ["gClef", "fClef", "cClef", "flat", "sharp", "natural", "doubleSharp", "doubleFlat"]
ACCIDENTALS = SIGNS[3:]

SNIPPETS = 48_000
BATCH = 32
LEARNING_RATE = 3e-3

# --- Drawing ---------------------------------------------------------------------------------

ZOOM = 2  # drawn this much larger first
SPACE = UNIT * ZOOM

# SMuFL code points, and the names of the same glyphs in Emmentaler.
GLYPHS = {
    "gClef": (0xE050, "clefs.G"),
    "fClef": (0xE062, "clefs.F"),
    "cClef": (0xE05C, "clefs.C"),
    "flat": (0xE260, "accidentals.flat"),
    "natural": (0xE261, "accidentals.natural"),
    "sharp": (0xE262, "accidentals.sharp"),
    "doubleSharp": (0xE263, "accidentals.doublesharp"),
    "doubleFlat": (0xE264, "accidentals.flatflat"),
    "wholeHead": (0xE0A2, "noteheads.s0"),
    "halfHead": (0xE0A3, "noteheads.s1"),
    "blackHead": (0xE0A4, "noteheads.s2"),
    "flagUp": (0xE240, "flags.u3"),
    "flagDown": (0xE241, "flags.d3"),
    "commonTime": (0xE08A, "timesig.C44"),
    "cutTime": (0xE08B, "timesig.C22"),
    "rest1": (0xE4E3, "rests.0"),
    "rest2": (0xE4E4, "rests.1"),
    "rest4": (0xE4E5, "rests.2"),
    "rest8": (0xE4E6, "rests.3"),
    "rest16": (0xE4E7, "rests.4"),
}
DIGITS = "zero one two three four five six seven eight nine".split()
GLYPHS |= {str(i): (0xE080 + i, name) for i, name in enumerate(DIGITS)}
OLD_F_CLEF = 0xF406  # Bravura's French form
DYNAMICS = [0xE520, 0xE52B, 0xE52C, 0xE52D, 0xE522, 0xE52F, 0xE539, 0xE4C0, 0xE566, 0xE4A0, 0xE4AC]
WORDS = (
    "dolce|cresc.|dim.|Allegro|espressivo|Piano|mf|pp|Bb|C#m7|F#|Eb7|TROMB.|solo|3|1.|2.|ritard.|"
    "A|B|legato|Ah|glo - ry|Ab|15|a tempo|sub|bb|div."
).split("|")

MUSIC_FONTS = {"Bravura.otf": 4, "Leland.otf": 4, "emmentaler-20.otf": 4, "Petaluma.otf": 1}
CLEFS = {"G2": 4, "F4": 4, "C3": 3, "C4": 4, "C1": 0.3}
CLEF_SIGNS = {"G": "gClef", "F": "fClef", "C": "cClef"}
# Where the signs of a key signature are in the treble clef, in steps from the bottom line.
KEYS = {"sharp": [8, 5, 9, 6, 3, 7, 4], "flat": [4, 7, 3, 6, 2, 5, 1], "natural": []}
KEY_SHIFT = {"G2": 0, "F4": -2, "C3": -1, "C4": 1, "C1": -3}
SHARPS_IN_TENOR_CLEF = [2, 6, 3, 7, 4, 8, 5]
CHORDS = [[2], [3], [2, 4], [7], [3, 5], [1], [2, 4, 7], [3, 5, 7], [2, 5]]


class Fonts:
    def __init__(self, folder):
        self.paths = {name: f"{folder}/{name}" for name in MUSIC_FONTS}
        self.characters = {}
        for name, path in self.paths.items():
            codes = TTFont(path).getBestCmap()
            by_name = {glyph: code for code, glyph in codes.items()}
            if name.startswith("emmentaler"):
                found = {key: by_name.get(glyph) for key, (_, glyph) in GLYPHS.items()}
            else:
                found = {key: code for key, (code, _) in GLYPHS.items() if code in codes}
            self.characters[name] = {key: chr(code) for key, code in found.items() if code}
        names = glob.glob("/usr/share/fonts/**/*.[to]tf", recursive=True)
        self.for_words = [n for n in sorted(names) if "Emoji" not in n][:40]


@lru_cache(maxsize=None)
def font(path, size):
    return ImageFont.truetype(path, max(8, round(size)))


class Snippet:
    """A piece of a staff. Everything is measured in drawn pixels, heights in steps."""

    def __init__(self, fonts, seed):
        self.fonts = fonts
        self.random = random.Random(seed)
        self.image = Image.new("L", (WIDTH * ZOOM, HEIGHT * ZOOM), 0)
        self.draw = ImageDraw.Draw(self.image)
        self.signs = []  # number in SIGNS, x, y
        pick = self.random
        self.music = pick.choices(list(MUSIC_FONTS), list(MUSIC_FONTS.values()))[0]
        others = [name for name in MUSIC_FONTS if name != "Petaluma.otf"]
        self.clef_font = self.music if pick.random() < 0.8 else pick.choice(others)
        self.is_old = pick.random() < 0.22
        self.thin = pick.uniform(0.07, 0.17) * SPACE

    def between(self, low, high):
        """A random length in spaces."""
        return self.random.uniform(low, high) * SPACE

    def chance(self, share):
        return self.random.random() < share

    def y(self, step):
        return (TOP_LINE + 4 * UNIT) * ZOOM - step * SPACE / 2

    def box(self, x0, y0, x1, y1):
        self.draw.rectangle((x0, min(y0, y1), x1, max(y0, y1)), fill=255)

    def dot(self, x, y, radius):
        self.draw.ellipse((x - radius, y - radius, x + radius, y + radius), fill=255)

    def line(self, x0, y0, x1, y1, width):
        self.draw.line((x0, y0, x1, y1), fill=255, width=max(1, round(width)))

    def barline(self, x, width):
        self.line(x, self.y(8), x, self.y(0), width)

    def label(self, sign, x, step):
        self.signs.append((SIGNS.index(sign), x, self.y(step)))

    def glyph(self, name, x, step, size=1.0, music=None):
        """Draws it with its left edge at `x` and returns its width."""
        music = music or self.music
        if name not in self.fonts.characters[music]:
            music = "Bravura.otf"
        character = self.fonts.characters[music][name]
        return self.character(character, x, step, size, music, name if name in SIGNS else None)

    def character(self, character, x, step, size, music, sign):
        face = font(self.fonts.paths[music], 4 * SPACE * size)
        left, _, right, _ = face.getbbox(character, anchor="ls")
        self.draw.text((x - left, self.y(step)), character, font=face, fill=255, anchor="ls")
        if sign:
            self.label(sign, x + (right - left) / 2, step)
        return right - left

    def clef(self, x, clef, size=1.0):
        kind, step = CLEF_SIGNS[clef[0]], 2 * (int(clef[1]) - 1)
        if kind == "cClef" and (self.is_old or self.chance(0.1)):
            return self.old_c_clef(x, step, size)
        if kind == "fClef" and self.is_old and self.chance(0.3):
            return self.character(chr(OLD_F_CLEF), x, step, size, "Bravura.otf", kind)
        return self.glyph(kind, x, step, size, self.clef_font)

    def old_c_clef(self, x, step, size):
        """The C clef of old French prints, two square brackets, which no font has."""
        pick, unit, y, start = self.random, SPACE * size, self.y(step), x
        half = pick.uniform(1.85, 2.1) * unit
        thick = pick.uniform(0.35, 0.65) * unit
        thin = pick.uniform(0.1, 0.17) * unit
        self.box(x, y - half, x + thick, y + half)
        x += thick + pick.uniform(0.15, 0.35) * unit
        self.box(x, y - half * pick.uniform(0.9, 1), x + thin, y + half * pick.uniform(0.9, 1))
        width = pick.uniform(0.8, 1.15) * unit
        arm = pick.uniform(0.35, 0.6) * unit
        gap = pick.uniform(0.15, 0.42) * unit
        for side in (-1, 1):
            self.box(x, y + side * gap, x + width, y + side * (gap + arm))
            end, tip = x + width, y + side * half * pick.uniform(0.95, 1.3)
            self.box(end - thin, y + side * gap, end + thin * 0.3, tip)
            if self.chance(0.8):
                radius = pick.uniform(0.14, 0.25) * unit
                ball = end + radius * pick.uniform(0.8, 1.5)
                self.dot(ball, tip, radius)
                arc = (end - thin, tip - radius * 1.3, ball + radius, tip + radius * 1.3)
                self.draw.arc(arc, 180, 360, fill=255, width=max(1, int(thin)))
        self.label("cClef", (start + x + width) / 2, step)
        return x + width + 0.25 * unit - start

    def accidental(self, x, step, kind, size=1.0):
        if kind != "doubleFlat" or self.chance(0.5):
            return self.glyph(kind, x, step, size)
        # Two flats next to each other.
        before = len(self.signs)
        shift = self.glyph("flat", x, step, size) * self.random.uniform(0.7, 1.0)
        width = shift + self.glyph("flat", x + shift, step, size)
        del self.signs[before:]
        self.label("doubleFlat", x + width / 2, step)
        return width

    def key(self, x, clef, kind, count, drawn=None):
        steps = [step + KEY_SHIFT[clef] for step in KEYS[kind]]
        if clef == "C4" and kind == "sharp":
            steps = SHARPS_IN_TENOR_CLEF
        for step in steps[:count]:
            x += self.accidental(x, step, drawn or kind) + self.between(0, 0.22)
        return x


def draw(fonts, seed):
    """A random snippet, drawn cleanly."""
    s = Snippet(fonts, seed)
    pick, between, chance = s.random, s.between, s.chance
    x, left = between(-2, 3), 0
    clef = pick.choices(list(CLEFS), list(CLEFS.values()))[0]
    any_key = lambda: pick.choice(["flat", "sharp"])
    if chance(0.45):  # the start of a staff
        x = between(0.3, 3)
        left = x if chance(0.8) else 0
        if chance(0.4):
            s.line(x, s.y(8), x, s.y(0) + pick.choice([0, 0, 200]), s.thin * pick.uniform(1, 2))
        x += between(0.1, 1)
        x += s.clef(x, clef) + between(0.2, 1.1)
        if chance(0.15):
            x = s.key(x, clef, any_key(), pick.randint(1, 5), "natural")
        x = s.key(x, clef, any_key(), pick.randint(0, 7)) + between(0.3, 1.5)
        if chance(0.35):
            x = time_signature(s, x)
    for i in range(5):
        s.line(left, s.y(2 * i), WIDTH * ZOOM, s.y(2 * i), s.thin)

    density = pick.uniform(0.25, 3.2)
    notes = Notes(s, density)
    while x < (WIDTH + 5) * ZOOM:
        kind = pick.random()
        if kind < 0.09:
            s.barline(x, s.thin * pick.uniform(1, 2.2))
            if chance(0.15):
                x += 0.5 * SPACE
                s.barline(x, s.thin * pick.choice([1, 4]))
            x += between(0.5, 1.5)
            if chance(0.12):
                if chance(0.6):
                    x = s.key(x, clef, any_key(), pick.randint(1, 6), "natural")
                x = s.key(x, clef, any_key(), pick.randint(0, 7)) + 0.6 * SPACE
            if chance(0.25):
                x = time_signature(s, x)
        elif kind < 0.17:
            clef = pick.choice(["G2", "F4", "C3", "C4", "C4"])
            x += s.clef(x, clef, pick.uniform(0.62, 1)) + between(0.15, 1)
        elif kind < 0.24:
            rest = pick.choice(["rest1", "rest2", "rest4", "rest8", "rest16"])
            x += s.glyph(rest, x, 6 if rest == "rest1" else 4) + density * SPACE
        elif kind < 0.262:
            x = repeat_sign(s, x)
            if chance(0.5):
                x = s.key(x, clef, any_key(), pick.randint(1, 6)) + 0.5 * SPACE
        elif kind < 0.285:
            x = counted_bars(s, x)
        elif kind < 0.31:  # a rest of several bars
            width = between(3, 8)
            s.box(x, s.y(4.7), x + width, s.y(3.3))
            for end in (x, x + width):
                s.line(end, s.y(6), end, s.y(2), s.thin)
            s.glyph(pick.choice("123456789"), x + width / 2, 11)
            x += width + SPACE
        else:
            x = notes.draw(x)
    add_around(s)
    return s


def time_signature(s, x):
    """Two digits above each other look a little like a C clef, too."""
    if s.chance(0.15):
        return x + s.glyph(s.random.choice(["commonTime", "cutTime"]), x, 4) + s.between(0.3, 1.2)
    size = s.random.uniform(0.9, 1.1)
    upper = s.glyph(s.random.choice("23456789"), x, 6, size)
    lower = s.glyph(s.random.choice("2248"), x + s.between(-0.1, 0.1), 2, size)
    return x + max(upper, lower) + s.between(0.3, 1.2)


def counted_bars(s, x):
    """Some bars of rest as a large number between dashes: -9-, which is a little like an F clef."""
    digits = s.random.choice(["2", "3", "4", "5", "6", "7", "8", "9", "9", "10", "12"])
    dash, thick = s.between(0.5, 1), s.between(0.1, 0.2)
    y = s.y(4 + s.random.uniform(-0.3, 0.3))
    s.box(x, y - thick, x + dash, y + thick)
    x += dash + s.between(0, 0.3)
    start = x
    if s.fonts.for_words and s.chance(0.5):
        face = font(s.random.choice(s.fonts.for_words), s.between(3, 5))
        s.draw.text((x, s.y(4)), digits, font=face, fill=255, anchor="lm")
        x += face.getlength(digits)
    else:
        size = s.random.uniform(1, 1.8)
        for digit in digits:
            x += s.glyph(digit, x, 4 + s.random.uniform(-0.3, 0.3), size)
    if s.chance(0.5):  # a rest under it
        low = s.y(s.random.uniform(-0.5, 2))
        s.box(start, low, start + s.between(0.8, 1.3), low + s.between(0.25, 0.5))
    x += s.between(0, 0.3)
    s.box(x, y - thick, x + dash, y + thick)
    return x + dash + s.between(0.5, 3)


def repeat_sign(s, x):
    """Its thick line next to a thin one looks a little like a C clef."""
    thick, apart, radius = s.between(0.35, 0.6), s.between(0.3, 0.5), s.between(0.15, 0.25)

    def dots(x):
        for step in (3, 5):
            s.dot(x, s.y(step), radius)

    is_start = s.chance(0.5)
    if not is_start:
        dots(x)
        x += 0.5 * SPACE
        s.barline(x, s.thin * 1.3)
        x += apart
    s.box(x, s.y(8), x + thick, s.y(0))
    x += thick
    if is_start:
        x += apart
        s.barline(x, s.thin * 1.3)
        x += 0.5 * SPACE
        dots(x)
        x += 0.3 * SPACE
    return x + s.between(0.1, 1)


class Notes:
    def __init__(self, snippet, density):
        pick = snippet.random
        self.s = snippet
        self.density = density
        self.size = 1 if pick.random() < 0.88 else pick.uniform(0.62, 0.8)
        self.accidentals = pick.choice([0.08, 0.3, 0.6])
        self.chords = pick.choice([0.05, 0.2, 0.7])
        self.step = pick.randint(-1, 9)

    def draw(self, x):
        """Some notes, perhaps with a beam."""
        s, pick = self.s, self.s.random
        count = pick.choice([1, 1, 2, 3, 4, 4, 6])
        head = pick.choice(["halfHead", "wholeHead"]) if count == 1 and s.chance(0.4) else "blackHead"
        is_up = s.chance(0.5)
        size = self.size if s.chance(0.94) else 0.62
        stems = []
        for _ in range(count):
            self.step += pick.choice([-3, -2, -1, -1, 0, 1, 1, 2, 3])
            self.step = max(-6, min(16, self.step))
            steps = [self.step]
            if s.chance(self.chords):
                steps += [self.step + up for up in pick.choice(CHORDS) if self.step + up <= 17]
            x = self.draw_accidentals(x, steps, size)
            width = [s.glyph(head, x, step, size) for step in steps][-1]
            self.draw_around(x, width, steps, is_up)
            if head != "wholeHead":
                near, far = (min(steps), max(steps)) if is_up else (max(steps), min(steps))
                side = x + width - s.thin / 2 if is_up else x + s.thin / 2
                stems.append((side, s.y(near), s.y(far)))
            x += width + s.between(0.35, 1) * self.density
        if stems:
            self.draw_stems(stems, is_up, size)
        return x + s.between(0, 0.8) * self.density

    def draw_accidentals(self, x, steps, size):
        s, pick = self.s, self.s.random
        weights = [3, 3, 3, 1.1, 1.1]
        drawn = [(p, pick.choices(ACCIDENTALS, weights)[0]) for p in steps if s.chance(self.accidentals)]
        for i, (step, kind) in enumerate(drawn):
            width = s.accidental(x, step, kind, size)
            is_near = any(abs(step - other) < 6 for other, _ in drawn if other != step)
            if is_near or i == len(drawn) - 1:
                x += width + s.between(0.02, 0.3)
        return x + s.between(0, 0.15) if drawn else x

    def draw_around(self, x, width, steps, is_up):
        """Ledger lines, dots, staccato dots and accents."""
        s = self.s
        for step in steps:
            for line in [*range(-2, step - 1, -2), *range(10, step + 1, 2)]:
                reach = 0.35 * SPACE
                s.line(x - reach, s.y(line), x + width + reach, s.y(line), s.thin * 1.2)
        if s.chance(0.12):
            for step in steps:
                s.dot(x + width + 0.6 * SPACE, s.y(step | 1), 0.2 * SPACE)
        if s.chance(0.08):
            s.dot(x + width / 2, s.y(steps[0] - 2 if is_up else steps[-1] + 2), 0.18 * SPACE)
        if s.chance(0.05):
            y, high = s.y(max(steps) + 4), 0.4 * SPACE
            accent = (x, y - high, x + 1.3 * SPACE, y, x, y + high)
            s.draw.line(accent, fill=255, width=max(1, int(s.thin)))

    def draw_stems(self, stems, is_up, size):
        s, pick = self.s, self.s.random
        outward = -1 if is_up else 1
        length = 3.5 * SPACE * size
        if len(stems) == 1 or s.chance(0.25):
            for x, near, far in stems:
                end = far + outward * length
                s.line(x, near, x, end, s.thin)
                if s.chance(0.4):
                    flag = s.fonts.characters[s.music].get("flagUp" if is_up else "flagDown", "")
                    face = font(s.fonts.paths[s.music], 4 * SPACE * size)
                    s.draw.text((x - s.thin / 2, end), flag, font=face, fill=255, anchor="ls")
            return
        ends = [far for _, _, far in stems]
        end = (min(ends) if is_up else max(ends)) + outward * length * 0.8
        slope, first, last = pick.uniform(-0.1, 0.1), stems[0][0], stems[-1][0]
        for x, near, _ in stems:
            s.line(x, near, x, end + slope * (x - first), s.thin)
        for i in range(pick.choice([1, 1, 2, 3])):
            a = end - outward * i * 0.75 * SPACE
            b, thick = a + slope * (last - first), 0.5 * SPACE
            s.draw.polygon([(first, a), (last, b), (last, b + thick), (first, a + thick)], fill=255)


def add_around(s):
    """Slurs, words and dynamics."""
    pick = s.random
    for _ in range(pick.choice([0, 0, 1, 2])):
        x, width = pick.uniform(0, WIDTH * ZOOM), s.between(3, 15)
        y, high = s.y(pick.uniform(-4, 13)), s.between(0.4, 2) * pick.choice([-1, 1])
        points = [(x + width * t, y + high * 4 * t * (1 - t)) for t in np.linspace(0, 1, 24)]
        s.draw.line(points, fill=255, width=max(1, int(s.between(0.1, 0.25))))
    for _ in range(pick.choice([0, 0, 1, 1, 2]) if s.fonts.for_words else 0):
        y = pick.choice([pick.uniform(0, 24), pick.uniform(112, 140)]) * ZOOM
        face = font(pick.choice(s.fonts.for_words), s.between(1.5, 3))
        place = (pick.uniform(0, WIDTH * ZOOM), y)
        s.draw.text(place, pick.choice(WORDS), font=face, fill=255, anchor="lm")
    if s.chance(0.25):
        face = font(s.fonts.paths["Bravura.otf"], 4 * SPACE)
        place = (pick.uniform(0, WIDTH * ZOOM), s.y(pick.choice([-5, -7, 11, 12])))
        s.draw.text(place, chr(pick.choice(DYNAMICS)), font=face, fill=255, anchor="ls")


def copy_badly(snippet, seed):
    """Makes it look scanned. Returns black on white and the signs with their places."""
    rng = np.random.default_rng(seed)
    ink = np.asarray(snippet.image).astype(np.float32)
    # Not quite straight, and not quite the right size.
    wide, high = rng.uniform(0.9, 1.1), rng.uniform(0.95, 1.05)
    lean, turn, shift = rng.normal(0, 0.008), rng.normal(0, 0.004), rng.normal(0, 1.2)
    middle = TOP_LINE + 2 * UNIT
    place = [
        [wide / ZOOM, lean / ZOOM, -lean * middle],
        [turn / ZOOM, high / ZOOM, middle * (1 - high) + shift],
    ]
    place = np.array(place, np.float32)
    if rng.random() < 0.9:
        ink = cv2.GaussianBlur(ink, (0, 0), rng.uniform(0.5, 1.6))
    thickness = rng.random()
    if thickness < 0.15:
        ink = cv2.erode(ink, np.ones((2, 2)))
    elif thickness < 0.35:
        ink = cv2.dilate(ink, np.ones((2, 2) if rng.random() < 0.7 else (3, 3)))
    ink = cv2.warpAffine(ink, place, (WIDTH, HEIGHT), flags=cv2.INTER_LINEAR)

    coarse = rng.choice([1, 1, 0.75, 0.6, 0.5])
    if rng.random() < 0.55:  # only black and white
        zoom = rng.choice([1, 1.5, 2]) if coarse == 1 else coarse * 1.6
        ink = cv2.resize(ink, None, fx=zoom, fy=zoom)
        noise = rng.normal(0, 1, ink.shape).astype(np.float32)
        noise = cv2.GaussianBlur(noise, (0, 0), rng.uniform(0.5, 1.6))
        ink = ink + noise / noise.std() * rng.uniform(0, 45) > rng.uniform(70, 170)
        ink = cv2.resize(ink.astype(np.float32) * 255, (WIDTH, HEIGHT), interpolation=cv2.INTER_AREA)
    else:
        if coarse < 1:
            ink = cv2.resize(ink, None, fx=coarse, fy=coarse, interpolation=cv2.INTER_AREA)
            ink = cv2.resize(ink, (WIDTH, HEIGHT), interpolation=cv2.INTER_LINEAR)
        noise = rng.normal(0, 1, ink.shape) * rng.uniform(0, 14)
        ink = ink * rng.uniform(0.5, 1) + noise + rng.uniform(0, 40)
    if rng.random() < 0.2:  # specks and gaps
        for _ in range(rng.integers(5, 60)):
            x, y = rng.integers(0, WIDTH), rng.integers(0, HEIGHT)
            ink[y : y + rng.integers(1, 3), x : x + rng.integers(1, 9)] = rng.choice([0, 0, 255])
    signs = [(kind, *(place @ [x, y, 1])) for kind, x, y in snippet.signs]
    signs = [s for s in signs if 4 < s[1] < WIDTH - 4 and 2 < s[2] < HEIGHT - 2]
    return 255 - np.clip(ink, 0, 255).astype(np.uint8), signs


def make(task):
    folder, seeds = task
    fonts = Fonts(folder)
    return [copy_badly(draw(fonts, seed), seed) for seed in seeds]


# --- Network ---------------------------------------------------------------------------------


def convolution(inputs, outputs, stride=1):
    layer = nn.Conv2d(inputs, outputs, 3, stride, 1, bias=False)
    return nn.Sequential(layer, nn.BatchNorm2d(outputs), nn.ReLU())


class Residual(nn.Module):
    def __init__(self, size):
        super().__init__()
        last = nn.Conv2d(size, size, 3, 1, 1, bias=False)
        self.layers = nn.Sequential(convolution(size, size), last, nn.BatchNorm2d(size))

    def forward(self, x):
        return F.relu(x + self.layers(x))


class Network(nn.Module):
    """For each place the scores of all signs, and how far off their middle is across and down."""

    def __init__(self):
        super().__init__()
        self.fine = nn.Sequential(convolution(1, 16, 2), convolution(16, 32, 2), Residual(32))
        self.middle = nn.Sequential(convolution(32, 48, 2), Residual(48))
        self.coarse = nn.Sequential(convolution(48, 64, 2), Residual(64), Residual(64))
        self.to_middle = convolution(64 + 48, 48)
        self.to_fine = convolution(48 + 32, 32)
        self.out = nn.Sequential(convolution(32, 32), nn.Conv2d(32, len(SIGNS) + 2, 1))
        self.out[1].bias.data[: len(SIGNS)] = -4.5  # most places have no sign

    def forward(self, x):
        larger = lambda x: F.interpolate(x, scale_factor=2.0, mode="nearest")
        fine = self.fine(x)
        middle = self.middle(fine)
        middle = self.to_middle(torch.cat([larger(self.coarse(middle)), middle], 1))
        return self.out(self.to_fine(torch.cat([larger(middle), fine], 1)))


# --- Training --------------------------------------------------------------------------------


def wanted(batch):
    """Scores that fall off around the middle of each sign, the distances to it, and where they
    count."""
    rows, columns = HEIGHT // STRIDE, WIDTH // STRIDE
    scores = np.zeros((len(batch), len(SIGNS), rows, columns), np.float32)
    offsets = np.zeros((len(batch), 2, rows, columns), np.float32)
    counts = np.zeros((len(batch), 1, rows, columns), np.float32)
    for i, signs in enumerate(batch):
        for kind, x, y in signs:
            x, y = x / STRIDE - 0.5, y / STRIDE - 0.5
            for row in range(round(y) - 2, round(y) + 3):
                for column in range(round(x) - 2, round(x) + 3):
                    if not (0 <= row < rows and 0 <= column < columns):
                        continue
                    is_middle = (row, column) == (round(y), round(x))
                    far = (row - y) ** 2 + (column - x) ** 2
                    score = 1.0 if is_middle else math.exp(-far / (2 * 0.8**2))
                    scores[i, kind, row, column] = max(scores[i, kind, row, column], score)
                    if abs(row - round(y)) <= 1 and abs(column - round(x)) <= 1:
                        offsets[i, :, row, column] = x - column, y - row
                        counts[i, 0, row, column] = 1
    return torch.from_numpy(scores), torch.from_numpy(offsets), torch.from_numpy(counts)


def loss_of(result, scores, offsets, counts):
    found = torch.sigmoid(result[:, : len(SIGNS)]).clamp(1e-5, 1 - 1e-5)
    is_sign = scores >= 0.999
    missed = (1 - found) ** 2 * torch.log(found)
    invented = (1 - scores) ** 4 * found**2 * torch.log(1 - found)
    scored = -torch.where(is_sign, missed, invented).sum() / is_sign.sum().clamp(min=1)
    off = ((result[:, len(SIGNS) :] - offsets).abs() * counts).sum() / (counts.sum() + 1)
    return scored + off


def train(pictures, signs, minutes):
    network = Network().to(memory_format=torch.channels_last)
    optimizer = torch.optim.AdamW(network.parameters(), LEARNING_RATE, weight_decay=1e-4)
    start, steps, losses, order = time.time(), 0, [], []
    while (share := (time.time() - start) / 60 / minutes) < 1:
        if len(order) < BATCH:
            order = torch.randperm(len(pictures)).tolist()
        batch, order = order[:BATCH], order[BATCH:]
        rate = LEARNING_RATE * min(1, (steps + 1) / 100) * (0.5 + 0.5 * math.cos(math.pi * share))
        for group in optimizer.param_groups:
            group["lr"] = rate + 1e-5
        x = pictures[batch].float().unsqueeze(1)
        x = (x - x.mean((1, 2, 3), keepdim=True)) / (x.std((1, 2, 3), keepdim=True) + 1)
        result = network(x.to(memory_format=torch.channels_last))
        loss = loss_of(result, *wanted([signs[i] for i in batch]))
        optimizer.zero_grad()
        loss.backward()
        nn.utils.clip_grad_norm_(network.parameters(), 5)
        optimizer.step()
        steps += 1
        losses.append(loss.item())
        if steps % 200 == 0:
            print(f"{steps} steps, {share:.0%} of the time, loss {np.mean(losses[-200:]):.3f}", flush=True)
    return network.eval()


def main():
    folder, output = sys.argv[1:3]
    minutes = float(sys.argv[3]) if len(sys.argv) > 3 else 30
    count = int(sys.argv[4]) if len(sys.argv) > 4 else SNIPPETS
    with ProcessPoolExecutor() as workers:
        tasks = [(folder, range(i, min(i + 500, count))) for i in range(0, count, 500)]
        made = [snippet for part in workers.map(make, tasks) for snippet in part]
    pictures = torch.from_numpy(np.stack([picture for picture, _ in made]))
    network = train(pictures, [signs for _, signs in made], minutes)
    torch.onnx.export(
        network,
        torch.zeros(1, 1, HEIGHT, 1280),
        output,
        input_names=["x"],
        output_names=["y"],
        dynamic_axes={"x": {3: "width"}, "y": {3: "width"}},
        opset_version=17,
        dynamo=False,
    )


if __name__ == "__main__":
    main()
