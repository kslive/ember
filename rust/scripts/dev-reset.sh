#!/usr/bin/env bash
# Reset the side-by-side dev build "Ember RS" to a fresh install (onboarding starts again).
#
#   scripts/dev-reset.sh [--keep-models]
#
# Removes ONLY Ember RS state:
#   ~/Library/Application Support/Ember RS      (DB, Secrets, Templates, models, live.log)
#   ~/Library/Caches/Ember RS                   (rec/, MLX models; kept with --keep-models)
#   ~/Library/Caches/com.kslff.ember.rs, ~/Library/HTTPStorages/com.kslff.ember.rs,
#   ~/Library/WebKit/com.kslff.ember.rs         (URL cache / cookies / editor WebKit data)
#   defaults domain com.kslff.ember.rs
# Never touches the installed Ember (com.kslff.ember, …/Ember, ~/Library/Caches/models) nor the
# dev export folder ~/Documents/Ember RS. The login item / TCC grants of Ember RS are left to the
# system (System Settings).
set -euo pipefail

KEEP_MODELS=0
while [ $# -gt 0 ]; do
  case "$1" in
    --keep-models) KEEP_MODELS=1; shift ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

if pgrep -f "Ember RS.app/Contents/MacOS/Ember RS" >/dev/null 2>&1; then
  echo "Ember RS is running — quit it first." >&2
  exit 1
fi

DOMAIN="com.kslff.ember.rs"
remove() { # <path> — only paths that name the dev app
  local p="$1"
  case "$p" in
    *"/Ember RS"|*"/Ember RS/"*|*"/$DOMAIN") ;;
    *) echo "refusing to remove non-dev path: $p" >&2; exit 1 ;;
  esac
  if [ -e "$p" ]; then rm -rf -- "$p"; echo "removed $p"; fi
}

remove "$HOME/Library/Application Support/Ember RS"
if [ "$KEEP_MODELS" = 1 ]; then
  CACHES="$HOME/Library/Caches/Ember RS"
  if [ -d "$CACHES" ]; then
    find "$CACHES" -mindepth 1 -maxdepth 1 ! -name models -print0 | while IFS= read -r -d '' p; do remove "$p"; done
  fi
else
  remove "$HOME/Library/Caches/Ember RS"
fi
remove "$HOME/Library/Caches/$DOMAIN"
remove "$HOME/Library/HTTPStorages/$DOMAIN"
remove "$HOME/Library/WebKit/$DOMAIN"

if defaults read "$DOMAIN" >/dev/null 2>&1; then
  defaults delete "$DOMAIN"
  echo "deleted defaults domain $DOMAIN"
fi
