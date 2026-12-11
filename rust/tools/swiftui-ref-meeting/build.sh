#!/usr/bin/env bash
# SwiftUI references for the meeting screen (T18): compiles the ORIGINAL
# native/Modules/Features/Meetings/Sources/{MeetingDetailsView,SummaryEditorModel,SummaryWebEditor,SummarySkeleton}.swift
# unchanged, against native Core + DesignSystem (module EmberDS, re-exported as `DesignSystem`) and a
# `SummaryService` stub (the shim module also holds a frozen SageGlowButton copy, see Shims/DesignSystem), and renders fixture states through a real NSHostingView (ScrollView needs it).
# Run with run.sh (sets CFFIXED_USER_HOME so TemplateStore seeds a scratch home, never the user's Ember data).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
NATIVE="$ROOT/native"
OUT="${OUT:-$ROOT/rust/target/Meeting/swiftui-ref-meeting-bin}"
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
swiftc -O -parse-as-library -emit-module -emit-library -static -module-name SummaryService -I "$MOD" \
    -emit-module-path "$MOD/SummaryService.swiftmodule" "$HERE"/Shims/SummaryService/*.swift -o "$MOD/libSummaryService.a"
M="$NATIVE/Modules/Features/Meetings/Sources"
swiftc -O -parse-as-library -suppress-warnings -I "$MOD" -L "$MOD" -lSummaryService -lDesignSystem -lEmberDS -lCore \
    "$M/MeetingDetailsView.swift" "$M/SummaryEditorModel.swift" "$M/SummaryWebEditor.swift" "$M/SummarySkeleton.swift" "$ROOT/rust/tools/swiftui-ref/Sources/Fonts.swift" \
    "$HERE"/Sources/*.swift -o "$OUT/swiftui-ref-meeting"
echo "built $OUT/swiftui-ref-meeting"
