#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 Brett Smith <xbcsmith@gmail.com>
# SPDX-License-Identifier: Apache-2.0
"""Synthesize placeholder sound effects and music as 16-bit mono WAV files.

Standard library only and seeded, so reruns produce identical files.

Usage:
    python3 scripts/generate_audio.py [output_dir]
"""

import math
import random
import sys
import wave
import zlib
from array import array
from pathlib import Path

RATE = 22050
DEFAULT_OUT = Path(__file__).resolve().parent.parent / "data/test_campaign/assets/audio"


def silence(seconds):
    return [0.0] * int(RATE * seconds)


def mix(buf, sound, at=0.0, gain=1.0, wrap=False):
    """Add `sound` into `buf` at `at` seconds; `wrap` folds tails for looping."""
    start = int(RATE * at)
    for i, sample in enumerate(sound):
        j = start + i
        if j >= len(buf):
            if not wrap:
                break
            j %= len(buf)
        buf[j] += sample * gain


def envelope(samples, attack, decay):
    """Linear attack then exponential decay (`decay` = time constant, seconds)."""
    a = max(1, int(RATE * attack))
    fade = int(RATE * 0.005)
    n = len(samples)
    return [
        s
        * min(1.0, i / a)
        * math.exp(-max(0, i - a) / (RATE * decay))
        * min(1.0, (n - i) / fade)
        for i, s in enumerate(samples)
    ]


def tone(f0, seconds, f1=None, shape="sine", vibrato=0.0):
    """Oscillator with an exponential pitch sweep from `f0` to `f1`."""
    f1 = f1 or f0
    n = int(RATE * seconds)
    phase = 0.0
    out = []
    for i in range(n):
        freq = f0 * (f1 / f0) ** (i / n)
        freq *= 1.0 + vibrato * math.sin(2 * math.pi * 5.5 * i / RATE)
        phase = (phase + freq / RATE) % 1.0
        if shape == "saw":
            out.append(2.0 * phase - 1.0)
        elif shape == "square":
            out.append(1.0 if phase < 0.5 else -1.0)
        elif shape == "triangle":
            out.append(4.0 * abs(phase - 0.5) - 1.0)
        else:
            out.append(math.sin(2 * math.pi * phase))
    return out


def noise(seconds):
    return [random.uniform(-1.0, 1.0) for _ in range(int(RATE * seconds))]


def lowpass(samples, f0, f1=None):
    f1 = f1 or f0
    n = len(samples)
    y = 0.0
    out = []
    for i, s in enumerate(samples):
        cutoff = f0 * (f1 / f0) ** (i / n)
        y += (1.0 - math.exp(-2 * math.pi * cutoff / RATE)) * (s - y)
        out.append(y)
    return out


def bandpass(samples, f0, f1=None, q=3.0):
    """State-variable bandpass with a swept centre frequency (below ~3.5 kHz)."""
    f1 = f1 or f0
    n = len(samples)
    low = band = 0.0
    out = []
    for i, s in enumerate(samples):
        freq = min(f0 * (f1 / f0) ** (i / n), 3500.0)
        k = 2 * math.sin(math.pi * freq / RATE)
        low += k * band
        band += k * (s - low - band / q)
        out.append(band / q)
    return out


def swell(samples):
    """Bell-shaped envelope for whooshes."""
    n = len(samples)
    return [s * math.sin(math.pi * i / n) ** 2 for i, s in enumerate(samples)]


def thud(f0, f1, seconds, decay):
    return envelope(tone(f0, seconds, f1), 0.002, decay)


def click(seconds, cutoff, decay):
    return envelope(lowpass(noise(seconds), cutoff), 0.001, decay)


def ring(freqs, seconds, decay):
    """Inharmonic partials for metal and bells; higher partials die faster."""
    out = silence(seconds)
    for k, freq in enumerate(freqs):
        part = envelope(tone(freq, seconds), 0.001, decay / (1 + 0.4 * k))
        mix(out, part, gain=1.0 / (1 + 0.5 * k))
    return out


