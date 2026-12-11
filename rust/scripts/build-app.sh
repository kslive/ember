#!/usr/bin/env bash
# Build the Rust Ember app bundle.
#
#   scripts/build-app.sh [--flavor dev|prod] [--universal] [--install] [--debug]
#
# dev  (default) → dist/dev/Ember RS.app (com.kslff.ember.rs) — runs side by side with the installed
#                  Ember 1.7.1 and never touches its data (docs/rust-port/PLAN.md §5).
#                  --install copies it to ~/Applications/Ember RS.app.
# prod           → dist/prod/Ember.app (com.kslff.ember); with --universal also Ember-<v>.zip + .sha256 +
#                  Ember_<v>_aarch64.dmg laid out exactly like the 1.3.0–1.7.1 release assets (PLAN.md §4).
#                  Never installed, never published by this script.
set -euo pipefail

cd "$(dirname "$0")/.."                       # → rust/
RUST_ROOT="$(pwd)"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"

FLAVOR=dev; UNIVERSAL=0; INSTALL=0; PROFILE=release
while [ $# -gt 0 ]; do
  case "$1" in
    --flavor) FLAVOR="$2"; shift 2 ;;
    --universal) UNIVERSAL=1; shift ;;
    --install) INSTALL=1; shift ;;
    --debug) PROFILE=debug; shift ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

case "$FLAVOR" in
  dev)  NAME="Ember RS"; BUNDLE_ID="com.kslff.ember.rs"; FEATURES=() ;;
  prod) NAME="Ember";    BUNDLE_ID="com.kslff.ember";    FEATURES=(--features prod) ;;
  *) echo "--flavor must be dev or prod" >&2; exit 2 ;;
esac
if [ "$FLAVOR" = prod ] && [ "$INSTALL" = 1 ]; then
  echo "refusing to install the prod flavor: it would collide with /Applications/Ember.app" >&2; exit 2
fi

VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
BUILD="$(sed -n 's/^build = \([0-9][0-9]*\).*/\1/p' Cargo.toml | head -1)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$RUST_ROOT/target/app-$FLAVOR}"

TARGETS=(aarch64-apple-darwin)
[ "$UNIVERSAL" = 1 ] && TARGETS+=(x86_64-apple-darwin)
PROFILE_ARGS=(); [ "$PROFILE" = release ] && PROFILE_ARGS=(--release)

# Prebuilt native inputs (idempotent): Ember's sherpa-onnx libs (already arm64+x86_64) and the static
# MLX 0.31.1 build, one install per arch (--universal adds the x86_64 slice, Metal backend included,
# like the x86_64 slice of Ember 1.7.1's Cmlx.framework).
# App bundles link the `--app` MLX install: it has no baked-in build-machine metallib path, so a
# missing Contents/Resources/mlx.metallib fails at run time here exactly as on a user's Mac.
crates/ember-asr/scripts/prepare-sherpa-libs.sh
scripts/build-mlx.sh --app
[ "$UNIVERSAL" = 1 ] && scripts/build-mlx.sh --app --x86_64

BINS=(); MCP_BINS=()
for T in "${TARGETS[@]}"; do
  case "$T" in
    x86_64-*) export EMBER_MLX_INSTALL="$RUST_ROOT/vendor/build/mlx-install-app-x86_64" ;;
    *)        export EMBER_MLX_INSTALL="$RUST_ROOT/vendor/build/mlx-install-app" ;;
  esac
  rustup target add "$T" >/dev/null
  cargo build -p ember-app --bin ember "${PROFILE_ARGS[@]+"${PROFILE_ARGS[@]}"}" --target "$T" "${FEATURES[@]+"${FEATURES[@]}"}"
  # MCP server for AI agents (Settings → Integrations); same flavor features as the app.
  cargo build -p ember-mcp --bin ember-mcp "${PROFILE_ARGS[@]+"${PROFILE_ARGS[@]}"}" --target "$T" "${FEATURES[@]+"${FEATURES[@]}"}"
  BINS+=("$CARGO_TARGET_DIR/$T/$PROFILE/ember")
  MCP_BINS+=("$CARGO_TARGET_DIR/$T/$PROFILE/ember-mcp")
done

DIST="${EMBER_DIST_DIR:-$RUST_ROOT/dist/$FLAVOR}"   # override: parallel builds / labs
APP="$DIST/$NAME.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/Fonts" "$APP/Contents/Resources/Editor"

if [ "${#BINS[@]}" -gt 1 ]; then
  lipo -create "${BINS[@]}" -output "$APP/Contents/MacOS/$NAME"
  lipo -create "${MCP_BINS[@]}" -output "$APP/Contents/MacOS/ember-mcp"
else
  cp "${BINS[0]}" "$APP/Contents/MacOS/$NAME"
  cp "${MCP_BINS[0]}" "$APP/Contents/MacOS/ember-mcp"
fi

