"""The demo's DRM audio: the DAB demo's tune (dab_demo_clip.py) as a loop of 8 s, encoded with the local ffmpeg into what
the demo's station on the short waves broadcasts:

  app/public/demo/drm-aac.bin  200 AAC-LC AUs, 24 kHz mono, 13 kb/s, each after its length (u16 big-endian)

and the same into dsp/tests/data for the Rust tests. Run from the repository root: python3 scripts/drm_demo_clip.py

DRM too needs frames of 960 samples, so the source is slowed down in the same way. It has no pulses and no noise
substitution, which DRM's AAC lacks.
"""
import shutil
import struct
import tempfile

from dab_demo_clip import adts_frames, ffmpeg, melody


def main():
    tmp = tempfile.mkdtemp()
    try:
        # 200 AUs of 40 ms decoded = 200 frames of 1024 at 24 kHz here
        melody(24000, 200 * 1024 / 24000, 960 / 1024, 3, f"{tmp}/aac.wav")
        ffmpeg("-i", f"{tmp}/aac.wav", "-c:a", "aac", "-aac_coder", "fast", "-b:a", "13k", "-cutoff", "5000",
               "-aac_tns", "0", "-aac_pns", "0", "-f", "adts", f"{tmp}/aac.adts")
        aus = adts_frames(open(f"{tmp}/aac.adts", "rb").read())[250:450]
        aac = b"".join(struct.pack(">H", len(a)) + a for a in aus)
        for d in ("app/public/demo", "dsp/tests/data"):
            open(f"{d}/drm-aac.bin", "wb").write(aac)
        # ten of them share 400 ms
        most = max(sum(map(len, aus[i:i + 10])) for i in range(0, 200, 10))
        print(f"{len(aus)} AUs ({len(aac)} bytes), at most {most} bytes in 400 ms")
    finally:
        shutil.rmtree(tmp)


if __name__ == "__main__":
    main()
