"""The demo's DAB audio: a seamless 7.68 s loop (C - Am - F - G, an arpeggio over a bass and a soft pad), encoded
with the local ffmpeg into what the demo ensemble broadcasts:

  app/public/demo/dab-aac.bin  256 AAC-LC AUs, 32 kHz mono, each after its length (u16 big-endian)
  app/public/demo/dab-mp2.bin  320 MPEG Layer II frames, 48 kHz mono, 96 kb/s (288 bytes each)

and the same into dsp/tests/data for the Rust tests. Run from the repository root: python3 scripts/dab_demo_clip.py

DAB+ needs 960-sample AAC frames and ffmpeg only makes 1024. A decoder told 960 reads the same bitstream as long
as nothing lies above the 960-sample tables' last band (the low scale factor bands are identical; TNS off, 7 kHz
cutoff), it just plays 1024/960 faster and higher. So the AAC source is slowed down by that much first.
Three loops are encoded and the middle one kept, so the loop has no seam.
"""
import math
import os
import shutil
import struct
import subprocess
import tempfile
import wave


def melody(fs, period, k, loops, path):
    roots = [130.81, 110.00, 87.31, 98.00]
    pattern = [0, 4, 7, 12, 16, 12, 7, 4, 0, 4, 7, 12, 19, 16, 12, 7]
    chord_len = period / 4
    note_len = chord_len / 16
    bass_len = chord_len / 4
    out = []
    for i in range(int(round(fs * period * loops))):
        t = i / fs
        c = int(t // chord_len) % 4
        tc = t % chord_len
        third = 3 if c == 1 else 4
        root = roots[c] * k
        iv = pattern[int(tc // note_len) % 16]
        iv = {4: third, 16: 12 + third}.get(iv, iv)
        f = root * 4 * 2 ** (iv / 12)
        tn = tc % note_len
        env = (1 - tn / note_len) ** 2 * (1 - math.exp(-tn * 400))
        lead = 0.30 * env * (math.sin(2 * math.pi * f * tn) + 0.3 * math.sin(4 * math.pi * f * tn))
        tb = tc % bass_len
        benv = (1 - tb / bass_len) ** 1.5 * (1 - math.exp(-tb * 300))
        bass = 0.38 * benv * (math.sin(2 * math.pi * root * tb) + 0.2 * math.sin(4 * math.pi * root * tb))
        penv = math.sin(math.pi * tc / chord_len) ** 2
        pad = 0.07 * penv * sum(math.sin(2 * math.pi * root * 2 * 2 ** (s / 12) * tc) for s in (0, third, 7))
        out.append(lead + bass + pad)
    g = 0.8 / max(abs(v) for v in out)
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(fs)
        w.writeframes(b"".join(struct.pack("<h", int(v * g * 32767)) for v in out))


def ffmpeg(*args):
    subprocess.run(["ffmpeg", "-hide_banner", "-loglevel", "error", "-y", *args], check=True)


def adts_frames(data):
    frames, i = [], 0
    while i + 7 <= len(data):
        assert data[i] == 0xFF and data[i + 1] & 0xF0 == 0xF0, i
        n = ((data[i + 3] & 3) << 11) | (data[i + 4] << 3) | (data[i + 5] >> 5)
        frames.append(data[i + (7 if data[i + 1] & 1 else 9):i + n])
        i += n
    return frames


def main():
    tmp = tempfile.mkdtemp()
    try:
        # 256 AUs of 30 ms decoded = 256 frames of 1024 at 32 kHz = 8.192 s here, slowed by 960/1024
        melody(32000, 8.192, 960 / 1024, 3, f"{tmp}/aac.wav")
        ffmpeg("-i", f"{tmp}/aac.wav", "-c:a", "aac", "-b:a", "32k", "-cutoff", "7000", "-aac_tns", "0", "-f", "adts", f"{tmp}/aac.adts")
        aus = adts_frames(open(f"{tmp}/aac.adts", "rb").read())[300:556]
        aac = b"".join(struct.pack(">H", len(a)) + a for a in aus)
        # 320 frames of 24 ms = 7.68 s at 48 kHz, true pitch
        melody(48000, 7.68, 1.0, 3, f"{tmp}/mp2.wav")
        ffmpeg("-i", f"{tmp}/mp2.wav", "-c:a", "mp2", "-b:a", "96k", "-f", "mp2", f"{tmp}/out.mp2")
        m = open(f"{tmp}/out.mp2", "rb").read()
        assert len(m) % 288 == 0
        mp2 = m[400 * 288:720 * 288]
        for d in ("app/public/demo", "dsp/tests/data"):
            os.makedirs(d, exist_ok=True)
            open(f"{d}/dab-aac.bin", "wb").write(aac)
            open(f"{d}/dab-mp2.bin", "wb").write(mp2)
        print(f"{len(aus)} AUs ({len(aac)} bytes), {len(mp2) // 288} MP2 frames ({len(mp2)} bytes)")
    finally:
        shutil.rmtree(tmp)


if __name__ == "__main__":
    main()
