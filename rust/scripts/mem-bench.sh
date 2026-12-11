#!/usr/bin/env bash
# Memory bench of the Rust Ember dev build (ticket T25).
#
#   scripts/mem-bench.sh [--app <Ember RS.app>] [--out <dir>] [--scenarios idle,meetings,cycles]
#                        [--summary mock|local] [--asr tinyasr|gigaam] [--cycles N] [--visible]
#                        [--stacks] [--swift] [--hold] [--data <AppSupport dir>] [--audio <mic.wav|sys.wav>]
#   scenarios: idle, meetings, routes, cycles, soak
#
# Every scenario launches a fresh, hidden (`open -n -g -j`) instance of --app (default: a copy of
# dist/dev/Ember RS.app made under --out) in an isolated home (CFFIXED_USER_HOME + HOME) and the
# bench defaults suite, one copy at a time machine-wide (shared lock /tmp/ember-rs-launch.lock):
#   idle      Home, sampled 30 s after launch.
#   meetings  opens the 5 newest meetings with a summary (summary editor = WKWebView) one after
#             another, sampled on the 5th, then back to Home, sampled 30 s later.
#   routes    route switches (Home ↔ Settings ↔ meeting details): main-thread / process CPU per switch.
#   soak      ≥ 2 h of use: --cycles N (default 30) × (record 2–5 min of synthetic audio at 4× →
#             transcribe → summarize → open 2 meetings → Settings → Home → 160 s idle); samples
#             start/c10/c20/c30…/end, the 4 Hz timeline gives the curve (soak/curve.tsv, every 30 s).
#   cycles    N × (record synthetic audio → stop → transcribe → summarize), sampled 30 s after each
#             cycle; a 4 Hz sampler records the peak of the transcription and summary phases.
# The isolated home gets a consistent copy of the dev data (~/Library/Application Support/Ember RS:
# ember.sqlite + Templates, never Secrets) and symlinks to the lab model copies. Summaries use a
# local mock DeepSeek server (--summary mock, default) or the lab Qwen3 4B (--summary local).
# Nothing is ever sent to the real DeepSeek API; no microphone, no prompts, call events muted.
#
# Each sample records phys_footprint (what Activity Monitor's "Memory" shows) of the app and of
# the WebKit helper processes it is responsible for (proc_pid_rusage, never suspends the app) and
# `footprint` categories. Only the last sample of a scenario, right before the app is killed, adds
# `vmmap --summary`, heap class counts and `leaks` (they suspend the app for seconds; --stacks:
# MallocStackLogging for leak backtraces — inflates memory, don't compare those numbers).
# --swift adds a passive, read-only phys_footprint reading of the running /Applications/Ember.app
# (never launched/driven).
# --hold leaves the last scenario's app running (pid printed) for manual heap/vmmap digging.
# Results: <out>/results.tsv and <out>/<scenario>/{timeline.tsv,marks.txt,<label>.*}.
set -euo pipefail

cd "$(dirname "$0")/.."                       # → rust/
RUST_ROOT="$(pwd)"
LAB=/Users/kslff/ember-rs-lab
APP=""; OUT=""; SCENARIOS="idle,meetings,cycles"; SUMMARY=mock; ASR=tinyasr; CYCLES=3
VISIBLE=0; STACKS=0; SWIFT=0; HOLD=0; DATA_ARG=""; AUDIO_ARG=""
while [ $# -gt 0 ]; do
  case "$1" in
    --app) APP="$2"; shift 2 ;;
    --out) OUT="$2"; shift 2 ;;
    --scenarios) SCENARIOS="$2"; shift 2 ;;
    --summary) SUMMARY="$2"; shift 2 ;;
    --asr) ASR="$2"; shift 2 ;;
    --cycles) CYCLES="$2"; shift 2 ;;
    --visible) VISIBLE=1; shift ;;
    --stacks) STACKS=1; shift ;;
    --swift) SWIFT=1; shift ;;
    --hold) HOLD=1; shift ;;
    --data) DATA_ARG="$2"; shift 2 ;;
    --audio) AUDIO_ARG="$2"; shift 2 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
