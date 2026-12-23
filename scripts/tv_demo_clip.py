"""The demo's television: three short HEVC clips made with the local ffmpeg from its own test sources, one for each
television service of the demo's multiplex (Demo 1 HD, Demo 2 HD, Demo Sport), and a made-up sound for each, into

  app/public/demo/tv-hevc.bin  each clip after its length (u32 big-endian)
  app/public/demo/tv-eac3.bin  each sound after its length (u32 big-endian)

Each clip is an Annex B stream, 512x288 at 25 frames a second, 4 s long: a key frame every second with its parameter
sets in front (a viewer may tune in at any of them), no B-pictures (the demo's PES packets carry no DTS), and access
unit delimiters, which is where the demo cuts it into units.

Each sound is E-AC-3, as broadcasters send it: stereo at 48 kHz and 96 kb/s, 125 sync frames of 1536 samples, so
exactly as long as its clip and looping with it without a seam (three loops are encoded and the middle one kept). The
first is a 440 Hz tone with a 1 kHz pip at every key frame, the second a sweep between 220 and 880 Hz, the third a
chord that swells once a second.

The Rust tests get the sounds too, and two short AC-3 recordings of tones (stereo with a little noise, and 5.1), in
dsp/tests/data. Run from the repository root: python3 scripts/tv_demo_clip.py
"""
import math
import os
import random
import struct
import subprocess
import tempfile
import wave

SOURCES = [
    "testsrc2=size=512x288:rate=25",
    "gradients=size=512x288:rate=25:speed=0.03:nb_colors=4",
    "mandelbrot=size=512x288:rate=25:start_scale=2.5:end_scale=0.6",
]
X265 = "keyint=25:min-keyint=25:scenecut=0:open-gop=0:bframes=0:repeat-headers=1:aud=1:bitrate=110:vbv-maxrate=160:vbv-bufsize=160:log-level=error"


def clip(source, path):
    subprocess.run(
        ["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", source, "-t", "4",
         "-pix_fmt", "yuv420p", "-c:v", "libx265", "-x265-params", X265, "-f", "hevc", path],
        check=True,
    )
    with open(path, "rb") as f:
        return f.read()


RATE = 48000
LOOP = 4.0


def tone(t, k):
    """Service k's sound at time t (seconds), the same in both channels and periodic in LOOP."""
    if k == 0:
        s = 0.15 * math.sin(2 * math.pi * 440 * t)
        u = t % 1.0
        if u < 0.06:
            s += 0.2 * math.sin(2 * math.pi * 1000 * t) * min(1.0, u / 0.005, (0.06 - u) / 0.005)
        return s
    if k == 1:
        # up from 220 to 880 Hz in 2 s and back: the phase is the integral of that triangle, 2200 cycles a loop
        u = t % LOOP
        cycles = 2200 * math.floor(t / LOOP)
        if u < 2:
            cycles += 220 * u + 165 * u * u
        else:
            v = u - 2
            cycles += 1100 + 880 * v - 165 * v * v
        return 0.15 * math.sin(2 * math.pi * cycles)
    swell = 0.6 - 0.4 * math.cos(2 * math.pi * t)
    return swell * 0.08 * sum(math.sin(2 * math.pi * f * t) for f in (220, 277.25, 330))


def write_wav(path, channels, frames):
    with wave.open(path, "wb") as w:
        w.setnchannels(len(channels))
        w.setsampwidth(2)
        w.setframerate(RATE)
        data = bytearray()
        for i in range(frames):
            for ch in channels:
                data += struct.pack("<h", max(-32767, min(32767, round(32767 * ch(i / RATE)))))
        w.writeframes(bytes(data))


def sync_frames(data):
    """Splits an AC-3 or E-AC-3 stream into its sync frames (ETSI TS 102 366, 4.4.1 and E.1.3.1)."""
    out, at = [], 0
    while at + 6 <= len(data):
        assert data[at:at + 2] == b"\x0b\x77"
        if data[at + 5] >> 3 > 10:
            size = ((data[at + 2] & 7) << 8 | data[at + 3]) * 2 + 2
        else:
            kbps = [32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448, 512, 576, 640]
            assert data[at + 4] >> 6 == 0, "48 kHz only"
            size = kbps[(data[at + 4] & 63) >> 1] * 4
        out.append(data[at:at + size])
        at += size
    return out


def encode(tmp, name, channels, seconds, codec, args):
    wav = os.path.join(tmp, name + ".wav")
    out = os.path.join(tmp, name + "." + codec)
    write_wav(wav, channels, round(seconds * RATE))
    subprocess.run(["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", "-i", wav, "-c:a", codec, *args, "-f", codec,
                    out], check=True)
    with open(out, "rb") as f:
        return sync_frames(f.read())


def sounds(tmp):
    out = bytearray()
    for k in range(3):
        frames = encode(tmp, f"tv{k}", [lambda t, k=k: tone(t, k)] * 2, 3 * LOOP, "eac3", ["-b:a", "96k"])
        n = round(LOOP * RATE / 1536)
        data = b"".join(frames[n:2 * n])
        out += struct.pack(">I", len(data)) + data
        print(f"sound {k}: {n} frames, {len(data)} bytes")
    return out


def test_tones(tmp):
    rng = random.Random(7)
    noise = [rng.uniform(-0.003, 0.003) for _ in range(RATE)]
    stereo = [lambda t: 0.5 * math.sin(2 * math.pi * 1000 * t) + noise[round(t * RATE) % RATE],
              lambda t: 0.25 * math.sin(2 * math.pi * 440 * t) + noise[-round(t * RATE) % RATE]]
    ac3 = encode(tmp, "stereo", stereo, 0.5, "ac3", ["-b:a", "192k"])[4:12]
    # 5.1 in ffmpeg's order: L, R, C, LFE, Ls, Rs
    surround = [lambda t, f=f, a=a: a * math.sin(2 * math.pi * f * t)
                for f, a in ((300, 0.3), (500, 0.3), (700, 0.3), (50, 0.05), (900, 0.2), (1100, 0.2))]
    ac3_51 = encode(tmp, "surround", surround, 0.5, "ac3", ["-b:a", "384k", "-channel_layout", "5.1"])[4:12]
    return b"".join(ac3), b"".join(ac3_51)


def main():
    out = bytearray()
    with tempfile.TemporaryDirectory() as tmp:
        for i, source in enumerate(SOURCES):
            data = clip(source, os.path.join(tmp, f"{i}.hevc"))
            out += struct.pack(">I", len(data)) + data
            print(f"clip {i}: {len(data)} bytes")
        audio = sounds(tmp)
        stereo, surround = test_tones(tmp)
    with open("app/public/demo/tv-hevc.bin", "wb") as f:
        f.write(out)
    with open("app/public/demo/tv-eac3.bin", "wb") as f:
        f.write(audio)
    for name, data in (("tv-eac3.bin", audio), ("ac3-tone.bin", stereo), ("ac3-51.bin", surround)):
        with open(f"dsp/tests/data/{name}", "wb") as f:
            f.write(data)


if __name__ == "__main__":
    main()
