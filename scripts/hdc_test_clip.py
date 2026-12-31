"""Frames of an AAC encoder for the tests of HDC (dsp/src/hdc.rs), which rewrite them as HDC and back:

  dsp/tests/data/hdc-stereo.bin  HE-AAC, 44.1 kHz stereo at 48 kb/s
  dsp/tests/data/hdc-mono.bin    HE-AAC, 44.1 kHz mono at 24 kb/s

each frame after its length (u16 big-endian). Both have an AAC-LC core at 22.05 kHz with 1024 samples a frame under SBR,
which is what HDC has too. The sound is made up here: tones that move from side to side, plucks and clicks, so that the
encoder uses all it has (short windows, noise shaping, sums and differences). It needs macOS, whose afconvert makes HE-AAC.
Run from the repository root: python3 scripts/hdc_test_clip.py
"""
import math
import random
import struct
import subprocess
import tempfile
import wave

FS = 44_100
SECONDS = 2.0


def sound(i, rng):
    t = i / FS
    side = math.sin(2 * math.pi * 0.7 * t)
    pluck = t % 0.25
    a = 0.3 * math.exp(-9 * pluck) * math.sin(2 * math.pi * (440 if t % 0.5 < 0.25 else 554.4) * pluck)
    b = 0.15 * math.sin(2 * math.pi * 1320 * t)
    click = 0.6 * rng.uniform(-1, 1) if t % 0.4 < 0.002 else 0.0
    hiss = 0.02 * rng.uniform(-1, 1)
    voice = 0.12 * sum(math.sin(2 * math.pi * 130 * k * t) / k for k in range(1, 40)) * (0.5 + 0.5 * math.sin(2 * math.pi * 3 * t))
    return a + (1 + side) * b + click + hiss + voice, a + (1 - side) * b + click - hiss + 0.5 * voice


def encode(channels, rate, out):
    rng = random.Random(1)
    with tempfile.TemporaryDirectory() as d:
        with wave.open(f"{d}/in.wav", "wb") as w:
            w.setnchannels(channels)
            w.setsampwidth(2)
            w.setframerate(FS)
            for i in range(int(FS * SECONDS)):
                x = sound(i, rng)
                x = x if channels == 2 else (sum(x) / 2,)
                w.writeframes(b"".join(struct.pack("<h", int(max(-1, min(1, 0.8 * v)) * 32767)) for v in x))
        subprocess.run(["afconvert", "-f", "adts", "-d", "aach", "-b", str(rate), f"{d}/in.wav", f"{d}/out.aac"], check=True)
        data = open(f"{d}/out.aac", "rb").read()
    at, frames = 0, b""
    while at + 7 <= len(data):
        head = 7 if data[at + 1] & 1 else 9
        n = (data[at + 3] & 3) << 11 | data[at + 4] << 3 | data[at + 5] >> 5
        frames += struct.pack(">H", n - head) + data[at + head:at + n]
        at += n
    open(out, "wb").write(frames)


encode(2, 48_000, "dsp/tests/data/hdc-stereo.bin")
encode(1, 24_000, "dsp/tests/data/hdc-mono.bin")
