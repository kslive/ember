#!/usr/bin/env bash
# Animation ground truth (T27): compiles the ORIGINAL DesignSystem, Settings/Onboarding/What's New, Sidebar,
# HomeIdleView, RecordingView, LiveOverlay and Meetings (MeetingDetailsView & co.) sources (with the same shims/patches as swiftui-ref-settings,
# swiftui-ref-shell and swiftui-ref-overlay) plus the scenario driver in Sources/. Capture with run.sh.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
TOOLS="$ROOT/rust/tools"
NATIVE="$ROOT/native"
OUT="${OUT:-$ROOT/rust/target/AnimFidelity/swiftui-ref-anim}"
MOD="$OUT/modules"
PATCHED="$OUT/patched"
mkdir -p "$OUT" "$MOD" "$PATCHED"
if [[ -z "${REUSE_MODULES:-}" || ! -f "$MOD/libCore.a" ]]; then
swiftc -O -parse-as-library -emit-module -emit-library -static -suppress-warnings -module-name Core \
    -emit-module-path "$MOD/Core.swiftmodule" $(find "$NATIVE/Modules/Core/Core/Sources" -name '*.swift') \
    -o "$MOD/libCore.a"
swiftc -O -parse-as-library -emit-module -emit-library -static -suppress-warnings -module-name EmberDS -I "$MOD" \
    -emit-module-path "$MOD/EmberDS.swiftmodule" $(find "$NATIVE/Modules/Core/DesignSystem/Sources" -name '*.swift') \
    "$TOOLS/swiftui-ref/DesignSystemShim/"*.swift -o "$MOD/libEmberDS.a"
swiftc -O -parse-as-library -emit-module -emit-library -static -suppress-warnings -module-name DesignSystem -I "$MOD" \
    -emit-module-path "$MOD/DesignSystem.swiftmodule" "$TOOLS"/swiftui-ref-settings/Shims/DesignSystem/*.swift \
    -o "$MOD/libDesignSystem.a"
for m in SummaryService TranscriptionService UpdaterService; do
    swiftc -O -parse-as-library -emit-module -emit-library -static -suppress-warnings -module-name "$m" -I "$MOD" \
        -emit-module-path "$MOD/$m.swiftmodule" "$TOOLS"/swiftui-ref-settings/Shims/"$m"/*.swift -o "$MOD/lib$m.a"
done
swiftc -O -parse-as-library -emit-module -emit-library -static -suppress-warnings -module-name AudioService -I "$MOD" \
    -emit-module-path "$MOD/AudioService.swiftmodule" "$TOOLS"/swiftui-ref-shell/Shims/AudioService/*.swift \
    -o "$MOD/libAudioService.a"
fi

# Same mechanical patches as swiftui-ref-settings/build.sh (fixture-backed initial @State, platform redirects).
sed -e 's/@State private var tab: Tab = \.general/@State private var tab: Tab = Tab(rawValue: SettingsFixture.tab) ?? .general/' \
    -e 's/@State private var pendingDelete: PendingModelDelete?/@State private var pendingDelete: PendingModelDelete? = SettingsFixture.pendingDelete.map { PendingModelDelete(name: $0.name, size: $0.size, isWhisper: $0.isWhisper, id: $0.id, repoId: $0.repoId) }/' \
    -e 's/@State private var deepseekDraft = ""/@State private var deepseekDraft = SettingsFixture.deepseekDraft/' \
    -e 's/@State private var deepseekError: String?/@State private var deepseekError: String? = SettingsFixture.deepseekError/' \
    -e 's/CalendarTitles\./FixtureCalendar./g' -e 's/LaunchAtLogin\./FixtureLogin./g' \
    -e 's/SettingsStore\.deepseekKey()/FixtureSecrets.deepseekKey()/g' \
    -e 's/SettingsStore\.deleteDeepseekKey()/FixtureSecrets.deleteDeepseekKey()/g' \
    -e 's/SettingsStore\.setDeepseekKey(/FixtureSecrets.setDeepseekKey(/g' \
    "$NATIVE/Modules/Features/Settings/Sources/SettingsView.swift" > "$PATCHED/SettingsView.swift"
sed -e 's/@State private var step: Step = \.language/@State private var step: Step = Step(fixture: SettingsFixture.onboardingStep)/' \
    "$NATIVE/Modules/Features/Onboarding/Sources/OnboardingView.swift" > "$PATCHED/OnboardingView.swift"
# Reused fixtures (Env/baseline, AppRoute/Fixture): copied under distinct names (swiftc rejects two Cases.swift).
cp "$TOOLS/swiftui-ref-settings/Sources/Cases.swift" "$PATCHED/SettingsCases.swift"
cp "$TOOLS/swiftui-ref-shell/Sources/Cases.swift" "$PATCHED/ShellCases.swift"
for f in SettingsView OnboardingView; do
    if cmp -s "$PATCHED/$f.swift" "$(find "$NATIVE/Modules/Features" -name "$f.swift")"; then
        echo "patch did not apply to $f.swift" >&2; exit 1
    fi
done

swiftc -O -parse-as-library -suppress-warnings -I "$MOD" -L "$MOD" \
    -lAudioService -lUpdaterService -lTranscriptionService -lSummaryService -lDesignSystem -lEmberDS -lCore \
    "$PATCHED"/*.swift \
    "$NATIVE/App/Sources/WhatsNewView.swift" \
    "$NATIVE/App/Sources/Sidebar.swift" \
    "$NATIVE/App/Sources/LiveOverlay.swift" \
    "$NATIVE/Modules/Features/Recording/Sources/HomeIdleView.swift" \
    "$NATIVE/Modules/Features/Recording/Sources/RecordingView.swift" \
    "$NATIVE/Modules/Features/Meetings/Sources/MeetingDetailsView.swift" \
    "$NATIVE/Modules/Features/Meetings/Sources/SummaryEditorModel.swift" \
    "$NATIVE/Modules/Features/Meetings/Sources/SummaryWebEditor.swift" \
    "$NATIVE/Modules/Features/Meetings/Sources/SummarySkeleton.swift" \
    "$TOOLS/swiftui-ref-meeting/Sources/BundleShim.swift" \
    "$TOOLS/swiftui-ref/Sources/Fonts.swift" \
    "$TOOLS/swiftui-ref-settings/Sources/Fixtures.swift" \
    "$TOOLS/swiftui-ref-overlay/Sources/Stubs.swift" \
    "$HERE"/Sources/*.swift -o "$OUT/swiftui-ref-anim"
echo "built $OUT/swiftui-ref-anim"
