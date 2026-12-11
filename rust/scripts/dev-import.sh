#!/usr/bin/env bash
# Copy the installed Ember's data into the side-by-side dev build "Ember RS".
#
#   scripts/dev-import.sh [--verify <dir>]
#
# Clones (APFS clonefile — no extra disk space) from the installed Ember, read-only:
#   ~/Library/Application Support/Ember/{ember.sqlite, Templates/, models/{gigaam,tinyasr,argmaxinc}}
#     → ~/Library/Application Support/Ember RS/…   (DB via a lock-free snapshot + SQLite backup API)
#   ~/Library/Caches/models/<repo of every summary model>  → ~/Library/Caches/Ember RS/models/<repo>
#   defaults com.kslff.ember → com.kslff.ember.rs, except ember.update.*, ember.exportFolder and
#     window frames; sets ember.launchAtLoginDefaulted = true in the dev domain
#   Secrets/deepseek-api-key → re-encrypted with the dev salt
# Existing dev models are kept; the dev DB, Templates and defaults are overwritten.
# The Rust code asserts every write target is an Ember RS path / the com.kslff.ember.rs domain.
#
# --verify <dir>: write SHA-256 manifests of the installed Ember's files and defaults before and
# after the import into <dir> and fail if anything changed.
set -euo pipefail

cd "$(dirname "$0")/.."                       # → rust/
RUST_ROOT="$(pwd)"
export PATH="$HOME/.cargo/bin:$PATH"

VERIFY_DIR=""
while [ $# -gt 0 ]; do
  case "$1" in
    --verify) VERIFY_DIR="$2"; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

if pgrep -f "Ember RS.app/Contents/MacOS/Ember RS" >/dev/null 2>&1; then
  echo "Ember RS is running — quit it first (the import replaces its database)." >&2
  exit 1
fi

SRC_AS="$HOME/Library/Application Support/Ember"
SRC_MLX="$HOME/Library/Caches/models"

manifest() { # <out file>
  {
    for root in "$SRC_AS" "$SRC_MLX"; do
      [ -d "$root" ] || continue
      find "$root" -type f -print0 | sort -z | xargs -0 shasum -a 256
    done
    echo "defaults $(defaults export com.kslff.ember - 2>/dev/null | shasum -a 256 | cut -d' ' -f1)"
  } > "$1"
}

if [ -n "$VERIFY_DIR" ]; then
  mkdir -p "$VERIFY_DIR"
  manifest "$VERIFY_DIR/before.sha256"
fi

export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$RUST_ROOT/target/dev-tools}"
# Dev flavor only (no `prod` feature): the binary itself refuses to run otherwise.
cargo build --quiet --release -p ember-store --bin ember-dev-import
"$CARGO_TARGET_DIR/release/ember-dev-import"

if [ -n "$VERIFY_DIR" ]; then
  manifest "$VERIFY_DIR/after.sha256"
  if diff -u "$VERIFY_DIR/before.sha256" "$VERIFY_DIR/after.sha256" > "$VERIFY_DIR/diff.txt"; then
    echo "verify: installed Ember data unchanged ($(wc -l < "$VERIFY_DIR/before.sha256" | tr -d ' ') entries)"
  else
    echo "verify: installed Ember data CHANGED during the import — see $VERIFY_DIR/diff.txt" >&2
    echo "        (the running Ember itself may have written, e.g. live.log or ember.update.lastCheck)" >&2
    exit 1
  fi
fi