done
OUT="${OUT:-$LAB/MemoryOpt/bench/$(date +%Y%m%d-%H%M%S)}"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
if [ -z "$APP" ]; then
  rm -rf "$OUT/Ember RS.app"
  ditto "$RUST_ROOT/dist/dev/Ember RS.app" "$OUT/Ember RS.app"
  APP="$OUT/Ember RS.app"
fi
APP="$(cd "$APP" && pwd -P)"   # physical path: what the process table shows
BIN="$APP/Contents/MacOS/Ember RS"
[ -x "$BIN" ] || { echo "no app binary at $BIN" >&2; exit 2; }
case "$SUMMARY" in mock|local) ;; *) echo "--summary must be mock or local" >&2; exit 2 ;; esac
case "$ASR" in tinyasr) ASR_ID=tinyasr-en-ru-uk ;; gigaam) ASR_ID=gigaam-v3-rnnt ;; *) echo "--asr must be tinyasr or gigaam" >&2; exit 2 ;; esac

DATA="${DATA_ARG:-$HOME/Library/Application Support/Ember RS}"
ASR_LAB="$LAB/Transcription/appsupport/models"
MLX_LAB="$LAB/EvalMLStack/models"
MIC_WAV="$LAB/Transcription/audio/ru16.wav"
SYS_WAV="$LAB/Transcription/audio/long_ru.wav"
if [ -n "$AUDIO_ARG" ]; then MIC_WAV="${AUDIO_ARG%%|*}"; SYS_WAV="${AUDIO_ARG##*|}"; fi
SUITE="com.kslff.ember.rs.MemoryOpt-bench"

# ---------------------------------------------------------------------------------------------
# Probe: phys_footprint via proc_pid_rusage (no task port needed), responsible-process mapping
# for the WebKit helpers, a sampler, and a tiny DeepSeek-compatible mock server.
PROBE="$OUT/probe.py"
cat > "$PROBE" <<'PY'
import ctypes, json, os, subprocess, sys, time
from http.server import BaseHTTPRequestHandler, HTTPServer
libc = ctypes.CDLL('/usr/lib/libSystem.B.dylib')
libc.responsibility_get_pid_responsible_for_pid.restype = ctypes.c_int
libc.responsibility_get_pid_responsible_for_pid.argtypes = [ctypes.c_int]
class RU(ctypes.Structure):
    _fields_ = [("uuid", ctypes.c_uint8 * 16)] + [(n, ctypes.c_uint64) for n in (
        "user_time", "system_time", "pkg_idle_wkups", "interrupt_wkups", "pageins", "wired_size", "resident_size",
        "phys_footprint", "proc_start_abstime", "proc_exit_abstime", "child_user_time", "child_system_time",
        "child_pkg_idle_wkups", "child_interrupt_wkups", "child_pageins", "child_elapsed_abstime", "diskio_bytesread",
        "diskio_byteswritten", "qos_default", "qos_maintenance", "qos_background", "qos_utility", "qos_legacy",
        "qos_user_initiated", "qos_user_interactive", "billed_system_time", "serviced_system_time", "logical_writes",
        "lifetime_max_phys_footprint", "instructions", "cycles", "billed_energy", "serviced_energy",
        "interval_max_phys_footprint", "runnable_time")]
class TI(ctypes.Structure):
    _fields_ = [("user", ctypes.c_uint64), ("system", ctypes.c_uint64)] + [(n, ctypes.c_int32) for n in (
        "cpu_usage", "policy", "run_state", "flags", "sleep_time", "curpri", "priority", "maxpriority")] + [
        ("name", ctypes.c_char * 64)]
class TB(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]
tb = TB(); libc.mach_timebase_info(ctypes.byref(tb))
def main_cpu_ms(pid):   # CPU time of the main thread (first in PROC_PIDLISTTHREADS), ns → ms
    ids = (ctypes.c_uint64 * 1024)()
    n = libc.proc_pidinfo(pid, 6, ctypes.c_uint64(0), ids, ctypes.sizeof(ids))
    if n <= 0:
        return 0.0
    ti = TI()
    if libc.proc_pidinfo(pid, 5, ctypes.c_uint64(ids[0]), ctypes.byref(ti), ctypes.sizeof(ti)) <= 0:
        return 0.0
    return (ti.user + ti.system) / 1e6
def cpu_ms(r):          # whole-process CPU from rusage (mach time units)
    return (r.user_time + r.system_time) * tb.numer / tb.denom / 1e6
