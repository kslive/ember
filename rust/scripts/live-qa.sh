#!/usr/bin/env bash
# Live QA pass of the Rust Ember dev build on the real bundled app (ticket T23).
#
#   scripts/live-qa.sh [--no-build] [--app <Ember RS.app>] [--scenarios S1,S2,…] [--out <dir>]
#
# Builds dist/dev (scripts/build-app.sh --flavor dev, CARGO_TARGET_DIR defaults to target/LiveQA),
# copies the bundle into the run directory and drives it through the scenarios below, one fresh
# launch per scenario (S9: two launches). Each launch:
#   * runs in its own temp home (CFFIXED_USER_HOME=HOME=<run>/<S>/home): an APFS clone of a seed
#     made once per run from the dev data (~/Library/Application Support/Ember RS: a consistent
#     ember.sqlite backup + Templates + models; ~/Library/Caches/Ember RS/models), never Secrets;
#   * uses the defaults suite com.kslff.ember.rs.LiveQA-tests, seeded from `defaults export
#     com.kslff.ember.rs` with QA overrides (no calendar/deferred processing/auto-update, export
#     into the temp home);
#   * is launched hidden and never activated (`open -n -g -j` via LaunchServices) with
#     EMBER_NO_PROMPTS=1, the synthetic recorder
#     (EMBER_BENCH_AUDIO, real time), a local mock DeepSeek on 127.0.0.1 (EMBER_BENCH_DEEPSEEK) and
#     muted call detection (EMBER_BENCH_MARKS) — no microphone, no prompts, no audio output, nothing
#     sent to the real DeepSeek API;
#   * runs an EMBER_DEV_ACTIONS script (verbs: src/dev.rs, src/qa.rs) whose step outcomes land in
#     results.jsonl; snapshots, `log show` (subsystem com.kslff.ember.rs) and panic.log are
#     collected per launch.
# Then scripts/live-qa-report.py writes a self-contained report.html (also copied to
# /Users/kslff/ember-rs-lab/LiveQA/latest-report.html). Exit status 1 when any step failed, the app
# crashed/panicked/hung or did not quit.
#
# Scenarios: S1 launch → Home · S2 Settings (every tab, toggles/segments/pickers/popovers ↔ prefs)
# · S3 sidebar search/select/rename/delete (Cancel + confirm paths) · S4 meeting details + summary
# editor ready + template popover · S5 record (timer, equalizer, live rows, pause/resume with the
# heartbeat, stop → processing → transcript + summary → export) · S6 live resize ×30 on Home,
# Settings and a meeting (no implicit animations, root == window) · S7 live overlay during
# recording (shown, expand/collapse) · S8 status/main menu items + keyboard shortcuts incl. the
# Russian layout · S9 quit during processing (drain) + relaunch. Opt-in: S5-real (real mic + one
# spoken phrase, run last) · X<anything> (ad-hoc repro: steps from $QA_ACTIONS after the boot steps;
# does not replace latest-report.html).
set -euo pipefail

cd "$(dirname "$0")/.."                       # → rust/
RUST_ROOT="$(pwd)"
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:$PATH"
LAB=/Users/kslff/ember-rs-lab
QA_ROOT="$LAB/LiveQA"
# S7 (live overlay) is opt-in (`--scenarios …,S7`) until showing the overlay no longer activates the
# hidden app (focus guard failure, run full-1): it would take the user's keyboard focus.
BUILD=1; APP_SRC="$RUST_ROOT/dist/dev/Ember RS.app"; SCENARIOS="S1,S2,S3,S4,S5,S6,S8,S9"; OUT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --no-build) BUILD=0; shift ;;
    --app) APP_SRC="$2"; BUILD=0; shift 2 ;;
    --scenarios) SCENARIOS="$2"; shift 2 ;;
    --help|-h) sed -n '2,/^set -euo/p' "$0" | sed '$d'; exit 0 ;;
    --out) OUT="$2"; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done

RUN="${OUT:-$QA_ROOT/runs/$(date +%Y%m%d-%H%M%S)}"
mkdir -p "$RUN"
RUN="$(cd "$RUN" && pwd)"
SUITE="com.kslff.ember.rs.LiveQA-tests"
DATA="$HOME/Library/Application Support/Ember RS"
MODELS_CACHE="$HOME/Library/Caches/Ember RS/models"
MIC_WAV="$LAB/Transcription/audio/ru16.wav"
SYS_WAV="$LAB/Transcription/audio/long_ru.wav"
SCENARIO_TIMEOUT="${SCENARIO_TIMEOUT:-420}"
echo "== live QA run → $RUN"

