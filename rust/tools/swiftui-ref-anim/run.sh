#!/usr/bin/env bash
# Captures the SwiftUI animation scenarios with a scratch home (Core's TemplateStore / UserDefaults never touch
# the real ~/Library). Usage: run.sh <outdir> [filter[,filter…]]
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
OUT="${OUT:-$ROOT/rust/target/AnimFidelity/swiftui-ref-anim}"
SCRATCH="${SCRATCH_HOME:-/Users/kslff/ember-rs-lab/AnimFidelity/ref-home}"
rm -rf "$SCRATCH" && mkdir -p "$SCRATCH"
CFFIXED_USER_HOME="$SCRATCH" HOME="$SCRATCH" "$OUT/swiftui-ref-anim" capture "$@"