def ru(pid):
    r = RU()
    return r if libc.proc_pid_rusage(pid, 4, ctypes.byref(r)) == 0 else None
def helpers(pid):
    out = subprocess.run(["ps", "-axo", "pid=,comm="], capture_output=True, text=True).stdout
    res = []
    for line in out.splitlines():
        p, _, comm = line.strip().partition(" ")
        p = int(p)
        if p != pid and libc.responsibility_get_pid_responsible_for_pid(p) == pid:
            res.append((p, os.path.basename(comm.strip())))
    return res
MB = 1 / 2**20
cmd = sys.argv[1]
if cmd == "now":            # pid → JSON
    pid = int(sys.argv[2]); r = ru(pid)
    hs = [(p, n, (ru(p).phys_footprint if ru(p) else 0)) for p, n in helpers(pid)]
    print(json.dumps({"app_mb": r.phys_footprint * MB if r else None,
                      "app_peak_mb": r.lifetime_max_phys_footprint * MB if r else None,
                      "helpers": [{"pid": p, "name": n, "mb": b * MB} for p, n, b in hs],
                      "helpers_mb": sum(b for *_, b in hs) * MB}))
elif cmd == "sample":       # pid interval file → TSV until pid exits
    pid, every, path = int(sys.argv[2]), float(sys.argv[3]), sys.argv[4]
    hs, n = [], 0
    with open(path, "w", buffering=1) as f:
        f.write("t\tapp_mb\thelpers_mb\thelpers\tmain_cpu_ms\tcpu_ms\n")
        while True:
            r = ru(pid)
            if r is None:
                break
            if n % 8 == 0:
                hs = [p for p, _ in helpers(pid)]
            hb = sum(x.phys_footprint for x in map(ru, hs) if x)
            f.write(f"{time.time():.3f}\t{r.phys_footprint * MB:.1f}\t{hb * MB:.1f}\t{len(hs)}\t{main_cpu_ms(pid):.1f}\t{cpu_ms(r):.1f}\n")
            n += 1
            time.sleep(every)
elif cmd == "phase-peaks":  # timeline marks → per-phase peaks and CPU (main thread / process)
    rows = [l.split("\t") for l in open(sys.argv[2]).read().splitlines()[1:]]
    rows = [tuple(map(float, r)) for r in rows if len(r) == 6]
    marks = [l.rsplit(" ", 1) for l in open(sys.argv[3]).read().splitlines() if l.strip()]
    marks = [(m, float(t)) for m, t in marks]
    print("phase\tsecs\tapp_peak_mb\ttotal_peak_mb\tmain_cpu_ms\tcpu_ms")
    for i, (m, t0) in enumerate(marks):
        t1 = marks[i + 1][1] if i + 1 < len(marks) else float("inf")
        seg = [r for r in rows if t0 <= r[0] < t1]
        if not seg:
            continue
        before = [r for r in rows if r[0] < t0]
        base = before[-1] if before else seg[0]
        dur = (t1 if t1 != float("inf") else seg[-1][0]) - t0
        print(f"{m}\t{dur:.1f}\t{max(r[1] for r in seg):.1f}\t{max(r[1] + r[2] for r in seg):.1f}"
              f"\t{seg[-1][4] - base[4]:.0f}\t{seg[-1][5] - base[5]:.0f}")
elif cmd == "mock":         # port-file → serve forever
    summary = ("# Обсуждение планов команды\n\n## Кратко\nКоманда обсудила планы и договорилась о следующих шагах.\n\n"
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
                    {"index": 0, "finish_reason": "stop", "message": {"role": "assistant", "content": summary}}]}
            data = json.dumps(body).encode()
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
        do_GET = do_POST = reply
    srv = HTTPServer(("127.0.0.1", 0), H)
    open(sys.argv[2], "w").write(str(srv.server_address[1]))
    srv.serve_forever()
PY

RESULTS="$OUT/results.tsv"
[ -f "$RESULTS" ] || printf "scenario\tsample\tapp_mb\tapp_peak_mb\twebkit_helpers\twebkit_mb\ttotal_mb\n" > "$RESULTS"