# --------------------------------------------------------------------------------------- build
if [ "$BUILD" = 1 ]; then
  echo "== building dev bundle"
  CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$RUST_ROOT/target/LiveQA}" scripts/build-app.sh --flavor dev 2>&1 | tail -5
fi
[ -d "$APP_SRC" ] || { echo "no app bundle at $APP_SRC" >&2; exit 2; }
APP="$RUN/Ember RS.app"
rm -rf "$APP"
ditto "$APP_SRC" "$APP"
BIN="$APP/Contents/MacOS/Ember RS"
[ -x "$BIN" ] || { echo "no app binary at $BIN" >&2; exit 2; }
codesign --verify --deep --strict "$APP"
BUILD_INFO="$(stat -f '%Sm' -t '%Y-%m-%d %H:%M:%S' "$BIN") $(shasum -a 256 "$BIN" | cut -c1-12)"
echo "   app: $APP ($BUILD_INFO)"
# Screen guard: any window of the app under test visible on a display fails the launch.
WATCH="$RUST_ROOT/target/qa-window-watch"
if [ ! -x "$WATCH" ] || [ "$RUST_ROOT/scripts/qa-window-watch.swift" -nt "$WATCH" ]; then
  swiftc -O -o "$WATCH" "$RUST_ROOT/scripts/qa-window-watch.swift"
fi

# --------------------------------------------------------------------------------------- seed
SEED="$RUN/seed-home"
seed_home() {
  local sup="$SEED/Library/Application Support/Ember RS" caches="$SEED/Library/Caches/Ember RS"
  rm -rf "$SEED"
  mkdir -p "$sup" "$caches" "$SEED/Library/Preferences" "$SEED/Library/Logs" "$SEED/export"
  sqlite3 "file:$DATA/ember.sqlite?mode=ro" ".backup '$sup/ember.sqlite'"
  [ -d "$DATA/Templates" ] && cp -c -R "$DATA/Templates" "$sup/Templates"
  [ -d "$DATA/models" ] && cp -c -R "$DATA/models" "$sup/models"
  [ -d "$MODELS_CACHE" ] && cp -c -R "$MODELS_CACHE" "$caches/models"
  local exported="$RUN/defaults-export.plist" plist="$SEED/Library/Preferences/$SUITE"
  defaults export com.kslff.ember.rs "$exported"
  defaults import "$plist" "$exported"
  defaults delete "$plist" "NSWindow Frame main" 2>/dev/null || true
  defaults delete "$plist" NSOSPLastRootDirectory 2>/dev/null || true
  defaults write "$plist" ember.onboarded -bool true
  defaults write "$plist" ember.language -string ru
  defaults write "$plist" ember.calendarTitles -bool false
  defaults write "$plist" ember.summaryTemplate -string standard   # S2 picks «Демо» from «Стандартный»
  defaults write "$plist" ember.deferredProcessing -bool false
  defaults write "$plist" ember.notifyOnStart -bool false
  defaults write "$plist" ember.liveOverlay -bool false
  defaults write "$plist" ember.autoSummary -bool true
  defaults write "$plist" ember.update.autoUpdate -bool false
  defaults write "$plist" ember.launchAtLoginDefaulted -bool true
  defaults write "$plist" ember.purgedDemo -bool true
  defaults write "$plist" ember.exportFolder -string "__HOME__/export"
}
echo "== seeding test home from the dev data"
seed_home
# The newest meeting (sidebar row "HH:mm — <title>") for the sidebar scenario; wildcard
# characters in the title are replaced by `?`.
LATEST_TITLE="$(sqlite3 "file:$SEED/Library/Application Support/Ember RS/ember.sqlite?mode=ro" \
  "select title from meeting order by createdAt desc limit 1" | tr '*?#;' '????' | cut -c1-80)"
LATEST_QUERY="$(printf '%s' "$LATEST_TITLE" | awk '{print $1}')"
echo "   newest meeting: '$LATEST_TITLE' (search '$LATEST_QUERY')"