def reverb(samples, tail=0.5, feedback=0.35):
    out = samples + silence(tail)
    for delay in (0.037, 0.053, 0.079):
        d = int(RATE * delay)
        for i in range(d, len(out)):
            out[i] += out[i - d] * feedback * 0.6
    return envelope(out, 0.0, 100.0)


# ── Sound effects ────────────────────────────────────────────────────────────


def combat_hit():
    out = silence(0.6)
    mix(out, swell(bandpass(noise(0.12), 900, 2800)), gain=1.2)
    mix(out, ring((523, 1187, 1973, 2791, 4210), 0.5, 0.12), at=0.09, gain=0.5)
    mix(out, thud(170, 55, 0.25, 0.06), at=0.09, gain=1.0)
    mix(out, click(0.08, 5000, 0.015), at=0.09, gain=0.8)
    return out


def combat_miss():
    out = silence(0.4)
    mix(out, swell(bandpass(noise(0.35), 500, 3200, q=4.0)))
    return out


def combat_heal():
    out = silence(1.1)
    for i, freq in enumerate((523.25, 659.25, 783.99, 1046.5, 1318.5)):
        mix(out, ring((freq, freq * 2.01), 0.7, 0.25), at=i * 0.09, gain=0.5)
    return reverb(out)


def spell_cast():
    out = silence(1.5)
    for ratio in (1.0, 1.5, 2.005, 3.01):
        mix(out, tone(110 * ratio, 1.5, 330 * ratio, "triangle", 0.01), gain=0.4)
    mix(out, bandpass(noise(1.5), 300, 3000, q=6.0), gain=0.8)
    # Rises, then stops just before release.
    return [s * (i / len(out)) ** 2 for i, s in enumerate(out)]


def spell_hit():
    out = silence(1.0)
    mix(out, swell(bandpass(noise(0.25), 300, 2500)), gain=1.2)
    mix(out, thud(140, 40, 0.5, 0.15), at=0.18)
    mix(out, envelope(lowpass(noise(0.7), 3500, 300), 0.005, 0.2), at=0.18, gain=0.8)
    for _ in range(40):
        at = 0.2 + random.random() * 0.6
        mix(out, click(0.02, 6000, 0.003), at=at, gain=0.7 * (1.0 - at))
    return reverb(out, 0.4)


def spell_fizzle():
    out = silence(1.1)
    for i in range(14):
        freq = random.uniform(1800, 3600)
        mix(out, ring((freq, freq * 1.41), 0.2, 0.06), at=i * 0.03, gain=0.25)
    for freq in (440, 466, 622):
        falling = tone(freq, 0.8, freq * 0.5, "triangle", 0.02)
        mix(out, envelope(falling, 0.05, 0.3), at=0.25, gain=0.25)
    return reverb(out)


def shield_block():
    out = silence(0.45)
    mix(out, thud(130, 70, 0.4, 0.09))
    mix(out, ring((211, 347, 563), 0.35, 0.07), gain=0.5)
    mix(out, click(0.1, 1200, 0.02), gain=1.5)
    return out


def arrow_hit():
    out = silence(0.4)
    mix(out, swell(bandpass(noise(0.08), 2000, 1200)), gain=0.6)
    mix(out, thud(220, 60, 0.2, 0.04), at=0.07)
    mix(out, click(0.15, 900, 0.03), at=0.07, gain=1.6)
    mix(out, envelope(tone(95, 0.25, shape="triangle", vibrato=0.08), 0.005, 0.08),
        at=0.08, gain=0.35)
    return out


def arrow_hit_metal():
    out = silence(0.6)
    mix(out, swell(bandpass(noise(0.08), 2000, 1200)), gain=0.6)
    mix(out, ring((1760, 2637, 3951, 5274), 0.5, 0.12), at=0.07, gain=0.6)
    mix(out, click(0.06, 7000, 0.01), at=0.07)
    return out