# ---------------------------------------------------------------------------------------------
prepare_home() {   # $1 = home
  local home="$1" sup="$1/Library/Application Support/Ember RS" caches="$1/Library/Caches/Ember RS"
  rm -rf "$home"
  mkdir -p "$sup/models/tinyasr" "$sup/models/gigaam" "$caches/models/mlx-community" "$home/Library/Preferences" "$home/export"
  if [ -f "$DATA/ember.sqlite" ]; then
    sqlite3 "file:$DATA/ember.sqlite?mode=ro" ".backup '$sup/ember.sqlite'"
  fi
  [ -d "$DATA/Templates" ] && cp -R "$DATA/Templates" "$sup/Templates"
  ln -s "$ASR_LAB/tinyasr/tinyasr-en-ru-uk" "$sup/models/tinyasr/tinyasr-en-ru-uk"
  ln -s "$ASR_LAB/gigaam/gigaam-v3-rnnt" "$sup/models/gigaam/gigaam-v3-rnnt"
  for m in Qwen3-1.7B-4bit-DWQ Qwen3-4B-Instruct-2507-4bit-DWQ-2510; do
    ln -s "$MLX_LAB/$m" "$caches/models/mlx-community/$m"
  done
  # The suite is read through cfprefsd from the real ~/Library/Preferences for `open`-launched
  # apps (CFFIXED_USER_HOME does not move it): write the dedicated bench suite there, fresh,
  # and into the temp home too.
  defaults delete "$SUITE" >/dev/null 2>&1 || true
  local d
  for d in "$SUITE" "$home/Library/Preferences/$SUITE"; do
    defaults write "$d" ember.onboarded -bool true
    defaults write "$d" ember.language -string ru
    defaults write "$d" ember.templatesLanguage -string ru
    defaults write "$d" ember.whisperModel -string "$ASR_ID"
    defaults write "$d" ember.tinyASRLanguage -string ru
    defaults write "$d" ember.summaryModel -string "qwen3:4b-2507"
    defaults write "$d" ember.deferredProcessing -bool false
    defaults write "$d" ember.liveOverlay -bool false
    defaults write "$d" ember.notifyOnStart -bool false
    defaults write "$d" ember.launchAtLoginDefaulted -bool true
    defaults write "$d" ember.purgedDemo -bool true
    defaults write "$d" ember.exportFolder -string "$home/export"
  done
}

wait_mark() {      # $1 = marks file, $2 = label, $3 = timeout s → 0 when seen
  local deadline=$(( $(date +%s) + $3 ))
  while [ "$(date +%s)" -lt "$deadline" ]; do
    grep -q "^$2 " "$1" 2>/dev/null && return 0
    kill -0 "$PID" 2>/dev/null || { echo "app exited before mark $2" >&2; return 1; }
    sleep 0.5
  done
  echo "timeout waiting for mark $2" >&2
  return 1
}

snapshot() {       # $1 = scenario dir, $2 = scenario, $3 = label, $4 = final sample (vmmap/heap/leaks)
  local dir="$1" scn="$2" label="$3"
  python3 "$PROBE" now "$PID" > "$dir/$label.probe.json"
  footprint -p "$PID" > "$dir/$label.footprint.txt" 2>&1 || true
  if [ "$4" = 1 ]; then
    vmmap --summary "$PID" > "$dir/$label.vmmap.txt" 2>&1 || true
    heap "$PID" 2>/dev/null | grep -E "^ +[0-9]+ +[0-9]+ +[0-9.]+ +(WKWebView|NSScrollView|NSClipView|CALayer|NSView|_NSViewBackingLayer|NSWindow|CATextLayer|CAShapeLayer|NSTextView|NSTimer|__NSCFTimer)\b" > "$dir/$label.heap.txt" || true
    leaks "$PID" > "$dir/$label.leaks.txt" 2>&1 || true
  fi
  python3 - "$dir/$label.probe.json" "$scn" "$label" >> "$RESULTS" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
print(f"{sys.argv[2]}\t{sys.argv[3]}\t{d['app_mb']:.1f}\t{d['app_peak_mb']:.1f}\t{len(d['helpers'])}\t{d['helpers_mb']:.1f}\t{d['app_mb'] + d['helpers_mb']:.1f}")
PY
  tail -1 "$RESULTS"
  [ "$4" = 1 ] && grep -m1 "leaks for" "$dir/$label.leaks.txt" || true
}