# Per-launch home: APFS clone of the seed with the export folder rewritten to that home.
# cfprefsd ignores CFFIXED_USER_HOME: `defaults` on "<home>/Library/Preferences/$SUITE" and the
# app itself both land in the real ~/Library/Preferences/$SUITE.plist (QA-only domain), which
# would leak state between launches (S2's template choice). Every launch therefore restarts the
# suite from the seed snapshot.
SEED_PREFS="$RUN/seed-prefs.plist"
defaults export "$SUITE" "$SEED_PREFS"
make_home() {  # $1 = home
  rm -rf "$1"
  cp -c -R "$SEED" "$1"
  defaults delete "$SUITE" >/dev/null 2>&1 || true
  defaults import "$SUITE" "$SEED_PREFS"
  defaults write "$SUITE" ember.exportFolder -string "$1/export"
}

# --------------------------------------------------------------------------------------- mock
MOCK_PY="$RUN/mock_deepseek.py"
cat > "$MOCK_PY" <<'PY'
import json, sys
from http.server import BaseHTTPRequestHandler, HTTPServer
SUMMARY = ("# Обсуждение планов команды\n\n## Кратко\nКоманда обсудила планы и договорилась о следующих шагах.\n\n"
           "## Решения\n- Продолжить работу по плану.\n\n## Задачи\n- [ ] Подготовить отчёт")
class H(BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def reply(self):
        n = int(self.headers.get("Content-Length") or 0)
        if n: self.rfile.read(n)
        if self.path.endswith("/models"):
            body = {"object": "list", "data": [{"id": "deepseek-chat", "object": "model", "owned_by": "deepseek"}]}
        else:
            body = {"id": "x", "object": "chat.completion", "model": "deepseek-chat", "choices": [
                {"index": 0, "finish_reason": "stop", "message": {"role": "assistant", "content": SUMMARY}}]}
        data = json.dumps(body).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)
    do_GET = do_POST = reply
srv = HTTPServer(("127.0.0.1", 0), H)
open(sys.argv[1], "w").write(str(srv.server_address[1]))
srv.serve_forever()
PY
rm -f "$RUN/mock.port"
python3 "$MOCK_PY" "$RUN/mock.port" & MOCK_PID=$!
for _ in $(seq 50); do [ -s "$RUN/mock.port" ] && break; sleep 0.1; done
[ -s "$RUN/mock.port" ] || { echo "mock DeepSeek did not start" >&2; exit 2; }
MOCK_URL="http://127.0.0.1:$(cat "$RUN/mock.port")"

# One Ember RS copy at a time across agents: hold the shared launch lock for the launches.
rm -f "$RUN/.locked"
/usr/bin/lockf -k /tmp/ember-rs-launch.lock /bin/sh -c "touch '$RUN/.locked'; while kill -0 $$ 2>/dev/null; do sleep 1; done" &
echo "== waiting for /tmp/ember-rs-launch.lock"
while [ ! -e "$RUN/.locked" ]; do sleep 1; done

PID=""
cleanup() {
  [ -n "$PID" ] && kill "$PID" 2>/dev/null || true
  kill "$MOCK_PID" 2>/dev/null || true
}
trap cleanup EXIT