# Keys of native/App/Resources/Info.plist plus what Xcode adds; strings identical to Ember 1.7.1.
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>en</string>
	<key>CFBundleDisplayName</key>
	<string>$NAME</string>
	<key>CFBundleExecutable</key>
	<string>$NAME</string>
	<key>CFBundleIconFile</key>
	<string>AppIcon</string>
	<key>CFBundleIconName</key>
	<string>AppIcon</string>
	<key>CFBundleIdentifier</key>
	<string>$BUNDLE_ID</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>$NAME</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>$VERSION</string>
	<key>CFBundleSupportedPlatforms</key>
	<array>
		<string>MacOSX</string>
	</array>
	<key>CFBundleVersion</key>
	<string>$BUILD</string>
	<key>LSApplicationCategoryType</key>
	<string>public.app-category.productivity</string>
	<key>LSMinimumSystemVersion</key>
	<string>14.4</string>
	<key>NSAudioCaptureUsageDescription</key>
	<string>Ember needs to capture system audio to record what the other participants say.</string>
	<key>NSCalendarsFullAccessUsageDescription</key>
	<string>Ember reads your calendar only at recording start, to name the meeting after the event happening at that time.</string>
	<key>NSCalendarsUsageDescription</key>
	<string>Ember reads your calendar only at recording start, to name the meeting after the event happening at that time.</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSHumanReadableCopyright</key>
	<string>Ember — privacy-first local AI meeting assistant.</string>
	<key>NSMicrophoneUsageDescription</key>
	<string>Ember needs access to your microphone to record meeting audio.</string>
	<key>NSPrincipalClass</key>
	<string>NSApplication</string>
</dict>
</plist>
PLIST
plutil -lint "$APP/Contents/Info.plist" >/dev/null
printf 'APPL????' > "$APP/Contents/PkgInfo"

cp resources/icon/AppIcon.icns resources/icon/Assets.car "$APP/Contents/Resources/"
cp resources/mlx/mlx.metallib "$APP/Contents/Resources/"
cp resources/fonts/*.ttf "$APP/Contents/Resources/Fonts/"
cp resources/editor/* "$APP/Contents/Resources/Editor/"

# prod: ad-hoc signature without hardened runtime, exactly like Ember 1.7.1 (OTA contract §8.10).
# dev: the local self-signed "Ember RS Dev Signing" identity when present, so the designated requirement
# (identifier + certificate leaf) is stable across rebuilds and macOS keeps the microphone / system-audio /
# calendar grants instead of prompting after every build. Falls back to ad-hoc.
SIGN_ID="-"
if [ "$FLAVOR" = dev ] && security find-identity -p codesigning 2>/dev/null | grep -q '"Ember RS Dev Signing"'; then
  SIGN_ID="Ember RS Dev Signing"
fi
xattr -cr "$APP"
codesign --force --deep --sign "$SIGN_ID" "$APP"
codesign --verify --deep --strict "$APP"
# The MCP helper is nested code in Contents/MacOS: --deep signs it with the same identity.
codesign --verify --strict "$APP/Contents/MacOS/ember-mcp"
echo "🔏 signed with: $([ "$SIGN_ID" = - ] && echo ad-hoc || echo "$SIGN_ID")"
echo "✅ $APP  ($VERSION build $BUILD, $FLAVOR, $(lipo -archs "$APP/Contents/MacOS/$NAME"); ember-mcp $(lipo -archs "$APP/Contents/MacOS/ember-mcp"))"

# Release assets exactly like native/scripts/package.sh (1.3.0–1.7.1): OTA feed zip + sha256 sidecar
# (64 lowercase hex + \n) and the manual-install DMG. Only from a universal build: 1.7.1 is universal,
# and an arm64-only zip would swap an Intel user's working app for one that cannot launch (the old
# client has no rollback once the swap succeeded).
if [ "$FLAVOR" = prod ] && [ "$UNIVERSAL" = 0 ]; then
  echo "⚠️  prod without --universal: no release zip/DMG (re-run with --universal)" >&2
elif [ "$FLAVOR" = prod ]; then
  ZIP="Ember-$VERSION.zip"
  ( cd "$DIST" && rm -f "$ZIP" "$ZIP.sha256" && ditto -c -k --sequesterRsrc --keepParent "$NAME.app" "$ZIP" )
  shasum -a 256 "$DIST/$ZIP" | awk '{print $1}' > "$DIST/$ZIP.sha256"
  echo "📦 $DIST/$ZIP  sha256=$(cat "$DIST/$ZIP.sha256")  (not published)"
  DMG="$DIST/${NAME}_${VERSION}_aarch64.dmg"   # 1.x asset name (README links), although universal
  STAGE="$(mktemp -d)"; ditto "$APP" "$STAGE/$NAME.app"; ln -s /Applications "$STAGE/Applications"
  hdiutil create -volname "$NAME $VERSION" -srcfolder "$STAGE" -ov -format UDZO "$DMG" >/dev/null
  rm -rf "$STAGE"
  echo "💿 $DMG"
fi

if [ "$INSTALL" = 1 ]; then
  DEST="$HOME/Applications/$NAME.app"
  if pgrep -f "$DEST/Contents/MacOS/" >/dev/null 2>&1; then
    echo "$NAME is running — quit it, then re-run with --install" >&2; exit 1
  fi
  mkdir -p "$HOME/Applications"
  rm -rf "$DEST"
  ditto "$APP" "$DEST"
  echo "📲 installed $DEST"
fi