MOCK_PID=""; PID=""; SAMPLER=""
cleanup() {
  [ -n "$SAMPLER" ] && kill "$SAMPLER" 2>/dev/null || true
  [ -n "$PID" ] && kill "$PID" 2>/dev/null || true
  [ -n "$MOCK_PID" ] && kill "$MOCK_PID" 2>/dev/null || true
}
trap cleanup EXIT

run_scenario() {   # $1 = name, $2 = dev actions, then label:leaks pairs to snapshot in order
  local scn="$1" actions="$2"; shift 2
  local dir="$OUT/$scn" home="$OUT/$scn/home"
  rm -rf "$dir"; mkdir -p "$dir"
  prepare_home "$home"
  local env=(--env "CFFIXED_USER_HOME=$home" --env "HOME=$home" --env "EMBER_DEFAULTS_SUITE=$SUITE" --env EMBER_NO_PROMPTS=1
             --env "EMBER_BENCH_MARKS=$dir/marks.txt" --env "EMBER_DEV_ACTIONS=$actions")
  if [ "$scn" = cycles ] || [ "$scn" = soak ]; then
    env+=(--env "EMBER_BENCH_AUDIO=$MIC_WAV|$SYS_WAV")
    if [ "$SUMMARY" = mock ]; then
      rm -f "$dir/mock.port"
      python3 "$PROBE" mock "$dir/mock.port" & MOCK_PID=$!
      for _ in $(seq 50); do [ -s "$dir/mock.port" ] && break; sleep 0.1; done
      env+=(--env "EMBER_BENCH_DEEPSEEK=http://127.0.0.1:$(cat "$dir/mock.port")")
    fi
  fi
  [ "$STACKS" = 1 ] && env+=(--env MallocStackLogging=1)
  local flags=(-n -g); [ "$VISIBLE" = 1 ] || flags+=(-j)
  echo "== $scn: launching $(basename "$APP") (home $home)"
  open "${flags[@]}" "${env[@]}" -a "$APP"
  PID=""
  for _ in $(seq 100); do
    PID="$(pgrep -nf "^$BIN\$" || true)"
    [ -n "$PID" ] && break
    sleep 0.2
  done
  [ -n "$PID" ] || { echo "app did not start" >&2; return 1; }
  echo "   pid $PID"
  python3 "$PROBE" sample "$PID" 0.25 "$dir/timeline.tsv" & SAMPLER=$!
  local spec label leak
  for spec in "$@"; do
    label="${spec%%:*}"; leak="${spec##*:}"
    wait_mark "$dir/marks.txt" "$label" "${MARK_TIMEOUT:-900}"
    snapshot "$dir" "$scn" "$label" "$leak"
  done
  if [ "$HOLD" = 1 ]; then
    echo "   holding pid $PID (kill it when done)"
    kill "$SAMPLER" 2>/dev/null || true
  else
    kill "$PID" 2>/dev/null || true
    wait "$SAMPLER" 2>/dev/null || true
  fi
  SAMPLER=""; PID=""
  if [ -n "$MOCK_PID" ]; then kill "$MOCK_PID" 2>/dev/null || true; MOCK_PID=""; fi
  python3 "$PROBE" phase-peaks "$dir/timeline.tsv" "$dir/marks.txt" > "$dir/phase-peaks.tsv"
}

