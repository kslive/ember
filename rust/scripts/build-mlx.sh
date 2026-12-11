#!/usr/bin/env bash
# Builds MLX 0.31.1 (ce45c52, JIT mode, static) + mlx-c 0726ca9 (static) exactly like mlx-swift 0.31.6
# (the engine inside Ember 1.7.1), without Xcode / the `metal` compiler.
# Metallib lookup at run time (MLX load_default_library + patch 0004): <exe dir>/mlx.metallib,
# <exe dir>/Resources/mlx.metallib, <exe dir>/../Resources/mlx.metallib (app bundle:
# Contents/Resources), then a baked last-resort path (MLX_METAL_PATH):
#   default build  -> rust/resources/mlx/mlx.metallib of this checkout (dev fallback for unbundled
#                     tests/tools); output rust/vendor/build/mlx-install
#   --app          -> a build-dir path that is deleted after install, so a missing
#                     Contents/Resources/mlx.metallib cannot be masked on the build machine;
#                     output rust/vendor/build/mlx-install-app (link it with
#                     EMBER_MLX_INSTALL=rust/vendor/build/mlx-install-app for app bundles)
# Recipe: docs/rust-port/research/ml-stack.md §2.3. Output layout:
#   include/{mlx,mlx/c}  lib/{libmlx.a,libmlxc.a,mlx.metallib}  .ember-mlx-stamp
# --x86_64 builds the Intel slice into <install>-x86_64 (universal app bundles link it for
# x86_64-apple-darwin). Like the x86_64 slice of Ember 1.7.1's Cmlx.framework (mlx-swift builds the
# same sources for both arches) it keeps the Metal backend; MLX's CMake sees the arm64 host processor.
#
# Inputs (all pinned, sha256-verified):
#   - MLX @ ce45c52 (= mlx-swift 0.31.6 submodule Source/Cmlx/mlx) + rust/vendor/mlx-patches/*.patch
#   - mlx-c @ 0726ca9 (= mlx-swift 0.31.6 submodule Source/Cmlx/mlx-c)
#   - mlx-swift 0.31.6 @ 0bb916c: Source/Cmlx/mlx-generated (pre-generated JIT kernel sources)
#   - metal-cpp_26, nlohmann/json 3.11.3, fmt 12.1.0 (what MLX's CMake would FetchContent)
#   - rust/resources/mlx/mlx.metallib (JIT-mode metallib from Ember 1.7.1, checked against SHA256SUMS)
#
# Idempotent: skips when the stamp (hash of every input) matches. Flags: --app, --x86_64,
# --force (rebuild), --clean (of the selected mode).
# Offline / mirrors: EMBER_MLX_DOWNLOADS=<dir> is used as the archive cache (pre-seed it with the
# file names below); EMBER_MLX_MIRROR=<base URL> fetches <base>/<file name> before the upstream URL.
# Every archive is sha256-verified wherever it came from.
set -euo pipefail

RUST_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
VENDOR="$RUST_DIR/vendor"
OUT="$VENDOR/build"
DL="${EMBER_MLX_DOWNLOADS:-$OUT/downloads}"
MODE=dev; ARCH=arm64
for a in "$@"; do
  [ "$a" = "--app" ] && MODE=app
  [ "$a" = "--x86_64" ] && ARCH=x86_64
done
if [ $MODE = app ]; then SUFFIX=-app; else SUFFIX=; fi
[ $ARCH = x86_64 ] && SUFFIX="$SUFFIX-x86_64"
SRC="$OUT/src$SUFFIX"
INSTALL="$OUT/mlx-install$SUFFIX"
MLX_BUILD="$OUT/mlx-build$SUFFIX"
MLXC_BUILD="$OUT/mlxc-build$SUFFIX"
if [ $MODE = app ]; then METAL_PATH="$MLX_BUILD/no-metallib-fallback"; else METAL_PATH="$RUST_DIR/resources/mlx"; fi
PATCHES="$VENDOR/mlx-patches"
METALLIB="$RUST_DIR/resources/mlx/mlx.metallib"
DEPLOY="${MACOSX_DEPLOYMENT_TARGET:-14.4}"

MLX_COMMIT=ce45c52505c8158ea48d2a54e8caae05efd86bfe
MLXC_COMMIT=0726ca922fc902c4c61ef9c27d94132be418e945
MLXSWIFT_COMMIT=0bb916c67f4b9e5c682cbe02a42c701c93ab5021 # tag 0.31.6