def arrow_miss():
    out = silence(0.8)
    mix(out, swell(tone(1900, 0.35, 2600, vibrato=0.02)), gain=0.25)
    mix(out, swell(bandpass(noise(0.35), 1800, 3300, q=8.0)), gain=1.0)
    mix(out, envelope(bandpass(noise(0.55), 3000, 900, q=8.0), 0.02, 0.15),
        at=0.25, gain=0.7)
    return out


def door_open():
    out = silence(2.0)
    mix(out, click(0.15, 800, 0.03), gain=2.0)
    # Hinge creak: a slow pulse train ringing through resonant bands.
    pulses = tone(38, 1.4, 75, "saw", 0.15)
    creak = bandpass(pulses, 600, 1100, q=12.0)
    mix(out, swell(creak), at=0.15, gain=1.5)
    mix(out, swell(bandpass(noise(1.4), 250, 400)), at=0.15, gain=0.6)
    mix(out, thud(90, 45, 0.4, 0.12), at=1.55)
    return reverb(out, 0.8, 0.45)


def chest_open():
    out = silence(1.6)
    mix(out, click(0.08, 2500, 0.012), gain=1.6)
    mix(out, ring((310, 905, 1490), 0.25, 0.04), gain=0.5)
    mix(out, swell(bandpass(tone(55, 0.5, 100, "saw", 0.1), 900, 1500, q=10.0)),
        at=0.15, gain=1.2)
    for i, freq in enumerate((1568, 2093, 2637, 3136)):
        mix(out, ring((freq, freq * 2.7), 0.6, 0.2), at=0.6 + i * 0.1, gain=0.25)
    return reverb(out)


def secret_passage():
    out = silence(1.4)
    grind = lowpass(noise(1.2), 500, 250)
    grind = [s * (0.6 + 0.4 * math.sin(2 * math.pi * 17 * i / RATE))
             for i, s in enumerate(grind)]
    mix(out, swell(grind), gain=2.5)
    mix(out, swell(tone(48, 1.2, 40)), gain=0.6)
    mix(out, thud(80, 35, 0.35, 0.1), at=1.0)
    return reverb(out, 0.4)


# ── Music ────────────────────────────────────────────────────────────────────


def hz(midi):
    return 440.0 * 2 ** ((midi - 69) / 12)


def pluck(midi, seconds):
    body = tone(hz(midi), seconds, shape="triangle")
    return envelope(body, 0.004, seconds / 3)


def pad(midi, seconds):
    out = silence(seconds)
    for detune in (0.997, 1.003):
        mix(out, tone(hz(midi) * detune, seconds, shape="saw", vibrato=0.003), gain=0.5)
    out = lowpass(out, 900)
    ramp = int(RATE * min(0.3, seconds / 3))
    return [s * min(1.0, i / ramp, (len(out) - i) / ramp) for i, s in enumerate(out)]


def brass(midi, seconds):
    body = lowpass(tone(hz(midi), seconds, shape="saw", vibrato=0.006), 2200)
    return envelope(body, 0.03, seconds)


def victory_fanfare():
    out = silence(2.2)
    notes = ((67, 0.0, 0.18), (67, 0.18, 0.18), (67, 0.36, 0.18),
             (72, 0.54, 0.45), (69, 0.99, 0.25), (72, 1.24, 0.95))
    for midi, at, length in notes:
        mix(out, brass(midi, length), at=at, gain=0.6)
        mix(out, brass(midi - 8 if midi == 69 else midi - 5, length), at=at, gain=0.35)
    mix(out, pad(48, 0.95), at=1.24, gain=0.5)
    return reverb(out)


