#!/usr/bin/env bash
# Renders the Settings/Onboarding/What's New references with a scratch home (Core's TemplateStore and
# UserDefaults never touch the real ~/Library). Usage: run.sh <outdir> [filter]
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
OUT="${OUT:-$ROOT/rust/target/Settings/swiftui-ref-settings}"
SCRATCH="${SCRATCH_HOME:-/Users/kslff/ember-rs-lab/Settings/ref-home}"
rm -rf "$SCRATCH" && mkdir -p "$SCRATCH"
CFFIXED_USER_HOME="$SCRATCH" HOME="$SCRATCH" "$OUT/swiftui-ref-settings" render "$@"
