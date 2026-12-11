#!/usr/bin/env python3
"""Self-contained HTML report of a live QA run (scripts/live-qa.sh, ticket T23).

    live-qa-report.py <run dir> [--app <bundle>] [--build <info>]

Reads every launch directory of the run (<S>/ or <S>/<n>-<name>/ holding meta.json,
results.jsonl, snaps/*.png|txt, os.log, panic.log, crash reports) and writes <run>/report.html with
the steps, assertions, timings, snapshots (inline PNG), dumps and log excerpts. Exit status 1 when
any step failed or a launch crashed, panicked, hung, timed out or did not quit by itself.
"""
import argparse
import base64
import datetime
import html
import json
import pathlib
import re
import sys

ap = argparse.ArgumentParser()
ap.add_argument("run")
ap.add_argument("--app", default="")
ap.add_argument("--build", default="")
args = ap.parse_args()
run = pathlib.Path(args.run)

OWNERS = [  # step verb / scenario hints → owning agent for the residual list
    (re.compile(r"resize|assert-root|assert-no-animations|assert-hit|heartbeat|watch-pixels"), "EngineFix"),
    (re.compile(r"ember\.(theme|accent|language|notifications|calendarTitles|notifyOnStart|deferredProcessing|liveOverlay|summaryTemplate|autoSummary|update|tinyASRLanguage|micDevice)"), "Settings"),
    (re.compile(r"assert-overlay|LIVE"), "Shell"),
    (re.compile(r"assert-editor-ready|саммари\|>|1-на-1"), "Meeting"),
    (re.compile(r"record|assert-state|watch-text|Идёт запись|чтобы начать"), "Shell"),
    (re.compile(r"context:|field\[|Переименовать|Удалить|Ничего не найдено"), "Shell"),
    (re.compile(r"assert-meeting|assert-export"), "AppModel"),
    (re.compile(r"menu:|assert-menu|key:"), "Shell"),
]


def owner(step):
    for rx, who in OWNERS:
        if rx.search(step):
            return who
    return "?"


def launches():
    for d in sorted(p for p in run.iterdir() if p.is_dir() and re.fullmatch(r"S\d+", p.name)):
        if (d / "meta.json").exists():
            yield d.name, d
        for sub in sorted(p for p in d.iterdir() if p.is_dir() and (p / "meta.json").exists()):
            yield f"{d.name}/{sub.name}", sub


def esc(s):
    return html.escape(str(s))


def img(path):
    data = base64.b64encode(path.read_bytes()).decode()
    return f'<figure><img src="data:image/png;base64,{data}" loading="lazy"><figcaption>{esc(path.stem)}</figcaption></figure>'


rows, sections, residuals, slow = [], [], [], []
total_fail = 0
for name, d in launches():
    meta = json.loads((d / "meta.json").read_text())
    steps, done = [], None
    rf = d / "results.jsonl"
    if rf.exists():
        for line in rf.read_text().splitlines():
            try:
                r = json.loads(line)
            except json.JSONDecodeError:
                continue
            if r.get("done"):
                done = r
            else:
                steps.append(r)
    failed = [s for s in steps if not s.get("ok")]
    problems = []
    if meta["status"] != "exited":
        problems.append(f"app {meta['status']}")
    if done is None:
        problems.append("script did not finish")
    panic = (d / "panic.log").read_text(errors="replace") if (d / "panic.log").exists() else ""
    if panic.strip():
        problems.append("panic.log not empty")
    if meta.get("crash_report"):
        problems.append("crash report")
    n_fail = len(failed) + len(problems)
    total_fail += n_fail
    dur = (meta["exited"] - meta["launched"]) if meta.get("exited") else 0
    status = "PASS" if n_fail == 0 else "FAIL"
    rows.append(f'<tr class="{status.lower()}"><td><a href="#{esc(name)}">{esc(name)}</a></td><td>{status}</td>'
                f'<td>{len(steps) - len(failed)}/{len(steps)}</td><td>{esc(", ".join(problems)) or "—"}</td><td>{dur:.0f} s</td></tr>')
    for s in failed:
        residuals.append((name, s["step"], s.get("detail", ""), owner(s["step"])))
    for p in problems:
        residuals.append((name, "(launch)", p, "EngineFix" if "panic" in p or "crash" in p else "?"))

    trs = []
    for s in steps:
        cls = "pass" if s.get("ok") else "fail"
        gap = s.get("gap_ms")
        if gap is not None:
            slow.append((gap, name, s["i"], s["step"]))
        trs.append(f'<tr class="{cls}"><td>{s["i"]}</td><td><code>{esc(s["step"])}</code></td><td>{"✓" if s.get("ok") else "✗"}</td>'
                   f'<td>{s.get("ms", 0):.0f}</td><td>{"" if gap is None else f"{gap:.0f}"}</td><td>{esc(s.get("detail", ""))}</td></tr>')
    snaps = sorted((d / "snaps").glob("*.png"), key=lambda p: p.stat().st_mtime) if (d / "snaps").exists() else []
    dumps = sorted((d / "snaps").glob("*.txt"), key=lambda p: p.stat().st_mtime) if (d / "snaps").exists() else []
    oslog = (d / "os.log").read_text(errors="replace").splitlines() if (d / "os.log").exists() else []
    interesting = [l for l in oslog if re.search(r"\[com\.kslff\.ember\.rs:qa\]|FAIL|panic|fault|error|Error|stall", l)]
    sec = [f'<section id="{esc(name)}"><h2>{esc(name)} — {status}</h2>']
    if problems:
        sec.append(f'<p class="fail">{esc("; ".join(problems))}</p>')
    sec.append('<table class="steps"><tr><th>#</th><th>step</th><th></th><th>ms</th><th>main-thread gap ms</th><th>detail</th></tr>' + "".join(trs) + "</table>")
    if snaps:
        sec.append('<div class="snaps">' + "".join(img(p) for p in snaps) + "</div>")
    for p in dumps:
        sec.append(f"<details><summary>dump {esc(p.stem)}</summary><pre>{esc(p.read_text(errors='replace'))}</pre></details>")
    if panic:
        sec.append(f"<details open><summary>panic.log</summary><pre>{esc(panic)}</pre></details>")
    if (d / "hang-sample.txt").exists():
        sec.append(f"<details><summary>hang sample</summary><pre>{esc((d / 'hang-sample.txt').read_text(errors='replace')[:20000])}</pre></details>")
    sec.append(f"<details><summary>os_log excerpt ({len(interesting)} of {len(oslog)} lines; full: {esc(d / 'os.log')})</summary>"
               f"<pre>{esc(chr(10).join(interesting[-400:]))}</pre></details>")
    sec.append(f"<details><summary>actions</summary><pre>{esc(chr(10).join(meta.get('actions', [])))}</pre></details></section>")
    sections.append("".join(sec))

