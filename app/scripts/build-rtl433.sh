#!/usr/bin/env bash
# Builds rtl_433 (GPL-2.0-or-later, https://github.com/merbanan/rtl_433) to WebAssembly for the 433/868 MHz decoders.
# The result (src/rtl433/) is generated, like src/dsp/pkg/, and not versioned. rtl_433 runs as a program: the
# worker writes a capture into its virtual file system and calls main() with "-r file", reading JSON lines.
set -euo pipefail

TAG=25.12
COMMIT=ea7d504877df751a202432d47dbb0c425ab0a93c # what the tag was when we took it, because a tag can be moved
app=$(cd "$(dirname "$0")/.." && pwd)
src="$app/.rtl_433"
out="$app/src/rtl433"

# Homebrew's emcc needs Python 3.10+, the system one is 3.9
if [ -z "${EMSDK_PYTHON:-}" ]; then
  for py in python3.14 python3.13 python3.12 python3.11 python3.10; do
    if command -v "$py" >/dev/null; then export EMSDK_PYTHON=$(command -v "$py"); break; fi
  done
fi

if [ ! -d "$src" ]; then
  git clone --depth 1 --branch "$TAG" https://github.com/merbanan/rtl_433.git "$src"
fi
if [ "$(git -C "$src" rev-parse HEAD)" != "$COMMIT" ]; then
  echo "$src is not rtl_433 $TAG ($COMMIT). Delete it to get it again; if it comes back different, the tag was moved." >&2
  exit 1
fi

mkdir -p "$src/build-wasm" "$out"
cd "$src/build-wasm"
emcmake cmake .. -DCMAKE_BUILD_TYPE=Release -DENABLE_RTLSDR=OFF -DENABLE_SOAPYSDR=OFF -DENABLE_OPENSSL=OFF \
  -DBUILD_TESTING=OFF -DBUILD_DOCUMENTATION=OFF >/dev/null
emmake make -j8 rtl_433 2>&1 | grep -E "error|warning: unused" | head -20 || true

# relink the program as an ES module that does not run main() by itself and keeps its file system; the pulse
# analyser (-A) keeps large buffers on the stack and overflows emscripten's default 64 KB without a word
emcc -O2 src/CMakeFiles/rtl_433.dir/rtl_433.c.o src/libr_433.a \
  -o "$out/rtl_433.mjs" \
  -sMODULARIZE=1 -sEXPORT_ES6=1 -sEXPORT_NAME=createRtl433 -sINVOKE_RUN=0 -sEXIT_RUNTIME=0 \
  -sALLOW_MEMORY_GROWTH=1 -sSTACK_SIZE=1048576 -sENVIRONMENT=worker,node -sFORCE_FILESYSTEM=1 \
  -sEXPORTED_RUNTIME_METHODS=callMain,FS
# types for the generated module
cat > "$out/rtl_433.d.mts" <<'TS'
export interface Rtl433Module {
  FS: { writeFile(path: string, data: Uint8Array): void };
  callMain(args: string[]): number;
}
export interface Rtl433Options {
  print?: (s: string) => void;
  printErr?: (s: string) => void;
  instantiateWasm?: (
    imports: WebAssembly.Imports,
    done: (instance: WebAssembly.Instance, module: WebAssembly.Module) => void,
  ) => object;
}
export default function createRtl433(options?: Rtl433Options): Promise<Rtl433Module>;
TS
echo "rtl_433 $TAG, stack 1M" > "$out/build.txt"
echo "rtl_433 $TAG → $out"