# --------------------------------------------------------------------------------------- launch
# run_app <dir> <home> <actions> [timeout] — one launch; writes <dir>/{results.jsonl,snaps/,os.log,
# panic.log,meta.json}.
run_app() {
  local dir="$1" home="$2" actions="$3" timeout="${4:-$SCENARIO_TIMEOUT}"
  mkdir -p "$dir/snaps"
  rm -f "$dir/results.jsonl"
  local start; start="$(date '+%Y-%m-%d %H:%M:%S')"
  local t0; t0="$(python3 -c 'import time; print(time.time())')"
  # Synthetic recorder unless REAL_CAPTURE=1 (S5-real: the real mic + system-audio tap).
  local audio=(--env "EMBER_BENCH_AUDIO=$MIC_WAV|$SYS_WAV" --env EMBER_BENCH_SPEED=1)
  [ "${REAL_CAPTURE:-0}" = 1 ] && audio=()
  # QA_TRACE_RENDER=1: ember-ui render trace (EMBER_UI_TRACE_RENDER) → <dir>/stderr.log.
  local trace=()
  [ "${QA_TRACE_RENDER:-0}" = 1 ] && trace=(--stderr "$dir/stderr.log" --env EMBER_UI_TRACE_RENDER=1)
  open -n -g -j ${trace[@]+"${trace[@]}"} \
    --env "CFFIXED_USER_HOME=$home" --env "HOME=$home" --env "EMBER_DEFAULTS_SUITE=$SUITE" \
    --env EMBER_NO_PROMPTS=1 ${audio[@]+"${audio[@]}"} \
    --env "EMBER_BENCH_DEEPSEEK=$MOCK_URL" --env "EMBER_BENCH_MARKS=$dir/marks.txt" \
    --env "EMBER_QA_RESULTS=$dir/results.jsonl" --env "EMBER_DEV_SNAP_DIR=$dir/snaps" \
    --env "EMBER_DEV_ACTIONS=$actions" \
    -a "$APP"
  PID=""
  for _ in $(seq 100); do
    PID="$(pgrep -nf "^$BIN\$" || true)"
    [ -n "$PID" ] && break
    sleep 0.2
  done
  local status="started" exit_at=""
  if [ -z "$PID" ]; then
    status="did-not-start"
  else
    "$WATCH" "$PID" "$dir/results.jsonl" "$(basename "$dir")" &
    local deadline=$(( $(date +%s) + timeout ))
    while kill -0 "$PID" 2>/dev/null; do
      if grep -q '"done": *true' "$dir/results.jsonl" 2>/dev/null; then
        # The script ended (normally with `quit`): the app must exit by itself (quit drain ≤ ~10 s).
        local quit_deadline=$(( $(date +%s) + 60 ))
        while kill -0 "$PID" 2>/dev/null && [ "$(date +%s)" -lt "$quit_deadline" ]; do sleep 0.2; done
        break
      fi
      if [ "$(date +%s)" -ge "$deadline" ]; then status="timeout"; break; fi
      sleep 0.5
    done
    exit_at="$(python3 -c 'import time; print(time.time())')"
    if kill -0 "$PID" 2>/dev/null; then
      [ "$status" = started ] && status="did-not-quit"
      sample "$PID" 3 -file "$dir/hang-sample.txt" >/dev/null 2>&1 || true
      kill "$PID" 2>/dev/null || true
      sleep 1
      kill -9 "$PID" 2>/dev/null || true
    elif grep -q '"done": *true' "$dir/results.jsonl" 2>/dev/null; then
      status="exited"
    else
      status="crashed"
    fi
  fi
  PID=""
  sleep 1
  log show --start "$start" --style compact --info --debug \
    --predicate 'subsystem == "com.kslff.ember.rs" OR (process == "Ember RS" AND messageType >= 16)' \
    > "$dir/os.log" 2>/dev/null || true
  local plog="$home/Library/Logs/Ember RS/panic.log"
  [ -s "$plog" ] && cp "$plog" "$dir/panic.log"
  local crash=""
  crash="$(find "$HOME/Library/Logs/DiagnosticReports" -name 'Ember RS*' -newermt "$start" 2>/dev/null | head -1 || true)"
  [ -n "$crash" ] && cp "$crash" "$dir/" && crash="$dir/$(basename "$crash")"
  python3 - "$dir/meta.json" "$status" "$t0" "${exit_at:-0}" "$crash" "$actions" <<'PY'
import json, sys
path, status, t0, t1, crash, actions = sys.argv[1:]
json.dump({"status": status, "launched": float(t0), "exited": float(t1), "crash_report": crash or None,
           "actions": actions.split(";")}, open(path, "w"), ensure_ascii=False, indent=1)
PY
  local nfail; nfail="$(grep -c '"ok": *false' "$dir/results.jsonl" 2>/dev/null || true)"
  echo "   $(basename "$dir"): $status, ${nfail:-0} failed step(s)"
}

# --------------------------------------------------------------------------------------- scenarios
# Steps are `;`-separated; `~` = case-insensitive wildcard text (`*`, `?`, `#` = digit), `|>`/`|<`/
# `|^`/`|v` = the nearest button in that direction of the text, `[n]` = n-th match ([-1] last).
BOOT="heartbeat;until:30:assert-root;until:10:assert-route:home"
ROW="~##:## — "

s1() {
  echo "scenario:S1;$BOOT;until:10:assert-text:~Готов к записи;assert-root;assert-no-animations;snap:S1_home;dump:S1_home"
  echo ";assert-hit:~*чтобы начать|^;assert-hit:~Настройки;assert-hit:~Главная"
  echo ";assert-menu:status=Начать запись|---|Настройки|Показать Ember|---|Выйти из Ember;heartbeat:check;quit"
}