def defeat_sound():
    out = silence(2.4)
    for i, midi in enumerate((60, 56, 53, 48)):
        length = 1.2 if i == 3 else 0.4
        mix(out, brass(midi, length), at=i * 0.4, gain=0.5)
        mix(out, brass(midi - 12, length), at=i * 0.4, gain=0.4)
    mix(out, thud(75, 35, 0.9, 0.3), at=1.2, gain=0.8)
    return reverb(out, 0.6)


def exploration_theme():
    """Calm D dorian loop: 8 bars of 4/4 at 80 BPM."""
    beat = 60 / 80
    out = silence(32 * beat)
    chords = ((50, 57, 62, 65), (48, 55, 60, 64), (43, 55, 59, 62), (50, 57, 62, 65),
              (53, 57, 60, 65), (48, 55, 60, 64), (43, 55, 59, 62), (45, 57, 60, 64))
    melody = (69, 74, 72, 67, 71, 74, 69, None, 72, 77, 76, 72, 74, 71, 69, None)
    for bar, chord in enumerate(chords):
        start = bar * 4 * beat
        for midi in chord[:3]:
            mix(out, pad(midi, 4 * beat), at=start, gain=0.18, wrap=True)
        for i in range(8):
            mix(out, pluck(chord[(0, 1, 2, 3, 2, 1, 2, 1)[i]] + 12, beat),
                at=start + i * beat / 2, gain=0.22, wrap=True)
    for i, midi in enumerate(melody):
        if midi:
            mix(out, ring((hz(midi), hz(midi) * 2), 2 * beat, 0.7),
                at=i * 2 * beat, gain=0.3, wrap=True)
    return out


def combat_theme():
    """Driving A minor loop: 8 bars of 4/4 at 140 BPM."""
    beat = 60 / 140
    out = silence(32 * beat)
    roots = (45, 45, 41, 43, 45, 45, 41, 40)
    riff = (69, 72, 76, 72, 69, 72, 77, 76)
    for bar, root in enumerate(roots):
        start = bar * 4 * beat
        for i in range(8):
            at = start + i * beat / 2
            bass = lowpass(tone(hz(root - (0 if i % 4 else 12)), beat / 2, shape="square"), 700)
            mix(out, envelope(bass, 0.005, 0.12), at=at, gain=0.35, wrap=True)
            mix(out, click(0.05, 8000, 0.012), at=at, gain=0.15, wrap=True)
        for b in range(4):
            at = start + b * beat
            if b % 2 == 0:
                mix(out, thud(130, 45, 0.25, 0.07), at=at, gain=0.8, wrap=True)
            else:
                mix(out, click(0.18, 3000, 0.045), at=at, gain=0.6, wrap=True)
        third = 4 if root in (41, 43, 40) else 3
        for midi in (root + 12, root + 12 + third, root + 19):
            mix(out, brass(midi, beat * 1.5), at=start, gain=0.18, wrap=True)
        if bar >= 4:
            for i, midi in enumerate(riff):
                mix(out, brass(midi, beat / 2), at=start + i * beat / 2,
                    gain=0.2, wrap=True)
    return out


def defeat_music():
    """Slow C minor lament loop: 4 bars of 4/4 at 56 BPM."""
    beat = 60 / 56
    out = silence(16 * beat)
    chords = ((48, 55, 63), (44, 56, 60), (41, 56, 60), (43, 55, 59))
    melody = (72, 70, 68, 67, 65, 68, 67, 62)
    for bar, chord in enumerate(chords):
        for midi in chord:
            mix(out, pad(midi, 4.3 * beat), at=bar * 4 * beat, gain=0.3, wrap=True)
    for i, midi in enumerate(melody):
        mix(out, ring((hz(midi), hz(midi) * 2), 2.5 * beat, 1.0),
            at=i * 2 * beat, gain=0.3, wrap=True)
    return out


# ── Interface and interaction ────────────────────────────────────────────────


def ui_click():
    out = silence(0.08)
    mix(out, ring((1400, 2350), 0.06, 0.012))
    mix(out, click(0.02, 5000, 0.003), gain=0.5)
    return out


