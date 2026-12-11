#!/usr/bin/env bash
# Builds the SwiftUI ground-truth tool with Command Line Tools only (no Xcode).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
NATIVE="$(cd "$HERE/../../../native/Modules/Core" && pwd)"
OUT="${OUT:-/Users/kslff/ember-rs/rust/target/UIEngine/swiftui-ref}"
MOD="$OUT/modules"
mkdir -p "$OUT" "$MOD"
# The ORIGINAL Swift sources of native Core + DesignSystem (release/1.7.1), compiled as static modules
# `Core` and `EmberDS` (renamed so `EmberDS.X` never collides with the `DesignSystem` enum). The only
# addition is DesignSystemShim/BundleModuleShim.swift (SwiftPM's generated `Bundle.module`).
swiftc -O -parse-as-library -emit-module -emit-library -static -suppress-warnings -module-name Core \
    -emit-module-path "$MOD/Core.swiftmodule" $(find "$NATIVE/Core/Sources" -name '*.swift') \
    -o "$MOD/libCore.a"
swiftc -O -parse-as-library -emit-module -emit-library -static -module-name EmberDS -I "$MOD" \
    -emit-module-path "$MOD/EmberDS.swiftmodule" $(find "$NATIVE/DesignSystem/Sources" -name '*.swift') \
    "$HERE"/DesignSystemShim/*.swift -o "$MOD/libEmberDS.a"
# Absolute source paths so `#filePath` in Fonts.swift locates rust/resources/fonts at runtime.
swiftc -O -parse-as-library -I "$MOD" -L "$MOD" -lEmberDS -lCore "$HERE"/Sources/*.swift -o "$OUT/swiftui-ref"
echo "built $OUT/swiftui-ref"