toggle() {  # $1 = label pattern, $2 = pref key, $3 = value after the first click, $4 = value after the second
  echo ";assert-hit:$1|>;click:$1|>;until:2:assert-pref:$2=$3;snap:S2_${2#ember.}_$3;click:$1|>;until:2:assert-pref:$2=$4"
}

s2() {
  echo "scenario:S2;$BOOT;resize:1100,1000,1;click:~Настройки;until:3:assert-route:settings;until:3:assert-text:~Общие"
  echo ";snap:S2_general;dump:S2_general;assert-no-animations"
  # General: theme segments, accent swatch, interface language, toggles.
  echo ";click:~Тёмная;until:2:assert-pref:ember.theme=dark;snap:S2_theme_dark"
  echo ";click:~Светлая;until:2:assert-pref:ember.theme=light;snap:S2_theme_light"
  echo ";click:~Авто;until:2:assert-pref:ember.theme=auto"
  echo ";click:~Акцентный цвет@1,65;until:2:assert-pref:ember.accent=emerald;snap:S2_accent;click:~Акцентный цвет@91,65;until:2:assert-pref:ember.accent=violet"
  echo ";click:~*English;until:2:assert-pref:ember.language=en;until:3:assert-text:~General;snap:S2_lang_en"
  echo ";click:~*Русский;until:2:assert-pref:ember.language=ru;until:3:assert-text:~Общие"
  toggle "~Системные уведомления" ember.notifications false true
  toggle "~Названия встреч из Календаря" ember.calendarTitles true false
  echo ";click:~Запускать при входе в macOS|>;wait:1;snap:S2_login"
  # Recording: toggles, overlay model segments, microphone popover.
  echo ";heartbeat:check;click:~Запись;until:3:assert-text:~Уведомление о начале записи;heartbeat:check;snap:S2_recording;dump:S2_recording"
  toggle "~Уведомление о начале записи" ember.notifyOnStart true false
  toggle "~Отложенная обработка*" ember.deferredProcessing true false
  echo ";click:~Лайв-контекст поверх экрана|>;until:2:assert-pref:ember.liveOverlay=true;until:3:assert-text:~Облако;snap:S2_overlay_on"
  echo ";click:~Локально;until:2:assert-pref:ember.liveOverlayModel=local"
  echo ";click:~Авто;until:2:assert-pref:ember.liveOverlayModel=auto"
  echo ";click:~Лайв-контекст поверх экрана|>;until:2:assert-pref:ember.liveOverlay=false;until:3:assert-no-text:~Облако"
  # Popovers present only from a visible window: the main window is ordered in at the back at
  # (-30000, -30000) (offscreen:on — off every screen, never key/active) and out again after.
  echo ";offscreen:on;click:~Микрофон|v;until:3:assert-popover:open;assert-text:~Микрофон по умолчанию[1]"
  echo ";snap-others:S2_mic_popover;dump:S2_mic_popover;click:~Микрофон по умолчанию[1];until:3:assert-popover:closed;offscreen:off"
  # Transcription: native speech-language pop-up.
  echo ";heartbeat:check;click:~Распознавание;until:3:assert-text:~Модель распознавания речи;heartbeat:check;snap:S2_transcription;dump:S2_transcription"
  echo ";choose:popup[0]=Английский;until:2:assert-pref:ember.tinyASRLanguage=en;choose:popup[0]=Русский;until:2:assert-pref:ember.tinyASRLanguage=ru"
  # Summary: auto-summary toggle, default-template popover.
  echo ";heartbeat:check;click:~Саммари;until:3:assert-text:~Автоматически создавать саммари*;heartbeat:check;snap:S2_summary;dump:S2_summary"
  toggle "~Автоматически создавать саммари*" ember.autoSummary false true
  # The picker shows the current template («Стандартный»); popover rows read «<name>, <description>».
  echo ";reveal:~Шаблон по умолчанию;until:2:assert-hit:Стандартный"
  echo ";offscreen:on;click:Стандартный;until:3:assert-popover:open;assert-text:~Демо,*;snap-others:S2_template_popover;dump:S2_template_popover"
  echo ";click:~Демо,*;until:2:assert-pref:ember.summaryTemplate!=standard;until:3:assert-popover:closed;offscreen:off"
  # Updates: auto-update toggle (no network actions).
  echo ";heartbeat:check;click:~Обновления;until:3:assert-text:~Проверять обновления автоматически;heartbeat:check;snap:S2_updates"
  toggle "~Проверять обновления автоматически" ember.update.autoUpdate true false
  echo ";heartbeat:check;quit"
}