# name | url | sha256
ARCHIVES=(
  "mlx-$MLX_COMMIT.tar.gz|https://github.com/ml-explore/mlx/archive/$MLX_COMMIT.tar.gz|cdcdb14c78ce28ef042705a6c88f6cdbf4e4b4f5da6b2281dde64fa6e1c3c23a"
  "mlx-c-$MLXC_COMMIT.tar.gz|https://github.com/ml-explore/mlx-c/archive/$MLXC_COMMIT.tar.gz|fb8412ce060e0584873d3398c8ad0dd3785b03236cec2488023a7f94451d559c"
  "mlx-swift-$MLXSWIFT_COMMIT.tar.gz|https://github.com/ml-explore/mlx-swift/archive/$MLXSWIFT_COMMIT.tar.gz|880314c369a76f6e0a95a005f52012f3524541863e194e998f0616942f8b2607"
  "metal-cpp_26.zip|https://developer.apple.com/metal/cpp/files/metal-cpp_26.zip|4df3c078b9aadcb516212e9cb03004cbc5ce9a3e9c068fa3144d021db585a3a4"
  "json-3.11.3.tar.xz|https://github.com/nlohmann/json/releases/download/v3.11.3/json.tar.xz|d6c65aca6b1ed68e7a182f4757257b107ae403032760ed6ef121c9d55e81757d"
  "fmt-12.1.0.tar.gz|https://github.com/fmtlib/fmt/archive/refs/tags/12.1.0.tar.gz|ea7de4299689e12b6dddd392f9896f08fb0777ac7168897a244a6d6085043fea"
)

FORCE=0
for a in "$@"; do
  case "$a" in
    --app|--x86_64) ;;
    --force) FORCE=1 ;;
    --clean) rm -rf "$SRC" "$MLX_BUILD" "$MLXC_BUILD" "$INSTALL"; echo "build-mlx: cleaned ($MODE $ARCH)"; exit 0 ;;
    *) echo "usage: $0 [--app] [--x86_64] [--force|--clean]" >&2; exit 2 ;;
  esac
done

die() { echo "build-mlx: error: $*" >&2; exit 1; }
for t in cmake ninja curl shasum tar unzip patch xcrun; do command -v "$t" >/dev/null || die "missing tool: $t (brew install cmake ninja)"; done

# --- metallib (vendored from Ember 1.7.1) ---
[ -f "$METALLIB" ] || die "missing $METALLIB"
want_lib=$(awk '$2=="mlx.metallib"{print $1}' "$RUST_DIR/resources/mlx/SHA256SUMS")
have_lib=$(shasum -a 256 "$METALLIB" | awk '{print $1}')
[ "$want_lib" = "$have_lib" ] || die "mlx.metallib sha256 mismatch ($have_lib != $want_lib)"

