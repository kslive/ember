#!/bin/sh
# Regenerates tests/fixtures/oracle_expected.json by running the unmodified Swift logic
# (AppLogic, Diarization, SummaryGrounding, SummaryTemplates, SummaryExport + models/Format)
# over tests/fixtures/oracle_inputs.json. tests/oracle.rs compares the Rust port against it.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
crate=$(cd "$here/../.." && pwd)
repo=$(cd "$crate/../../.." && pwd)
core="$repo/native/Modules/Core/Core/Sources"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

swiftc -O -module-name EmberCoreOracle -o "$work/oracle" \
    "$here/main.swift" "$here/stubs.swift" \
    "$core/Logic/AppLogic.swift" "$core/Logic/Diarization.swift" "$core/Logic/SummaryGrounding.swift" \
    "$core/Models/TranscriptSegment.swift" "$core/Models/Meeting.swift" "$core/Utilities/Format.swift" \
    "$core/Summary/SummaryTemplates.swift" "$core/Summary/BuiltinTemplates.swift" \
    "$core/Export/SummaryExport.swift"
"$work/oracle" "$crate/tests/fixtures/oracle_inputs.json" "$crate/tests/fixtures/oracle_expected.json"
echo "wrote $crate/tests/fixtures/oracle_expected.json"
