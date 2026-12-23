"""The demo's television pictures: three short HEVC clips made with the local ffmpeg from its own test sources, one
for each television service of the demo's multiplex (Demo 1 HD, Demo 2 HD, Demo Sport), into

  app/public/demo/tv-hevc.bin  each clip after its length (u32 big-endian)

Each clip is an Annex B stream, 512x288 at 25 frames a second, 4 s long: a key frame every second with its parameter
sets in front (a viewer may tune in at any of them), no B-pictures (the demo's PES packets carry no DTS), and access
unit delimiters, which is where the demo cuts it into units. Run from the repository root:
python3 scripts/tv_demo_clip.py
"""
import os
import struct
import subprocess
import tempfile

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


def main():
    out = bytearray()
    with tempfile.TemporaryDirectory() as tmp:
        for i, source in enumerate(SOURCES):
            data = clip(source, os.path.join(tmp, f"{i}.hevc"))
            out += struct.pack(">I", len(data)) + data
            print(f"clip {i}: {len(data)} bytes")
    with open("app/public/demo/tv-hevc.bin", "wb") as f:
        f.write(out)


if __name__ == "__main__":
    main()
