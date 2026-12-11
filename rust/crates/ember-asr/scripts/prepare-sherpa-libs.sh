#!/bin/bash
# Prepares the sherpa-onnx static libraries EXACTLY as Ember 1.7.1 links them: the willwade
# sherpa-onnx-spm 1.13.16 binary targets (sherpa-onnx 1.13.2 + onnxruntime), pinned by sha256 in
# native/Tuist/Package.resolved → Package.swift @45fc962. k2-fsa's own 1.13.2 static archive gives
# slightly different GigaAM timestamps (different ORT build), so the Rust build links these instead.
#
# Output: <out>/lib with the library names sherpa-onnx-sys 1.13.2 links in static mode:
#   libsherpa-onnx-c-api.a = sherpa-onnx.xcframework macos libsherpa-onnx.a (all sherpa code, one archive)
#   libonnxruntime.a       = onnxruntime.xcframework macos libonnxruntime.a
#   the other 11 names     = empty archives (their code already lives in libsherpa-onnx.a)
# Use: SHERPA_ONNX_LIB_DIR=<out>/lib cargo build …
#
# Usage: prepare-sherpa-libs.sh [out-dir] [zip-cache-dir]
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
OUT="${1:-$HERE/../../../target/sherpa-ember-1.13.2}"
CACHE="${2:-$OUT/dl}"
BASE="https://github.com/willwade/sherpa-onnx-spm/releases/download/1.13.2"
SHERPA_SHA=62de3c1423a4f20516e8623858ee8c8d306af7ebb2a3737dc0600b1d4ee6aa4b
ORT_SHA=38bc65b3e6af3e6d99bc18a40f80bfb3e56ee1eedfa0d0a60feb1c97a2d06dee
STAMP="$OUT/lib/.ember-sherpa-sha256"
if [ -f "$STAMP" ] && [ "$(cat "$STAMP")" = "$SHERPA_SHA $ORT_SHA" ] && [ -f "$OUT/lib/libonnxruntime.a" ]; then
  echo "$OUT/lib"
  exit 0
fi

mkdir -p "$CACHE" "$OUT/lib" "$OUT/x"

fetch() { # name sha
  local f="$CACHE/$1"
  if [ ! -f "$f" ] || [ "$(shasum -a 256 "$f" | cut -d' ' -f1)" != "$2" ]; then
    curl -fL --retry 3 -o "$f.part" "$BASE/$1"
    mv "$f.part" "$f"
  fi
  [ "$(shasum -a 256 "$f" | cut -d' ' -f1)" = "$2" ] || { echo "prepare-sherpa-libs: sha256 mismatch for $1 (expected $2) — delete $f and retry" >&2; exit 1; }
}
fetch sherpa-onnx.xcframework.zip "$SHERPA_SHA"
fetch onnxruntime.xcframework.zip "$ORT_SHA"

rm -rf "$OUT/x"/*
unzip -q -o "$CACHE/sherpa-onnx.xcframework.zip" -d "$OUT/x"
unzip -q -o "$CACHE/onnxruntime.xcframework.zip" -d "$OUT/x"
SHERPA_A="$(find "$OUT/x" -path '*macos-arm64_x86_64*' -name 'libsherpa-onnx.a' | head -1)"
ORT_A="$(find "$OUT/x" -path '*macos-arm64_x86_64*' -name 'libonnxruntime.a' | head -1)"
[ -f "$SHERPA_A" ] && [ -f "$ORT_A" ] || { echo "macOS slices not found" >&2; exit 1; }

cp "$SHERPA_A" "$OUT/lib/libsherpa-onnx-c-api.a"
cp "$ORT_A" "$OUT/lib/libonnxruntime.a"

EMPTY_C="$OUT/x/empty.c"
echo 'void ember_sherpa_empty_archive_marker(void) {}' > "$EMPTY_C"
clang -c -arch arm64 -arch x86_64 -mmacosx-version-min=14.4 "$EMPTY_C" -o "$OUT/x/empty.o"
for n in sherpa-onnx-core kaldi-decoder-core sherpa-onnx-kaldifst-core sherpa-onnx-fstfar sherpa-onnx-fst \
         kaldi-native-fbank-core kissfft-float piper_phonemize espeak-ng ucd ssentencepiece_core; do
  rm -f "$OUT/lib/lib$n.a"
  libtool -static -o "$OUT/lib/lib$n.a" "$OUT/x/empty.o" 2>/dev/null
done
rm -rf "$OUT/x"
echo "$SHERPA_SHA $ORT_SHA" > "$STAMP"
echo "$OUT/lib"