def footstep():
    out = silence(0.22)
    mix(out, thud(110, 60, 0.12, 0.025), gain=0.7)
    mix(out, click(0.15, 1400, 0.03), at=0.01, gain=1.2)
    return out


def blocked():
    out = silence(0.3)
    for at in (0.0, 0.11):
        mix(out, thud(120, 80, 0.16, 0.04), at=at)
        mix(out, envelope(lowpass(tone(95, 0.12, shape="square"), 600), 0.003, 0.05),
            at=at, gain=0.5)
    return out


def move_order():
    out = silence(0.3)
    mix(out, pluck(69, 0.15), gain=0.8)
    mix(out, pluck(76, 0.2), at=0.08, gain=0.8)
    return out


def lead_switch():
    out = silence(0.55)
    for i, midi in enumerate((67, 71, 74)):
        mix(out, ring((hz(midi), hz(midi) * 2), 0.35, 0.1), at=i * 0.07, gain=0.6)
    return out


def interact_door():
    out = silence(0.7)
    mix(out, click(0.08, 1800, 0.012), gain=1.5)
    mix(out, click(0.08, 1200, 0.015), at=0.09, gain=1.2)
    creak = bandpass(tone(45, 0.45, 80, "saw", 0.15), 600, 1000, q=12.0)
    mix(out, swell(creak), at=0.18, gain=1.2)
    return out


def interact_container():
    out = silence(0.55)
    mix(out, thud(180, 100, 0.2, 0.04))
    mix(out, click(0.08, 2200, 0.012), gain=1.2)
    for i in range(5):
        freq = random.uniform(1800, 3200)
        mix(out, ring((freq, freq * 1.53), 0.15, 0.03), at=0.12 + i * 0.05, gain=0.3)
    return out


def interact_item():
    out = silence(0.6)
    mix(out, swell(bandpass(noise(0.12), 800, 2500)), gain=0.6)
    for i, midi in enumerate((79, 86)):
        mix(out, ring((hz(midi), hz(midi) * 2.01), 0.4, 0.12), at=0.07 + i * 0.08,
            gain=0.5)
    return out


def interact_npc():
    """Two friendly voice-like syllables."""
    out = silence(0.5)
    for at, f0, f1 in ((0.0, 170, 200), (0.18, 220, 180)):
        voice = tone(f0, 0.16, f1, "saw", 0.02)
        mix(out, swell(bandpass(voice, 700, 500, q=5.0)), at=at)
        mix(out, swell(bandpass(voice, 1200, 1700, q=8.0)), at=at, gain=0.5)
    return out


def interact_monster():
    """Low growl."""
    out = silence(0.9)
    growl = bandpass(tone(75, 0.8, 55, "saw", 0.2), 450, 250, q=4.0)
    growl = [s * (0.6 + 0.4 * math.sin(2 * math.pi * 28 * i / RATE))
             for i, s in enumerate(growl)]
    mix(out, swell(growl))
    mix(out, swell(bandpass(noise(0.8), 600, 300)), gain=0.25)
    return out


# ── Ambience (seamless loops) ────────────────────────────────────────────────


def meadow_wind():
    """Gusting wind with occasional birdsong."""
    out = silence(16.0)
    for i in range(10):
        gust = swell(bandpass(noise(3.2), random.uniform(250, 500),
                              random.uniform(400, 900), q=1.5))
        mix(out, gust, at=i * 1.6, wrap=True)
    for at in (2.3, 7.1, 7.5, 12.8):
        for i in range(3):
            chirp = swell(tone(2600 + 200 * i, 0.09, 3400))
            mix(out, chirp, at=at + i * 0.12, gain=0.08)
    return out


