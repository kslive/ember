#!/usr/bin/env bash
# SwiftUI references for Settings / Onboarding / What's New (T19). Compiles the ORIGINAL
# native/Modules/Features/Settings/Sources/SettingsView.swift, Onboarding/Sources/OnboardingView.swift and
# native/App/Sources/WhatsNewView.swift against native Core + DesignSystem (module EmberDS, re-exported as
# `DesignSystem`) and stubs of SummaryService / TranscriptionService / UpdaterService.
#
# The only source change is a mechanical patch on COPIES (in $OUT/patched): `@State` initial values read a
# fixture global (ImageRenderer/hosting cannot click tabs), and the platform enums CalendarTitles /
# LaunchAtLogin / SettingsStore.deepseekKey are redirected to fixtures (no EventKit / SMAppService / secret
# store access), and the onboarding language list is Ember 2.0's [ru, en] (Chinese removed). Render with `run.sh` (scratch CFFIXED_USER_HOME: the real Core TemplateStore seeds files).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
NATIVE="$ROOT/native"
OUT="${OUT:-$ROOT/rust/target/Settings/swiftui-ref-settings}"
MOD="$OUT/modules"
PATCHED="$OUT/patched"
mkdir -p "$OUT" "$MOD" "$PATCHED"
if [[ -z "${REUSE_MODULES:-}" || ! -f "$MOD/libCore.a" ]]; then
swiftc -O -parse-as-library -emit-module -emit-library -static -suppress-warnings -module-name Core \
    -emit-module-path "$MOD/Core.swiftmodule" $(find "$NATIVE/Modules/Core/Core/Sources" -name '*.swift') \
    -o "$MOD/libCore.a"
swiftc -O -parse-as-library -emit-module -emit-library -static -suppress-warnings -module-name EmberDS -I "$MOD" \
    -emit-module-path "$MOD/EmberDS.swiftmodule" $(find "$NATIVE/Modules/Core/DesignSystem/Sources" -name '*.swift') \
    "$ROOT/rust/tools/swiftui-ref/DesignSystemShim/"*.swift -o "$MOD/libEmberDS.a"
for m in DesignSystem SummaryService TranscriptionService UpdaterService; do
    swiftc -O -parse-as-library -emit-module -emit-library -static -suppress-warnings -module-name "$m" -I "$MOD" \
        -emit-module-path "$MOD/$m.swiftmodule" "$HERE"/Shims/"$m"/*.swift -o "$MOD/lib$m.a"
done
fi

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
    -e 's/private let langOrder = OnboardingLogic.langOrder/private let langOrder: [AppLanguage] = [.ru, .en]/' \
    "$NATIVE/Modules/Features/Onboarding/Sources/OnboardingView.swift" > "$PATCHED/OnboardingView.swift"
cp "$NATIVE/App/Sources/WhatsNewView.swift" "$PATCHED/WhatsNewView.swift"
for f in SettingsView OnboardingView; do
    if cmp -s "$PATCHED/$f.swift" "$(find "$NATIVE/Modules/Features" -name "$f.swift")"; then
        echo "patch did not apply to $f.swift" >&2; exit 1
    fi
done

swiftc -O -parse-as-library -suppress-warnings -I "$MOD" -L "$MOD" \
    -lUpdaterService -lTranscriptionService -lSummaryService -lDesignSystem -lEmberDS -lCore \
    "$PATCHED"/*.swift "$ROOT/rust/tools/swiftui-ref/Sources/Fonts.swift" \
    "$HERE"/Sources/*.swift -o "$OUT/swiftui-ref-settings"
echo "built $OUT/swiftui-ref-settings"
