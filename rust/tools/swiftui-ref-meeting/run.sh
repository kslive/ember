#!/usr/bin/env bash
# Renders the meeting references into rust/target/Meeting/swiftui-ref-meeting (or $1).
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
BIN="${OUT:-$ROOT/rust/target/Meeting/swiftui-ref-meeting-bin}/swiftui-ref-meeting"
DEST="${1:-$ROOT/rust/target/Meeting/swiftui-ref-meeting}"
SCRATCH_HOME="${SCRATCH_HOME:-/Users/kslff/ember-rs-lab/Meeting/home}"
mkdir -p "$SCRATCH_HOME"
CFFIXED_USER_HOME="$SCRATCH_HOME" "$BIN" render "$DEST" ${2:+"$2"}
