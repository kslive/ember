#!/bin/sh
# Regenerates src/generated/{strings.rs,builtin_templates.rs} from the Swift sources.
# The Swift files are compiled UNMODIFIED (plus gen/stubs.swift), so Swift itself evaluates
# every string literal — nothing is retyped or re-parsed by hand.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
crate=$(dirname "$here")
repo=$(cd "$crate/../../.." && pwd)
core="$repo/native/Modules/Core/Core/Sources"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

swiftc -O -module-name EmberCoreGen -o "$work/gen" \
    "$here/main.swift" "$here/stubs.swift" \
    "$core/Localization/LocalizedStrings.swift" \
    "$core/Summary/BuiltinTemplates.swift"
mkdir -p "$crate/src/generated"
"$work/gen" "$crate/src/generated"
echo "generated: $crate/src/generated/{strings.rs,builtin_templates.rs}"
