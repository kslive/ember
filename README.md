<div align="center">

<b>English</b> · <a href="README.ru.md">Русский</a>

<img src="assets/logo.png" width="96" alt="Ember"/>

# Ember

**Local meeting recorder, transcriber and summarizer for macOS.**

Ember records your mic and the other side of a call, writes a live transcript, and turns it
into a detailed, readable summary — entirely on your Mac. It starts and stops on its own, and
by default nothing ever leaves the device.

![macOS](https://img.shields.io/badge/macOS-14.4%2B-000?style=flat-square&logo=apple)
![Apple Silicon](https://img.shields.io/badge/Apple%20Silicon-arm64-000?style=flat-square)
![version](https://img.shields.io/badge/version-2.1.0-f97316?style=flat-square)
![local](https://img.shields.io/badge/100%25-on--device-22c55e?style=flat-square)

<img src="assets/hero.en.png" width="900" alt="Ember"/>

</div>

---

## What it does

Ember records a meeting (microphone + system audio), transcribes it on-device, and writes a
narrative summary you can read instead of attending — topic sections with the details, names
and decisions woven in, plus next steps. It works offline, with no account. Cloud summaries
(DeepSeek or GLM) are optional and stay off until you add an API key.

## New in 2.1

Live and saved transcripts share the same layout. Color marks **Me** and **Speaker**,
timestamps sit on the right, and short fragments come together into readable paragraphs.

## 🔥 New in 2.0

- **Rewritten from scratch in Rust** with a native AppKit and Core Animation interface: faster,
  lighter on memory. Your meetings, templates and settings carry over.
- **New local summary models**: Qwen3.5 2B / 4B / 9B and GigaChat 3.1 Lightning. Qwen3.5 4B is
  the recommended one.
- **Cloud summaries from DeepSeek or GLM**, with a choice of model.
- **MCP server for AI agents**: Claude Code, Codex, Cursor and other agents can search and read
  your meetings. Off by default, read-only.
- **Cleaner "Me" and "Speaker"**: sound from your speakers rarely shows up a second time as "Me".
- **Lighter speech models**: TinyASR and GigaAM replace Whisper. Downloads show real progress.
- **Redesigned Settings** with six tabs.
- English and Russian interface; Chinese was removed.

## ✨ Features

### 🎙 Recording & capture
- **Both sides of the call** — your microphone and the system audio (the people you're talking
  to) captured together, including over **AirPods / headphones**.
- **Automatic call detection** — recording begins a few seconds into a call (Zoom, Google Meet,
  browser calls, …) and stops when it ends, even while Ember is in the background.
- **Menu-bar control**, **⌘R** to start/stop, and clear processing stages after a call.

### ⌨️ Live transcript
- **Real-time transcript** that types itself out as people speak.
- **Speaker labels** — `[Me]` for you and `[S]` for the other side; the AI works out the
  distinct participants from the conversation itself. When you record without headphones, the
  other side's voice picked up by your microphone is removed from `[Me]`.
- **Speech recognition** — **TinyASR**, a 37 MB model for English, Russian and Ukrainian
  (the default), and **GigaAM v3** for Russian.

### 🧠 Summaries
- A **narrative summary in the transcript's language** — read it instead of attending.
- **Local by default** via Apple **MLX**: **Qwen3.5 2B / 4B / 9B**, **GigaChat 3.1 Lightning**
  and the Qwen3 1.7B / 4B / 8B models from Ember 1.x.
- **Optional cloud summaries** — add a **DeepSeek** or **GLM** API key, pick the provider and
  the model. If the cloud fails, the local model takes over.
- **Fact-grounded** — names, numbers and decisions are pulled from what was actually said,
  so there's less to make up.
- **Edit inline** — fix the summary right as you read it; changes sync to the exported file.

### 🗂 Summary templates
- **Choose how each summary is written** — set a default, or pick one per meeting.
- **Built-in library**: Standard, **Daily, Interview, 1×1, Final Interview, TODO, Demo,
  Grooming**.
- Templates are plain **Markdown files** in a folder — edit them by hand or drop in your own,
  and changes are picked up automatically. Every meeting remembers the template it was made with.

### 📅 Organize & export
- **Calendar-aware titles** — a meeting is named from the Apple Calendar event running when you
  start recording.
- **Search** across every meeting, and rename freely.
- **Markdown export** into date folders (YAML front-matter, tasks, timestamps).
- **One-click Obsidian** — or **Sage**, which takes over the button when installed.

### 🤖 AI agents (MCP)
- Ember includes a **read-only MCP server**. Turn it on in **Settings → Integrations → Agent
  access to meetings**; the same page shows ready-to-copy setup commands.
- Agents can list meetings by date, search transcripts, summaries and titles, open a meeting
  with its summary, read a transcript with speaker labels and timestamps, and get meeting
  statistics.
- Any MCP client works: Claude Code, Codex, Cursor and others.

### ⚙️ Control & polish
- **Deferred processing** (optional) — if another call starts right after, transcription and
  summary wait in a queue and run once all calls are done, so your Mac stays quiet mid-call.
- **Model management** — download / select / delete, live progress, RAM hints, grouped and
  sorted; models unload right after use to free memory.
- **Launch at login**, light / dark / auto theme, **six accent colors**, and **English /
  Russian** with instant switching.
- **Built-in updates** from GitHub Releases, with an update banner and a "What's New" window.

## Export to Obsidian

Each summary can be written to a Markdown file (YAML front-matter, tasks, timestamps) in a
folder you pick, and opened in **Obsidian** with one click. If **[Sage](https://github.com/kslive/sage)**
is installed, it takes priority: the button turns into a glowing **Open in Sage** and the note
opens right in Sage (switching its space to the note's folder when needed). Remove Sage — and
the Obsidian button is back.

<div align="center"><img src="assets/obsidian.en.png" width="860" alt="Markdown / Obsidian export"/></div>

## Install

Requires **macOS 14.4+** on **Apple Silicon**. The app is a universal binary, but TinyASR runs
only on Apple Silicon: on Intel Macs GigaAM (Russian) is the speech model. Intel Macs are not
tested.

1. Download `Ember_2.1.0_aarch64.dmg` from the [Releases](../../releases/latest) page.
2. Drag **Ember.app** into **Applications**.
3. The app is ad-hoc signed (not notarized), so the first launch is blocked. Either
   right-click **Ember.app → Open → Open**, or run:
   ```bash
   xattr -dr com.apple.quarantine /Applications/Ember.app
   ```
4. On first run, choose the languages, then download a speech model and a summary model.

### Updating from 1.x

Ember 1.3 and newer update themselves to 2.1 through the built-in updater. Meetings, templates
and settings are kept.
- If you used Whisper, Ember switches to TinyASR, downloads it (37 MB) and deletes the Whisper
  model files. On Intel Macs, where TinyASR isn't available, it switches to GigaAM (Russian).
- If the interface was in Chinese, it switches to English.
- macOS may ask again for access to the microphone, system audio and calendar. The app is
  ad-hoc signed, so this happens after every update.

## Build from source

Requires the Xcode Command Line Tools, [Rust](https://rustup.rs) (latest stable), CMake and Ninja.

```bash
brew install cmake ninja
git clone -b release/2.1.0 https://github.com/kslive/ember.git
cd ember/rust
scripts/build-app.sh --flavor prod          # → dist/prod/Ember.app
```

The first build downloads and compiles MLX and the sherpa-onnx libraries (pinned versions,
SHA-256 checked). Add `--universal` for an Apple Silicon + Intel binary. Without
`--flavor prod` you get **Ember RS**, a separate app with its own data that runs next to Ember.
Signing is ad-hoc only — no Apple Developer account is needed. The Swift sources of Ember 1.x
are in `native/`.

## Privacy

- Recording, transcription and summarization run locally.
- Audio is written to a temporary folder and deleted right after transcription; only the
  text (transcript + summary) is kept, in a local SQLite database on your Mac.
- Summaries are local by default. If you add a DeepSeek or GLM API key (optional) and choose
  that provider, transcripts are sent to it for summarization; switch back to the local model
  or delete the key to go fully local again. Keys are stored encrypted on your Mac.
- The MCP server is off until you turn it on. It only reads your meetings and makes no network
  requests, but the agent you connect gets the text it reads.
- Beyond that, the only network access is downloading models and components (Hugging Face and
  GitHub) and checking for updates (GitHub). No telemetry, no accounts.

## Built with

Rust · AppKit + Core Animation · TinyASR · GigaAM v3 (sherpa-onnx) · Apple MLX (Qwen3.5,
Qwen3, GigaChat) · SQLite · CoreAudio.
