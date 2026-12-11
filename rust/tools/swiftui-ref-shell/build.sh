#!/usr/bin/env bash
# SwiftUI references for the Shell screens (T17): compiles the ORIGINAL
# native/App/Sources/Sidebar.swift and native/Modules/Features/Recording/Sources/{HomeIdleView,RecordingView}.swift
# unchanged, against native Core + DesignSystem (module EmberDS, re-exported as `DesignSystem`) and an
# AudioService stub, and renders fixture states through a real NSHostingView (needed for
# ScrollView / TextField / Menu, which ImageRenderer cannot draw).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
NATIVE="$ROOT/native"
OUT="${OUT:-$ROOT/rust/target/Shell/swiftui-ref-shell}"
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
swiftc -O -parse-as-library -emit-module -emit-library -static -module-name AudioService -I "$MOD" \
    -emit-module-path "$MOD/AudioService.swiftmodule" "$HERE"/Shims/AudioService/*.swift -o "$MOD/libAudioService.a"
swiftc -O -parse-as-library -suppress-warnings -I "$MOD" -L "$MOD" -lAudioService -lDesignSystem -lEmberDS -lCore \
    "$NATIVE/App/Sources/Sidebar.swift" \
    "$NATIVE/Modules/Features/Recording/Sources/HomeIdleView.swift" \
    "$NATIVE/Modules/Features/Recording/Sources/RecordingView.swift" \
    "$ROOT/rust/tools/swiftui-ref/Sources/Fonts.swift" \
    "$HERE"/Sources/*.swift -o "$OUT/swiftui-ref-shell"
echo "built $OUT/swiftui-ref-shell"