verdict = "PASS" if total_fail == 0 and rows else "FAIL"
res_html = ""
if residuals:
    res_html = ('<h2>Failures by owner</h2><table class="steps"><tr><th>launch</th><th>step</th><th>owner</th><th>detail</th></tr>'
                + "".join(f'<tr class="fail"><td>{esc(a)}</td><td><code>{esc(b)}</code></td><td>{esc(o)}</td><td>{esc(c)}</td></tr>'
                          for a, b, c, o in residuals) + "</table>")
slow.sort(reverse=True)
res_html += ('<h2>Slowest steps (longest main-thread gap while the step ran, 100 ms heartbeat)</h2><table class="steps">'
             '<tr><th>gap ms</th><th>launch</th><th>#</th><th>step</th></tr>'
             + "".join(f'<tr class="{"fail" if g > 250 else "pass"}"><td>{g:.0f}</td><td>{esc(n)}</td><td>{i}</td><td><code>{esc(st)}</code></td></tr>'
                       for g, n, i, st in slow[:20]) + "</table>")
MANUAL = ("Manual checks (not reachable from a hidden, never-activated app): real key-window routing of keyboard "
          "shortcuts (the QA dispatches through NSApp.sendEvent with the window forced key), on-screen visibility "
          "of popovers/overlay (checked via in-process state + offscreen snapshots), real microphone/system-audio capture.")
page = f"""<!doctype html><html lang="ru"><meta charset="utf-8"><title>Ember RS live QA — {verdict}</title>
<style>
body{{font:13px -apple-system,system-ui,sans-serif;margin:24px;color:#222}} h1 span{{padding:2px 8px;border-radius:6px}}
.pass{{color:#185c2c}} .fail{{color:#a11}} h1 .pass{{background:#d9f2df}} h1 .fail{{background:#f8d7d7}}
table{{border-collapse:collapse;margin:8px 0}} td,th{{border:1px solid #ddd;padding:3px 6px;vertical-align:top;text-align:left}}
tr.fail td{{background:#fff0f0}} code{{font:12px ui-monospace,monospace;word-break:break-all}}
.steps td:last-child{{max-width:900px;word-break:break-word}} .snaps{{display:flex;flex-wrap:wrap;gap:8px}}
figure{{margin:0;width:420px}} figure img{{width:100%;border:1px solid #ccc}} figcaption{{font-size:11px;color:#555}}
pre{{background:#f6f6f6;padding:8px;max-height:480px;overflow:auto;font-size:11px}} section{{margin-top:28px}}
</style>
<h1>Ember RS live QA <span class="{verdict.lower()}">{verdict}</span></h1>
<p>{esc(datetime.datetime.now().strftime('%Y-%m-%d %H:%M'))} · app {esc(args.app)} · binary {esc(args.build)} · hidden, never activated · run {esc(run)}</p>
<p><i>{esc(MANUAL)}</i></p>
<table><tr><th>launch</th><th>result</th><th>steps passed</th><th>launch problems</th><th>duration</th></tr>{''.join(rows)}</table>
{res_html}
{''.join(sections)}
</html>"""
(run / "report.html").write_text(page)
print(f"{verdict}: {total_fail} failure(s) → {run / 'report.html'}")
sys.exit(0 if verdict == "PASS" else 1)