s3() {
  local row="$ROW$LATEST_TITLE"
  echo "scenario:S3;$BOOT;resize:1100,800,1;snap:S3_start;dump:S3_start"
  # Search/cancel paths fill fields without focus; the Save path types into the focused field
  # (synthetic click + insertText — the full-3 activation regression; guards must stay clean).
  echo ";fill:field[0]=$LATEST_QUERY;until:3:assert-text:$row;snap:S3_search"
  echo ";fill:field[0]=zzqa-nothing;until:3:assert-text:~Ничего не найдено*;snap:S3_search_empty"
  echo ";fill:field[0]=;until:3:assert-no-text:~Ничего не найдено*"
  echo ";click:$row;until:3:assert-route:meetings;snap:S3_selected"
  echo ";context:$row=Переименовать;until:3:assert-text:~Переименовать встречу;snap:S3_rename_dialog;dump:S3_rename_dialog"
  echo ";fill:field[-1]=QA renamed;click:~Отмена;until:3:assert-no-text:~Переименовать встречу;assert-text:$row"
  echo ";context:$row=Переименовать;until:3:assert-text:~Переименовать встречу;focus:field[-1]=click;set-text:QA renamed"
  echo ";click:~Сохранить;until:3:assert-text:${ROW}QA renamed;snap:S3_renamed"
  echo ";context:${ROW}QA renamed=Удалить;until:3:assert-text:~Удалить встречу?;snap:S3_delete_dialog;dump:S3_delete_dialog"
  echo ";click:~Отмена;until:3:assert-no-text:~Удалить встречу?;assert-text:${ROW}QA renamed"
  echo ";context:${ROW}QA renamed=Удалить;until:3:assert-text:~Удалить встречу?;click:~Удалить"
  echo ";until:3:assert-no-text:${ROW}QA renamed;snap:S3_deleted;heartbeat:check;quit"
}

s4() {
  echo "scenario:S4;$BOOT;open:0;until:3:assert-route:meetings;until:20:assert-editor-ready;snap:S4_details;dump:S4_details"
  echo ";assert-no-animations;assert-hit:~саммари|>"
  echo ";offscreen:on;click:~саммари|>;until:3:assert-popover:open;assert-text:~1-на-1,*;snap-others:S4_template_popover;dump:S4_template_popover"
  echo ";click:~1-на-1,*;until:3:assert-popover:closed;offscreen:off;wait:1;snap:S4_template_chosen;dump:S4_template_chosen"
  echo ";until:240:assert-state:idle;assert-meeting:selected=summary;until:20:assert-editor-ready;snap:S4_regenerated"
  echo ";heartbeat:check;quit"
}

s5() {
  echo "scenario:S5;$BOOT;until:10:assert-text:~Готов к записи;click:~*чтобы начать|^;until:5:assert-state:recording"
  echo ";until:5:assert-text:~Идёт запись;snap:S5_recording;dump:S5_recording"
  echo ";watch-text:6:~##:##[0];watch-pixels:8:~##:##[-1]|<@-150,0&200x60"
  # Live rows: speaker tags «[Я]» (microphone) and «[С]» (system audio).
  echo ";until:40:assert-text:[Я];until:20:assert-text:[С];snap:S5_live_rows;dump:S5_live_rows"
  echo ";click:~Идёт запись|>;until:3:assert-state:paused;snap:S5_paused;heartbeat:check;wait:3"
  echo ";click:~Идёт запись|>;until:3:assert-state:recording;heartbeat:check;wait:4;watch-text:4:~##:##[0]"
  echo ";click:~##:##[-1]|<;until:5:assert-state:processing;snap:S5_processing;dump:S5_processing"
  echo ";until:240:assert-state:idle;assert-meeting:latest=transcript,summary;assert-export:latest;snap:S5_done"
  echo ";heartbeat:check;quit"
}

