#!/usr/bin/env bash
# SwiftUI references for the LIVE overlay (T20): compiles the ORIGINAL native/App/Sources/LiveOverlay.swift
# against native Core + DesignSystem (module EmberDS, re-exported as `DesignSystem`) and a
# `LiveContextEngine` stub (Sources/Stubs.swift), and renders fixture states through a real NSHostingView
# parked offscreen (same renderer as swiftui-ref-shell). One deliberate Ember 2.0 copy change is applied
# to a build copy (the source stays untouched): the degraded note reads `ember2OverlayUnavailable()`
# (Sources/Ember2Copy.swift) instead of the 1.7.1 DeepSeek-specific `overlay.unavailable`.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
NATIVE="$ROOT/native"
OUT="${OUT:-$ROOT/rust/target/App/swiftui-ref-overlay}"
MOD="$OUT/modules"
mkdir -p "$OUT" "$MOD"
swiftc -O -parse-as-library -emit-module -emit-library -static -suppress-warnings -module-name Core \
    -emit-module-path "$MOD/Core.swiftmodule" $(find "$NATIVE/Modules/Core/Core/Sources" -name '*.swift') \
    -o "$MOD/libCore.a"
swiftc -O -parse-as-library -emit-module -emit-library -static -suppress-warnings -module-name EmberDS -I "$MOD" \
    -emit-module-path "$MOD/EmberDS.swiftmodule" $(find "$NATIVE/Modules/Core/DesignSystem/Sources" -name '*.swift') \
    "$ROOT/rust/tools/swiftui-ref/DesignSystemShim/"*.swift -o "$MOD/libEmberDS.a"
swiftc -O -parse-as-library -emit-module -emit-library -static -module-name DesignSystem -I "$MOD" \
    -emit-module-path "$MOD/DesignSystem.swiftmodule" "$HERE"/Shims/DesignSystem/*.swift -o "$MOD/libDesignSystem.a"
OVERLAY_SRC="$OUT/LiveOverlay.ember2.swift"
sed 's/LocalizedStrings\.current("overlay\.unavailable")/ember2OverlayUnavailable()/' \
    "$NATIVE/App/Sources/LiveOverlay.swift" > "$OVERLAY_SRC"
grep -q 'ember2OverlayUnavailable()' "$OVERLAY_SRC" || { echo "overlay.unavailable lookup not found in LiveOverlay.swift" >&2; exit 1; }
swiftc -O -parse-as-library -suppress-warnings -I "$MOD" -L "$MOD" -lDesignSystem -lEmberDS -lCore \
    "$OVERLAY_SRC" \
    "$ROOT/rust/tools/swiftui-ref/Sources/Fonts.swift" \
    "$HERE"/Sources/*.swift -o "$OUT/swiftui-ref-overlay"
echo "built $OUT/swiftui-ref-overlay"