IFS=',' read -r -a LIST <<< "$SCENARIOS"
for scn in "${LIST[@]}"; do
  # One Ember RS copy machine-wide: every launch (one scenario = one app copy) runs under the
  # shared launch lock other agents' runs take too.
  if [ -z "${EMBER_BENCH_LOCKED:-}" ]; then
    flags=(--app "$APP" --out "$OUT" --scenarios "$scn" --summary "$SUMMARY" --asr "$ASR" --cycles "$CYCLES"
           --data "$DATA" --audio "$MIC_WAV|$SYS_WAV")
    [ "$VISIBLE" = 1 ] && flags+=(--visible)
    [ "$STACKS" = 1 ] && flags+=(--stacks)
    [ "$HOLD" = 1 ] && flags+=(--hold)
    EMBER_BENCH_LOCKED=1 /usr/bin/lockf -k /tmp/ember-rs-launch.lock "$RUST_ROOT/scripts/mem-bench.sh" "${flags[@]}"
    continue
  fi
  case "$scn" in
    idle)
      run_scenario idle "route:home;wait:30;mark:idle30;wait:900" "idle30:1" ;;
    meetings)
      run_scenario meetings "route:home;wait:5;open:0;wait:4;open:1;wait:4;open:2;wait:4;open:3;wait:4;open:4;wait:6;mark:meeting5;wait:20;route:home;wait:30;mark:home30;wait:900" \
        "meeting5:0" "home30:1" ;;
    cycles)
      # Capture runs long enough for the longer fixture at 4× (+ margin); 30 s after each cycle.
      script="route:home;wait:10;mark:start"
      specs=("start:0")
      for i in $(seq "$CYCLES"); do
        script+=";mark:c$i-record;record:start;wait:10;record:stop;mark:c$i-stop;wait:idle;mark:c$i-done;wait:30;mark:c$i-idle30;wait:25"
        leak=0; [ "$i" = "$CYCLES" ] && leak=1
        specs+=("c$i-idle30:$leak")
      done
      MARK_TIMEOUT=1200 run_scenario cycles "$script;wait:900" "${specs[@]}" ;;
    soak)
      script="route:home;wait:30;mark:start;wait:20"
      specs=("start:0")
      for i in $(seq "$CYCLES"); do
        rec=$(( 30 + (i * 17) % 46 ))      # 30–75 s at 4× = 2–5 min of audio
        script+=";record:start;wait:$rec;record:stop;wait:idle;wait:15"
        script+=";open:$(( (2 * i) % 20 ));wait:5;open:$(( (2 * i + 1) % 20 ));wait:5;route:settings;wait:5;route:home;wait:160"
        if [ $(( i % 10 )) = 0 ] || [ "$i" = "$CYCLES" ]; then
          script+=";mark:c$i"
          final=0; [ "$i" = "$CYCLES" ] && final=1
          specs+=("c$i:$final")
        fi
      done
      MARK_TIMEOUT=5400 run_scenario soak "$script;wait:900" "${specs[@]}"
      python3 - "$OUT/soak/timeline.tsv" > "$OUT/soak/curve.tsv" <<'PY'
import sys
rows = [l.split("\t") for l in open(sys.argv[1]).read().splitlines()[1:]]
rows = [(float(r[0]), float(r[1]), float(r[2])) for r in rows if len(r) >= 3]
print("min\tapp_mb\thelpers_mb")
t0, nxt = rows[0][0], rows[0][0]
for t, a, h in rows:
    if t >= nxt:
        print(f"{(t - t0) / 60:.1f}\t{a:.1f}\t{h:.1f}")
        nxt += 30
print(f"peak\t{max(a for _, a, _ in rows):.1f}\t{max(h for *_, h in rows):.1f}")
PY
      ;;
    routes)
      # Main-thread / process CPU per route switch (phase-peaks.tsv): each phase is 4 s after a switch.
      run_scenario routes "route:home;wait:8;mark:idle;wait:4;mark:to-settings;route:settings;wait:4;mark:to-home;route:home;wait:4;mark:to-meeting;open:0;wait:4;mark:to-meeting2;open:1;wait:4;mark:to-home2;route:home;wait:4;mark:to-settings2;route:settings;wait:4;mark:to-meeting3;open:2;wait:4;mark:end;wait:900" \
        "end:1" ;;
    *) echo "unknown scenario $scn" >&2; exit 2 ;;
  esac
done

[ -n "${EMBER_BENCH_LOCKED:-}" ] && exit 0
if [ "$SWIFT" = 1 ]; then
  SPID="$(pgrep -nf '^/Applications/Ember.app/Contents/MacOS/Ember$' || true)"
  if [ -n "$SPID" ]; then
    python3 "$PROBE" now "$SPID" > "$OUT/swift.probe.json"
    python3 - "$OUT/swift.probe.json" >> "$RESULTS" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
print(f"swift-1.7.1\tpassive\t{d['app_mb']:.1f}\t{d['app_peak_mb']:.1f}\t{len(d['helpers'])}\t{d['helpers_mb']:.1f}\t{d['app_mb'] + d['helpers_mb']:.1f}")
PY
  fi
fi
echo; column -t -s $'\t' "$RESULTS"
echo "→ $OUT"