s6() {
  echo "scenario:S6;$BOOT;wait:1;resize:1400,900,30;assert-root;assert-no-animations;snap:S6_home_big"
  echo ";resize:920,600,30;assert-root;snap:S6_home_small"
  echo ";route:settings;wait:1;resize:1300,1000,30;assert-root;snap:S6_settings_big;resize:920,600,30;snap:S6_settings_small"
  echo ";open:0;until:20:assert-editor-ready;resize:1400,900,30;assert-root;snap:S6_meeting_big"
  echo ";resize:920,600,30;assert-root;snap:S6_meeting_small;heartbeat:check;quit"
}

s7() {
  echo "scenario:S7;$BOOT;record:start;until:5:assert-state:recording;until:30:assert-overlay:shown;dump:S7_overlay"
  echo ";click:LIVE;wait:1;dump:S7_expanded;assert-overlay:shown"
  echo ";record:stop;until:10:assert-overlay:hidden;until:240:assert-state:idle;heartbeat:check;quit"
}

s8() {
  echo "scenario:S8;$BOOT;assert-menu:status=Начать запись|---|Настройки|Показать Ember|---|Выйти из Ember"
  echo ";menu:status/Начать запись;until:5:assert-state:recording;assert-activated"
  echo ";assert-menu:status=Пауза записи|Остановить запись|---|Настройки|Показать Ember|---|Выйти из Ember"
  echo ";menu:status/Пауза записи;until:3:assert-state:paused;assert-menu:status=~Продолжить запись|*"
  echo ";menu:status/Продолжить запись;until:3:assert-state:recording"
  echo ";menu:status/Остановить запись;until:5:assert-state:processing;assert-activated"
  echo ";menu:status/Настройки;until:3:assert-route:settings;assert-activated"
  echo ";menu:status/Показать Ember;assert-activated;menu:main/Window/Ember;assert-activated"
  echo ";until:240:assert-state:idle"
  # Keyboard: synthesized key events through NSApp.sendEvent (the hidden app has no key window,
  # so the main window reports key for the dispatch — real key-window routing is a manual check).
  echo ";route:home;key:cmd+,;until:2:assert-route:settings;route:home;key:cmd+б;until:2:assert-route:settings"
  echo ";route:home;key:cmd+r;until:5:assert-state:recording;wait:4;key:cmd+к;until:5:assert-state:processing"
  # ⌘F focusing the search field needs a real key window: manual check. Esc in the search field
  # goes through the field editor (focus: = makeFirstResponder in the non-key window, guard-clean)
  # → cancelOperation: → the field's delegate.
  echo ";until:240:assert-state:idle;route:home;fill:field[0]=zzqa;until:2:assert-text:~Ничего не найдено*"
  echo ";focus:field[0];key:esc;until:2:assert-no-text:~Ничего не найдено*"
  echo ";heartbeat:check;quit"
}

# S5-real (opt-in, run last, needs the "Ember RS" mic + system-audio permission): the user's config
# (TinyASR tinyasr-en-ru-uk, ru) with REAL capture, ~12 s recording during which ONE short Russian
# phrase plays through the speakers (`say -v Milena` → `afplay -v 0.4`), then stop → processing →
# transcript in the temp-home DB must contain the phrase's words, meeting view, mock summary.
PHRASE="Проверка распознавания речи для Ember"
s5real() {
  echo "scenario:S5-real;$BOOT;until:10:assert-text:~Готов к записи;click:~*чтобы начать|^;until:5:assert-state:recording"
  echo ";snap:S5r_recording;log:phrase-now;wait:12;dump:S5r_live;snap:S5r_live"
  echo ";click:~##:##[-1]|<;until:5:assert-state:processing;until:240:assert-state:idle"
  echo ";assert-meeting:latest=transcript,summary;select:0;until:20:assert-editor-ready;snap:S5r_meeting;heartbeat:check;quit"
}

# Plays the phrase once the app logs `phrase-now` (announced on the dashboard first).
s5real_audio() {  # $1 = dir
  local dir="$1"
  say -v Milena -o "$dir/phrase.aiff" "$PHRASE"
  ~/.local/bin/orca-progress activity add "Через минуту короткая фраза из динамиков — это проверка распознавания" --ticket T23 >/dev/null 2>&1 || true
  for _ in $(seq 120); do
    grep -q '"step": *"log:phrase-now"' "$dir/results.jsonl" 2>/dev/null && break
    sleep 0.5
  done
  sleep 2
  afplay -v 0.4 "$dir/phrase.aiff"
}