# --- stamp: hash of every input ---
stamp=$( {
  cat "${BASH_SOURCE[0]}"
  cat "$PATCHES"/*.patch
  echo "$have_lib $DEPLOY $MODE $METAL_PATH $ARCH"
} | shasum -a 256 | awk '{print $1}')
if [ $FORCE = 0 ] && [ -f "$INSTALL/.ember-mlx-stamp" ] && [ "$(cat "$INSTALL/.ember-mlx-stamp")" = "$stamp" ] \
   && [ -f "$INSTALL/lib/libmlx.a" ] && [ -f "$INSTALL/lib/libmlxc.a" ]; then
  echo "build-mlx: up to date ($INSTALL)"
  exit 0
fi

# --- fetch + verify ---
mkdir -p "$DL"
for entry in "${ARCHIVES[@]}"; do
  IFS='|' read -r name url sha <<<"$entry"
  f="$DL/$name"
  if [ ! -f "$f" ] || [ "$(shasum -a 256 "$f" | awk '{print $1}')" != "$sha" ]; then
    ok=0
    if [ -n "${EMBER_MLX_MIRROR:-}" ]; then
      echo "build-mlx: fetching ${EMBER_MLX_MIRROR%/}/$name"
      curl -fL --retry 3 -o "$f.part" "${EMBER_MLX_MIRROR%/}/$name" && ok=1
    fi
    if [ $ok = 0 ]; then
      echo "build-mlx: fetching $url"
      curl -fL --retry 3 -o "$f.part" "$url" || die "download failed: $url"
    fi
    mv "$f.part" "$f"
  fi
  got=$(shasum -a 256 "$f" | awk '{print $1}')
  [ "$got" = "$sha" ] || die "sha256 mismatch for $name: $got != $sha"
done

# --- extract (fresh every build: patches apply to pristine sources) ---
rm -rf "$SRC" "$MLX_BUILD" "$MLXC_BUILD" "$INSTALL"
mkdir -p "$SRC"
tar -xzf "$DL/mlx-$MLX_COMMIT.tar.gz" -C "$SRC" && mv "$SRC/mlx-$MLX_COMMIT" "$SRC/mlx"
tar -xzf "$DL/mlx-c-$MLXC_COMMIT.tar.gz" -C "$SRC" && mv "$SRC/mlx-c-$MLXC_COMMIT" "$SRC/mlx-c"
tar -xzf "$DL/mlx-swift-$MLXSWIFT_COMMIT.tar.gz" -C "$SRC" "mlx-swift-$MLXSWIFT_COMMIT/Source/Cmlx/mlx-generated"
mv "$SRC/mlx-swift-$MLXSWIFT_COMMIT/Source/Cmlx/mlx-generated" "$SRC/mlx-generated" && rm -rf "$SRC/mlx-swift-$MLXSWIFT_COMMIT"
unzip -q "$DL/metal-cpp_26.zip" -d "$SRC/metal-cpp-zip" && mv "$SRC/metal-cpp-zip/metal-cpp" "$SRC/metal-cpp" && rm -rf "$SRC/metal-cpp-zip"
tar -xJf "$DL/json-3.11.3.tar.xz" -C "$SRC"            # -> json/
tar -xzf "$DL/fmt-12.1.0.tar.gz" -C "$SRC" && mv "$SRC/fmt-12.1.0" "$SRC/fmt"

for p in "$PATCHES"/*.patch; do
  echo "build-mlx: applying $(basename "$p")"
  patch -d "$SRC/mlx" -p1 --forward --quiet < "$p" || die "patch failed: $p"
done

# --- MLX (static, JIT) ---
cmake -S "$SRC/mlx" -B "$MLX_BUILD" -G Ninja -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_OSX_DEPLOYMENT_TARGET="$DEPLOY" -DCMAKE_OSX_ARCHITECTURES="$ARCH" \
  -DMLX_METAL_JIT=ON -DBUILD_SHARED_LIBS=OFF -DMLX_BUILD_TESTS=OFF -DMLX_BUILD_EXAMPLES=OFF \
  -DMLX_BUILD_BENCHMARKS=OFF -DMLX_BUILD_PYTHON_BINDINGS=OFF -DMLX_BUILD_GGUF=OFF -DMLX_BUILD_SAFETENSORS=ON \
  -DMLX_PREGENERATED_JIT_DIR="$SRC/mlx-generated" -DMLX_PREBUILT_METALLIB="$METALLIB" \
  -DMLX_METAL_PATH="$METAL_PATH" \
  -DFETCHCONTENT_FULLY_DISCONNECTED=ON \
  -DFETCHCONTENT_SOURCE_DIR_METAL_CPP="$SRC/metal-cpp" \
  -DFETCHCONTENT_SOURCE_DIR_JSON="$SRC/json" \
  -DFETCHCONTENT_SOURCE_DIR_FMT="$SRC/fmt" \
  -DCMAKE_INSTALL_PREFIX="$INSTALL"
cmake --build "$MLX_BUILD"
cmake --install "$MLX_BUILD"

# --- mlx-c (static, against the MLX above) ---
cmake -S "$SRC/mlx-c" -B "$MLXC_BUILD" -G Ninja -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_OSX_DEPLOYMENT_TARGET="$DEPLOY" -DCMAKE_OSX_ARCHITECTURES="$ARCH" \
  -DMLX_C_USE_SYSTEM_MLX=ON -DMLX_C_BUILD_EXAMPLES=OFF -DBUILD_SHARED_LIBS=OFF \
  -DMLX_DIR="$INSTALL/share/cmake/MLX" -DCMAKE_INSTALL_PREFIX="$INSTALL"
cmake --build "$MLXC_BUILD"
cmake --install "$MLXC_BUILD"

[ -f "$INSTALL/lib/libmlx.a" ] && [ -f "$INSTALL/lib/libmlxc.a" ] && [ -f "$INSTALL/include/mlx/c/mlx.h" ] \
  || die "install incomplete"
cp "$METALLIB" "$INSTALL/lib/mlx.metallib"
if [ $MODE = app ]; then
  rm -rf "$METAL_PATH"   # the baked last-resort path must not exist (no masking of a missing bundle copy)
fi
echo "$stamp" > "$INSTALL/.ember-mlx-stamp"
echo "build-mlx: done -> $INSTALL"