def crypt_drips():
    """Echoing water drops over a faint cavern rumble."""
    out = silence(16.0)
    for i in range(10):
        mix(out, swell(lowpass(noise(3.2), 160)), at=i * 1.6, gain=0.25, wrap=True)
    for at in (0.7, 2.9, 4.2, 6.8, 8.1, 10.9, 12.0, 14.4):
        freq = random.uniform(700, 1300)
        drop = envelope(tone(freq, 0.08, freq * 2.2), 0.002, 0.02)
        level = random.uniform(0.3, 0.8)
        for echo in range(4):
            mix(out, drop, at=at + echo * 0.23, gain=level * 0.4**echo, wrap=True)
    return out


def meadow_theme():
    """Bright G major loop: 8 bars of 3/4 at 96 BPM."""
    beat = 60 / 96
    out = silence(24 * beat)
    chords = ((55, 59, 62), (50, 57, 62), (52, 55, 59), (48, 55, 60),
              (55, 59, 62), (48, 55, 60), (50, 54, 57), (55, 59, 62))
    melody = (74, 71, 74, 78, 76, 74, 79, 76, 71, 72, 76, 79,
              74, 71, 67, 76, 74, 72, 69, 74, 78, 79, None, None)
    for bar, chord in enumerate(chords):
        start = bar * 3 * beat
        mix(out, pad(chord[0], 3 * beat), at=start, gain=0.2, wrap=True)
        for b in (1, 2):
            for midi in chord[1:]:
                mix(out, pluck(midi, beat), at=start + b * beat, gain=0.18, wrap=True)
    for i, midi in enumerate(melody):
        if midi:
            flute = tone(hz(midi), beat, shape="triangle", vibrato=0.006)
            mix(out, envelope(flute, 0.04, 0.6), at=i * beat, gain=0.35, wrap=True)
    return out


def crypt_theme():
    """Sparse, uneasy E phrygian loop: 4 bars of 4/4 at 50 BPM."""
    beat = 60 / 50
    out = silence(16 * beat)
    for bar, root in enumerate((40, 41, 40, 38)):
        for midi in (root, root + 7, root + 12):
            mix(out, pad(midi, 4.4 * beat), at=bar * 4 * beat, gain=0.3, wrap=True)
    for at, midi in ((1, 64), (3.5, 65), (6, 71), (9, 64), (11, 62), (14, 65)):
        mix(out, ring((hz(midi), hz(midi) * 2.76), 3.0, 0.9), at=at * beat,
            gain=0.25, wrap=True)
    return out


# ── Output ───────────────────────────────────────────────────────────────────

SFX = (combat_hit, combat_miss, combat_heal, spell_cast, spell_hit, spell_fizzle,
       shield_block, arrow_hit, arrow_hit_metal, arrow_miss, door_open, chest_open,
       secret_passage, victory_fanfare, defeat_sound, ui_click, footstep, blocked,
       move_order, lead_switch, interact_door, interact_container, interact_item,
       interact_npc, interact_monster)
AMBIENCE = (meadow_wind, crypt_drips)
MUSIC = (exploration_theme, combat_theme, defeat_music, meadow_theme, crypt_theme)


def write_wav(path, samples, peak):
    scale = peak / (max(abs(s) for s in samples) or 1.0) * 32767
    data = array("h", (int(s * scale) for s in samples))
    if sys.byteorder == "big":
        data.byteswap()
    with wave.open(str(path), "wb") as out:
        out.setnchannels(1)
        out.setsampwidth(2)
        out.setframerate(RATE)
        out.writeframes(data.tobytes())


def main():
    out_dir = Path(sys.argv[1]) if len(sys.argv) > 1 else DEFAULT_OUT
    out_dir.mkdir(parents=True, exist_ok=True)
    for sounds, peak in ((SFX, 0.85), (AMBIENCE, 0.4), (MUSIC, 0.6)):
        for make in sounds:
            random.seed(zlib.crc32(make.__name__.encode()))
            samples = make()
            write_wav(out_dir / f"{make.__name__}.wav", samples, peak)
            print(f"{make.__name__}.wav  {len(samples) / RATE:.2f}s")


if __name__ == "__main__":
    main()