# DB check of the final transcript + the mic/system RMS log lines → extra results lines.
s5real_check() {  # $1 = dir, $2 = home
  local dir="$1" home="$2"
  local text; text="$(sqlite3 "file:$home/Library/Application Support/Ember RS/ember.sqlite?mode=ro" \
    "select group_concat(s.text, ' ') from segment s join meeting m on m.id = s.meetingId where m.createdAt = (select max(createdAt) from meeting)")"
  local rms; rms="$(grep -E 'peak=|channels mic=' "$dir/os.log" | sed 's/^.*\] //' | tail -8 | tr '\n' ' ')"
  python3 - "$dir/results.jsonl" "$text" "$PHRASE" "$rms" <<'PY'
import json, re, sys, time
path, text, phrase, rms = sys.argv[1:]
words = [w for w in re.findall(r"\w+", phrase.lower()) if len(w) > 3]
hit = [w[:5] for w in words if w[:5] in text.lower()]
ok = len(hit) >= max(1, len(words) // 2)
with open(path, "a") as f:
    f.write(json.dumps({"t": time.time(), "scenario": "S5-real", "i": 900, "step": "db:final transcript contains the phrase",
                        "ok": ok, "detail": f"{len(hit)}/{len(words)} words; transcript: {text[:300]!r}", "ms": 0}) + "\n")
    f.write(json.dumps({"t": time.time(), "scenario": "S5-real", "i": 901, "step": "log:mic/system RMS",
                        "ok": bool(rms.strip()), "detail": rms[:900] or "no RMS lines", "ms": 0}) + "\n")
PY
}

s9a() {
  echo "scenario:S9;$BOOT;record:start;until:5:assert-state:recording;wait:8;record:stop;until:10:assert-state:processing"
  echo ";snap:S9_processing;quit"
}

s9b() {
  echo "scenario:S9-relaunch;$BOOT;until:240:assert-state:idle;assert-meeting:latest=transcript;snap:S9_relaunched;heartbeat:check;quit"
}

join() { tr -d '\n'; }

IFS=',' read -r -a LIST <<< "$SCENARIOS"
for scn in "${LIST[@]}"; do
  dir="$RUN/$scn"; home="$dir/home"
  rm -rf "$dir"; mkdir -p "$dir"
  make_home "$home"
  echo "== $scn"
  case "$scn" in
    S1) run_app "$dir" "$home" "$(s1 | join)" ;;
    S2) run_app "$dir" "$home" "$(s2 | join)" ;;
    S3) run_app "$dir" "$home" "$(s3 | join)" ;;
    S4) run_app "$dir" "$home" "$(s4 | join)" ;;
    S5) run_app "$dir" "$home" "$(s5 | join)" ;;
    S6) run_app "$dir" "$home" "$(s6 | join)" ;;
    S7)
      defaults write "$home/Library/Preferences/$SUITE" ember.liveOverlay -bool true
      run_app "$dir" "$home" "$(s7 | join)" ;;
    S8) run_app "$dir" "$home" "$(s8 | join)" ;;
    S9)
      run_app "$dir/1-quit" "$home" "$(s9a | join)" 120
      run_app "$dir/2-relaunch" "$home" "$(s9b | join)" ;;
    S5-real)
      s5real_audio "$dir" &
      REAL_CAPTURE=1 run_app "$dir" "$home" "$(s5real | join)"
      wait "$!" 2>/dev/null || true
      s5real_check "$dir" "$home" ;;
    X*)  # ad-hoc repro: the steps come from $QA_ACTIONS (`;`-separated, same verbs).
      [ -n "${QA_ACTIONS:-}" ] || { echo "$scn needs QA_ACTIONS" >&2; exit 2; }
      run_app "$dir" "$home" "scenario:$scn;$BOOT;$QA_ACTIONS" ;;
    *) echo "unknown scenario $scn" >&2; exit 2 ;;
  esac
done

# --------------------------------------------------------------------------------------- report
set +e
python3 "$RUST_ROOT/scripts/live-qa-report.py" "$RUN" --app "$APP_SRC" --build "$BUILD_INFO"
rc=$?
set -e
case "$SCENARIOS" in X*) ;; *) cp "$RUN/report.html" "$QA_ROOT/latest-report.html" ;; esac
echo "→ $RUN/report.html"
exit $rc
