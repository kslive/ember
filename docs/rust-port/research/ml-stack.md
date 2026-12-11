# Ember → Rust: ML stack research and spikes (T05)

Scope: every on-device ML path in Ember 1.7.1 (`release/1.7.1`, `native/`): the local summary/live LLM (MLX),
Whisper (WhisperKit/CoreML), GigaAM v3 (sherpa-onnx), TinyASR (external CLI), plus the audio utilities around them.
Goal: Rust paths that run on this Mac (Command Line Tools only, **no Xcode / no `metal` compiler**) and that
**reuse the exact model files users already have**, so an OTA update to the Rust build needs no re-download.

Machine used for every number below: Apple M5 Pro, 48 GB, macOS 26.5 (25F80), Rust 1.100.1, Apple clang 21,
CMake 4.x + Ninja from Homebrew. All spikes live in `/Users/kslff/ember-rs-lab/EvalMLStack/` (outside the repo).
Nothing under `~/Library/Application Support/Ember` or `~/Library/Caches/models` was modified; model files were
copied (`cp`, or `cp -c` APFS clones) into the lab dir.

---

## 0. Recommendations (one line per model family)

| Family | Ember 1.7.1 today | Recommended Rust path | Same files as today? | Proven here |
|---|---|---|---|---|
| Summary + live LLM (Qwen3 4-bit MLX) | mlx-swift 0.31.6 (MLX core **0.31.1**, commit `ce45c52`; mlx-c `0726ca9`) + mlx-swift-lm 3.31.4 | **Own thin bindgen FFI over mlx-c `0726ca9`** + **MLX 0.31.1 built from source as a static lib in JIT mode** (no `metal` compiler: pre-generated JIT sources shipped by mlx-swift + the 3.8 MB JIT metallib) + a Rust port of Qwen3 + the mlx-swift-lm generation loop | Yes — `~/Library/Caches/models/<repoId>/` read as is (config.json, *.safetensors, tokenizer.json, chat_template.jinja) | Greedy tokens **bit-identical** to Ember's shipped `Cmlx.framework` (4 cases) and to python mlx-lm driven like mlx-swift-lm (3 cases, up to a 3567-token prompt) |
| Whisper (small / medium / large-v3_turbo) | WhisperKit 0.14.1 (CoreML `.mlmodelc`, ANE) | **objc2-core-ml 0.3.2** on the same `.mlmodelc` + a Rust port of WhisperKit's decode pipeline | Yes — `~/Library/Application Support/Ember/models/argmaxinc/whisperkit-coreml/<variant>/` | Token-for-token identical to real WhisperKit 0.14.1 in 14/15 runs (the 15th is WhisperKit's own unseeded T>0 fallback) |
| GigaAM v3 RNNT (Russian) | sherpa-onnx-spm 1.13.16 = sherpa-onnx **1.13.2** C API + onnxruntime **1.24.4**, statically linked | Official crate **`sherpa-onnx = "=1.13.2"`** (+ `sherpa-onnx-sys = "=1.13.2"`), **static** feature | Yes — `…/models/gigaam/gigaam-v3-rnnt/{encoder.int8.onnx,decoder.onnx,joiner.onnx,tokens.txt}` | Ran on the user's copied model: correct text, RTF 0.048–0.068, RSS ≈ 355–413 MB |
| TinyASR (en/ru/uk) | External binary `ember-tinyasr-macos-arm64` driven via `Process` (file mode + stdin/stdout stream mode) | **Same subprocess** via `std::process::Command`; port the JSON/PCM framing | Yes — `…/models/tinyasr/tinyasr-en-ru-uk/` (binary + `en-ru-uk.tzf` + `silero_vad.onnx`) | File mode + stream mode run from the lab copy |
| Tokenizer + chat template | swift-transformers 0.1.24 + Jinja 1.3.0 | **`tokenizers` 0.23.2** (onig) + **`minijinja` 3.1.0** + **`minijinja-contrib` 3.1.0 (`pycompat`)** | Yes (tokenizer.json, chat_template.jinja / tokenizer_config.json) | Prompt token ids identical to swift-transformers+Jinja (built here with CLT) on 2 prompts × 2 models (plain RU, Unicode-heavy); a 3rd prompt containing `"\r\n"` diverges (§2.6) |
| Audio utils | AVAudioFile / AVAudioConverter everywhere | **AVAudioConverter via objc2-avf-audio** wherever transcripts must match Ember bit-for-bit (file → 16 kHz); `rubato` 5.1.1 acceptable only where exact samples don't matter; `hound` 3.5.1 for WAV | n/a | rubato vs CoreAudio SRC: SNR 38.2 dB, same GigaAM text |
| Fallback ASR (not recommended) | — | whisper.cpp via `whisper-rs` 0.16.0 (Metal) | **No** — needs `ggml-*.bin` (1.6 GB for large-v3-turbo) = full re-download | Works: RTF 0.04–0.13; output differs from WhisperKit |

**Do not use `mlx-rs` 0.34.0 / `mlx-sys` 0.7.0 as published**: its build runs `xcrun metal` (fails here, §2.3-A) and it
pins MLX **0.32.2**, not Ember's 0.31.1, so numerics/kernels differ from Ember. Its high-level API could later sit on
top of our own static MLX build (it is just mlx-c bindings), but a thin own FFI is ~400 lines and is what was proven.

---

## 1. Inventory: what Ember runs today (source of truth)

### 1.1 Catalogs

Summary LLMs — `native/Modules/Core/Core/Sources/Models/SummaryCatalog.swift:42-56` (default `qwen3:4b-2507`, `:39`):

| id (persisted) | repoId (HF) | display | sizeMB | ctx | ramHintGB | badge / noteKey | config facts (fetched from HF) |
|---|---|---|---|---|---|---|---|
| `qwen3:1.7b-dwq` | `mlx-community/Qwen3-1.7B-4bit-DWQ` | Qwen3 1.7B DWQ | 1000 | 40960 | 8 | — / `model.dwq.desc` | 28 layers, hidden 2048, tied, q{gs 64, bits 4}, rope θ 1e6, no chat_template.jinja (template in tokenizer_config) |
| `qwen3:1.7b` | `mlx-community/Qwen3-1.7B-4bit` | Qwen3 1.7B | 1050 | 40960 | 8 | — | same arch |
| `qwen3:4b-2507` | `mlx-community/Qwen3-4B-Instruct-2507-4bit-DWQ-2510` | Qwen3 4B Instruct | 2300 | 40960 | 8 | recommended / `model.qwen2507.desc` | 36 layers, hidden 2560, heads 32/8, head_dim 128, tied, q{64,4,"affine"}, rope θ **5e6**, has `chat_template.jinja` + `generation_config.json` (eos [151645,151643]) |
| `qwen3:4b` | `mlx-community/Qwen3-4B-4bit` | Qwen3 4B | 2400 | 40960 | 8 | — | rope θ 1e6 |
| `qwen3:8b-dwq` | `mlx-community/Qwen3-8B-4bit-DWQ` | Qwen3 8B DWQ | 4650 | 40960 | 16 | balanced / `model.dwq.desc` | 36 layers, hidden 4096, **untied lm_head** |
| `qwen3:8b` | `mlx-community/Qwen3-8B-4bit` | Qwen3 8B | 4700 | 40960 | 16 | — | untied lm_head |

All six are `model_type: qwen3`, dense, uniform 4-bit affine, group size 64, no per-layer quantization overrides,
`rope_scaling: null`, single `model.safetensors` (+ index). One Qwen3 implementation covers the whole catalog;
it must support both tied (`embed_tokens.as_linear`) and untied (`lm_head`) heads.
Groups: `models.group.light` (1.7b*), `models.group.standard` (4b*), `models.group.max` (8b*) (`SummaryCatalog.swift:59-63`).
Live overlay model: Qwen3 1.7B family (`LiveLLM.swift:7-12`).

Transcription — `TranscriptionCatalog.swift:46-57` (default `openai_whisper-large-v3_turbo`, `:42`; TinyASR id `tinyasr-en-ru-uk`, `:43`):

| id | display | sizeMB | ramHintGB | engine | badge |
|---|---|---|---|---|---|
| `tinyasr-en-ru-uk` | tinyasr | 37 | 1 | tinyASR | — |
| `gigaam-v3-rnnt` | GigaAM v3 | 230 | 1 | gigaAM | — |
| `openai_whisper-small` | Small | 480 | 1 | whisperKit | — |
| `openai_whisper-medium` | Medium | 1500 | 2 | whisperKit | — |
| `openai_whisper-large-v3_turbo` | Large V3 Turbo | 1600 | 3 | whisperKit | recommended |

Unknown ids are treated as WhisperKit variants (`TranscriptionCatalog.swift:71-73`).
Measured: the `openai_whisper-large-v3_turbo` folder is **3.0 GB** on disk (catalog says 1600 MB → download
progress bar saturates at 0.99 long before completion; keep this quirk or fix deliberately — product decision).

### 1.2 On-disk layout (must be read unchanged by the Rust build)

`ModelPaths.swift` (`native/Modules/Core/Core/Sources/Models/ModelPaths.swift`):

| What | Path | Presence check (Ember) |
|---|---|---|
| App support root | `~/Library/Application Support/Ember` (`:7-12`, created on access) | — |
| WhisperKit models | `<root>/models/argmaxinc/whisperkit-coreml/<variant>/` (`:20-24`) | dir contains entries with prefix `MelSpectrogram`, `AudioEncoder`, `TextDecoder` each ending `.mlmodelc` or `.mlpackage` (`TranscriptionService.swift:94-99`) |
| Whisper tokenizer (WhisperKit/swift-transformers cache) | `<root>/models/openai/whisper-{small,medium,large-v3}/tokenizer.json` (+ `tokenizer_config.json`, `config.json`) — see `whisperkit-coreml-findings.md` §3.2 | not checked by Ember; downloaded on first load if missing |
| GigaAM | `<root>/models/gigaam/gigaam-v3-rnnt/` (`:26-30`) | all of `encoder.int8.onnx`, `decoder.onnx`, `joiner.onnx`, `tokens.txt` exist (`GigaAMFiles.swift:9`, `TranscriptionService.swift:88-92`) |
| TinyASR | `<root>/models/tinyasr/tinyasr-en-ru-uk/` (`:32-36`) | each asset regular file with exact byte size; executable has +x (`TinyASR.swift:39-57`) |
| MLX LLMs | `~/Library/Caches/models/<repoId>/` (`:41-44`) — legacy layout of the old hub client, kept on purpose | contains `config.json` and any `*.safetensors` (`SummaryService.swift:43-47`, `LiveLLM.swift:67-73`) |

User's machine today (read-only listing): `gigaam/gigaam-v3-rnnt` (encoder.int8 224,570,814 B; decoder 3,331,651 B;
joiner 1,440,448 B; tokens.txt 196 B), `tinyasr/tinyasr-en-ru-uk` (binary 1,957,440 B; `en-ru-uk.tzf` 38,257,705 B;
`silero_vad.onnx` 2,204,103 B), `~/Library/Caches/models/mlx-community/Qwen3-4B-Instruct-2507-4bit-DWQ-2510`
(2.2 GB). No Whisper model and no `models/openai/` tokenizer dir on this machine.

### 1.3 Download sources (the Rust build must keep writing the same layout)

- GigaAM: `https://huggingface.co/csukuangfj/sherpa-onnx-nemo-transducer-giga-am-v3-russian-2025-12-16/resolve/main/<name>` for the 4 names, sequential `URLSession.download`, skip existing files (`GigaAMFiles.swift:6-13`, `TranscriptionService.swift:174-187`).
- TinyASR (`TinyASR.swift:19-37`): executable `https://github.com/kslive/ember/releases/download/v1.7.1/ember-tinyasr-macos-arm64` (sha256 `0f5513a9…5ca4b`, installed 1,957,440 B, chmod 755); model `https://raw.githubusercontent.com/dkaraush/tinyasr/5ee3fa3c24119d34ef9789da3b27111e1c1d40c8/models/en-ru-uk.tzf.gz` (download sha256 `5215d4e6…2f53`, unpacked sha256 `78ab8bfd…7ee69`, 38,257,705 B); VAD `…/models/silero_vad.onnx.gz` (sha256 `4f4fd094…fbc13`, unpacked `f6f4407b…b09b31`, 2,204,103 B). Staged into `<dir>/../.partial-<UUID>/`, unpacked with `/usr/bin/gzip -dc`, verified weights reused across engine updates (`reuseVerified`), then the stage dir is moved over the model dir (`TranscriptionService.swift:190-220`). **Note the executable URL is pinned to the 1.7.1 GitHub release** — an OTA that keeps the same model dir keeps the same binary.
- WhisperKit: `WhisperKit.download(variant:downloadBase:<root>)` → HF `argmaxinc/whisperkit-coreml`, glob `*<variant>/*` (`TranscriptionService.swift:162`; FINDINGS §3.1).
- MLX: `HubFetch` (`ModelIO.swift:11-55`): `GET https://huggingface.co/api/models/<repo>?blobs=true`, drop siblings whose name starts with `.` or (case-insensitive) `readme`, skip files whose on-disk size equals `size`, download `https://huggingface.co/<repo>/resolve/main/<rfilename>` (HTTP 200 required), create parent dirs, replace atomically by move.
- Progress for all non-TinyASR downloads = `dirSize(dir) / (sizeMB × 1_000_000)` clamped to 0.99, polled every 500 ms (`TranscriptionService.swift:139-153`, `SummaryService.swift:83-96`).

### 1.4 What ships inside Ember 1.7.1 (`/Applications/Ember.app`, ad-hoc signed, universal x86_64+arm64, `LSMinimumSystemVersion` **14.4**)

`Contents/Frameworks`: `Cmlx` (MLX 0.31.1 + mlx-c; exports **571 `mlx_*` C symbols**; `Versions/A/Resources/{default.metallib, mlx.metallib}` both 3,817,916 B — the JIT-mode metallib; minos 14.0, SDK 26.5), `MLX`, `MLXNN`, `MLXLLM`, `MLXLMCommon`,
`MLXOptimizers`, `WhisperKit`, `Tokenizers`, `Hub`, `Generation`, `Models`, `TensorUtils`, `Jinja`, `GRDB`, `GRDBSQLite`.
sherpa-onnx + onnxruntime are **statically linked into the main executable** (`OrtGetApiBase` present, ORT version string
`1.24.4`). `package.sh` copies `default.metallib` → `mlx.metallib` before signing (`scripts/package.sh:39-41`,
`Project.swift:78-97`) and signs `--deep --sign -` (or "Ember Signing" if present) **without hardened runtime**
(`package.sh:49-53`; `codesign -dv` shows `flags=0x2(adhoc)`). `App/Resources/Ember.entitlements` lists
`cs.disable-library-validation`, `cs.allow-jit`, audio-input, microphone, network.client, calendars, app-sandbox=false
(not embedded by the `--deep -s -` re-sign).

---

## 2. LLM via MLX

### 2.1 Ember behavior the Rust engine must reproduce

Common (`SummaryService.swift`, `LiveLLM.swift`, `ModelIO.swift`):
- Load = `LLMModelFactory.shared.loadContainer(from: dir, using: EmberTokenizerLoader())`. EOS ids: `config.json`
  `eos_token_id`, **replaced** (not merged) by `generation_config.json` `eos_token_id` if present
  (mlx-swift-lm `LLMModelFactory.swift:575-585`), plus `tokenizer.eosTokenId` (`<|im_end|>` = 151645) at stop time
  (`Evaluate.swift:1118-1131`). Generation also stops on `tokenizer.unknownTokenId` (`Evaluate.swift:1160`).
  `extraEOSTokens` is empty for directory loads.
- Tokenizer loader (`ModelIO.swift:61-81`): if `chat_template.jinja` exists and is non-empty → use it as template override;
  else if the tokenizer's own template fails to render `[{"role":"user","content":"x"}]` → plain ChatML
  `{% for message in messages %}<|im_start|>{{ message['role'] }}\n{{ message['content'] }}<|im_end|>\n{% endfor %}<|im_start|>assistant\n`;
  else tokenizer_config's `chat_template`. Template rendering always `addGenerationPrompt: true`, and the override path
  passes `additionalContext` (`ModelIO.swift:120-149`).
- `MLX.Memory.cacheLimit = 128 MiB` before load (`SummaryService.swift:146`, `LiveLLM.swift:75`) → `mlx_set_cache_limit`.
  `MLX.Memory.clearCache()` on unload and after every `summarize` (`SummaryService.swift:120,180`; `LiveLLM.swift:95`) → `mlx_clear_cache`.
- RAM gate: `physicalGB >= ramHintGB - 0.5` with `ProcessInfo.physicalMemory / 2^30` (`SummaryService.swift:168-170`)
  → `sysctlbyname("hw.memsize")`. Failure: summary status `.error("low-memory")`; live: `lastError = "low-memory (<n>GB needed)"`.
- Abort: a plain bool checked between tokens (`SummaryService.swift:304`, `LiveLLM.swift:201`).

Summary pass (`SummaryService.generateOnce`, `:285-314`):
- Messages `[system, user + "\n\n/no_think"]` through `UserInput(chat:)` → **no `additionalContext`** → the template sees
  **no `enable_thinking` variable** (mlx-swift-lm `LLMModelFactory.swift:491-495`). Thinking is suppressed only by the
  `/no_think` soft switch; `<think>…</think>` is stripped afterwards (`ThinkStripper`, `:358-367`).
- `GenerateParameters(maxTokens, kvBits: 8, quantizedKVStart: 256, temperature: 0.5, topP: 0.95, prefillStepSize: 1024)`,
  `repetitionPenalty 1.1`, `repetitionContextSize 128`; defaults: `kvGroupSize 64`, `topK 0`, `minP 0`, unseeded.
- maxTokens per pass: facts 1536, write/reduce 6144, chunk notes 1024; prompt budget
  `max(2000, min(ctx − 6144 − 1200, 12000))` tokens, chars = tokens × 2 (`:186-188, 270-272`). Map-reduce details
  belong to the summary spec (SpecSummary); the engine just needs `generate(system, user, params) -> String`.
- Runs detached at utility priority; thermal back-off 5 s between chunks when `thermalState` is serious/critical (`:210-213`)
  → `NSProcessInfo.processInfo.thermalState` via objc2-foundation.

Live pass (`LiveLLM.runPass`, `LiveLLM.swift:145-220`; `generate` `:115-142`):
- Messages `[system, anchoredTail]` with **`additionalContext: ["enable_thinking": false]`** (`:167-170`).
- Sampling by family (`LiveContext.swift:39-41`): repo contains `1.7B` → (T 0.4, topP 0.95, topK 0) else (T 0.7, topP 0.8, topK 20);
  maxTokens 110 (env `EMBER_LIVE_MAXTOK`), prefill 1024, repetition penalty 1.1 / 128, **no kvBits**.
  Env overrides `EMBER_LIVE_TEMP/TOPP/TOPK/MAXTOK/NOCACHE` (bench only).
- KV **prefix cache** across passes: keep per-layer caches + last rendered token array; `commonPrefix`; never feed an empty
  delta (`prefix = max(0, n−1)` when fully cached); `trimPromptCache(cache, excess)` and fall back to a fresh cache if trim
  is short; re-anchor when the transcript shrinks or the rendered prompt exceeds 3000 tokens (`tailChars 1600`)
  (`:154-193`). Stream `onText` every 3 chunks + once at the end (`:198-213`). Stats line `P=<prefix> delta=<n>tok <s>s`.
- `prewarm(system:)` = one pass with empty transcript, `maxTokens: 1` (`:106-108`).

mlx-swift-lm generation semantics that matter for parity (`Libraries/MLXLMCommon/Evaluate.swift` @3.31.4):
- Prefill (`MLXLLM/LLMModel.swift:21-50`): while remaining > prefillStepSize, run a chunk of exactly `prefillStepSize`
  tokens, `eval` the caches, `clearCache`; then **all remaining prompt tokens (incl. the last) in one forward**, whose last
  logits give token 1. (python mlx-lm instead holds back exactly one token — this changes kernel shapes and therefore
  greedy outputs after ~38 tokens; see §2.5. Port the Swift behavior.)
- `TokenIterator.next` pipelines: build step N+1 graph, `asyncEval`, then read token N (`:709-753`).
- Sampler (`:157-170, 231-314`): T=0 → argmax; topP∈(0,1) or topK>0 or minP>0 → `TopPSampler`: logits→f32 if bf16,
  `logSoftmax`, filters in order **topP → minP → topK** on the *untempered* logprobs, then
  `categorical(logprobs / T)`; else `categorical(logits / T)`.
- Repetition penalty (`:389-421`): ring buffer of the last `repetitionContextSize` tokens **including the prompt tail**;
  `logit < 0 ? logit·p : logit/p` at those ids (duplicates are processed once per occurrence via take/put).
- KV cache: `KVCacheSimple` grows in steps of 256 (`KVCache.swift:372-460`). With `kvBits`, after each step any simple
  cache whose `offset > quantizedKVStart` is converted to `QuantizedKVCache` (`KVCache.swift:2001-2060`, `:821`) and
  attention uses `quantizedScaledDotProductAttention` (`KVCache.swift:1884`).
- Streaming text: `NaiveStreamingDetokenizer` (`Tokenizer.swift:71-114`): decode the whole segment, emit the
  Character-count suffix, hold back if it ends with U+FFFD, start a new segment after a chunk ending in `\n`.
- The stream used by Ember goes through `TextToolTokenLoopHandler` (`Evaluate.swift:1501-1505`) with tool-call format
  inferred for qwen3 — text inside `<tool_call>…</tool_call>` would be diverted from `.chunk` (edge case; Ember never
  asks for tools).
- `MLXNN.silu` is `compile(shapeless: true)` of `x * sigmoid(x)` (mlx-swift `Source/MLXNN/Activations.swift:212-214`). The
  fused kernel rounds differently — **the Rust port must call `mlx_compile` for silu** or greedy outputs drift.

### 2.2 How to get MLX without Xcode — options evaluated

| | Option | Build here? | Runs? | Bit-identical to Ember? | minos | Notes |
|---|---|---|---|---|---|---|
| A | `mlx-rs` 0.34.0 / `mlx-sys` 0.7.0 as published | **No** — `xcrun: error: unable to find utility "metal"` / "Metal compiler header resolution failed for …/reduce_utils.h" (also with `metal-jit`, because JIT source generation also calls `metal -E`) | — | No (pins MLX v0.32.2 via mlx-c `a341b49`) | — | |
| B26 | PyPI `mlx-metal==0.31.1` macosx_26_0 wheel (`libmlx.dylib` 23 MB + `mlx.metallib` 125 MB, headers, CMake config) + mlx-c `0726ca9` built against it | Yes (mlx-c builds in 2.4 s) | Yes | No (precompiled kernels ≠ JIT kernels) | **26.0** (excludes macOS 14.4–15.x users) | uses M5 GPU neural accelerators (NAX) |
| B14 | same, macosx_14_0 wheel (`mlx.metallib` 107 MB) | Yes | Yes | No | 14.0 | **no NAX**: prefill 3.7× slower on M5 |
| C | Copy of Ember 1.7.1's `Cmlx.framework` (exports mlx-c) | Yes (link `-framework Cmlx`) | Yes | **Yes** (it *is* Ember's engine) | 14.0 | binary blob; cannot be rebuilt without Xcode (SwiftPM + Metal) |
| **D** | **MLX 0.31.1 (`ce45c52`) built from source here, static, `MLX_METAL_JIT=ON`, 3 small CMake patches; mlx-c `0726ca9` static** | **Yes (54 s)** | **Yes** | **Yes** (identical to C on all 4 cases) | **14.4** | 21 MB self-contained binary + 3.8 MB metallib in `Contents/Resources`; NAX-capable |

Why D works without a Metal compiler: in JIT mode MLX compiles almost all kernels at run time from embedded source
strings (`MTLDevice newLibraryWithSource:` — available on every Mac). The build normally (1) asks `metal -E` for
`__METAL_VERSION__`, (2) generates those embedded sources with `metal -E` (`make_compiled_preamble.sh`), and (3) compiles a
small set of non-JIT kernels (arg_reduce, conv, gemv, layer_norm, random, rms_norm, rope, sdpa, fence) into
`mlx.metallib`. mlx-swift ships the output of (2) pre-generated (`Source/Cmlx/mlx-generated/*.cpp`), and Ember's
bundle ships the output of (3) (`Cmlx.framework/Versions/A/Resources/default.metallib`, built from the same commit).
So D = mlx-swift's own recipe, driven by CMake instead of SwiftPM.

### 2.3 Option D — exact build recipe (proven)

Sources: `git clone --depth 1 --branch 0.31.6 https://github.com/ml-explore/mlx-swift.git && git submodule update --init --depth 1`
(submodules: `Source/Cmlx/mlx` @ `ce45c52505c8158ea48d2a54e8caae05efd86bfe` = MLX 0.31.1; `Source/Cmlx/mlx-c` @ `0726ca922fc902c4c61ef9c27d94132be418e945`).
Copy `Source/Cmlx/mlx` → `mlx-src-patched/` and apply (lab copy: `EvalMLStack/mlx-src-patched/`, grep `PATCH`):

1. `CMakeLists.txt` (≈line 199): replace the `execute_process(… xcrun -sdk macosx metal … -E …)` that sets
   `MLX_METAL_VERSION` with `if(NOT DEFINED MLX_METAL_VERSION) set(MLX_METAL_VERSION 400) endif()`.
2. `mlx/backend/metal/CMakeLists.txt` `make_jit_source`: replace the `bash make_compiled_preamble.sh …` COMMAND with
   `${CMAKE_COMMAND} -E make_directory ${CMAKE_CURRENT_BINARY_DIR}/jit` + `${CMAKE_COMMAND} -E copy ${MLX_PREGENERATED_JIT_DIR}/${SRC_NAME}.cpp ${CMAKE_CURRENT_BINARY_DIR}/jit/${SRC_NAME}.cpp`.
3. `mlx/backend/metal/kernels/CMakeLists.txt`: `return()` at the top of `build_kernel_base`; the `mlx.metallib` custom
   command becomes `${CMAKE_COMMAND} -E copy ${MLX_PREBUILT_METALLIB} ${MLX_METAL_PATH}/mlx.metallib`.
4. `mlx/backend/metal/device.cpp` `load_default_library`: after the `"Resources/mlx"` attempt add
   `load_colocated_library(device, "../Resources/mlx")` — a statically linked MLX resolves `current_binary_dir()` to
   `Contents/MacOS`, and **non-code files may not live in `Contents/MacOS` or `Contents/Frameworks`** (codesign:
   "code object is not signed at all — In subcomponent: …/mlx.metallib"). With the patch the metallib lives in
   `Contents/Resources/mlx.metallib`. Verified by removing every other copy: loads from Resources; with none →
   `MLX error: Failed to load the default metallib. library not found …`.

```sh
cmake -S mlx-src-patched -B build/mlx-jit -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_DEPLOYMENT_TARGET=14.4 \
  -DMLX_METAL_JIT=ON -DBUILD_SHARED_LIBS=OFF -DMLX_BUILD_TESTS=OFF -DMLX_BUILD_EXAMPLES=OFF -DMLX_BUILD_BENCHMARKS=OFF \
  -DMLX_BUILD_PYTHON_BINDINGS=OFF -DMLX_BUILD_GGUF=OFF -DMLX_BUILD_SAFETENSORS=ON \
  -DMLX_PREGENERATED_JIT_DIR=$PWD/mlx-swift/Source/Cmlx/mlx-generated \
  -DMLX_PREBUILT_METALLIB=$PWD/cmlx-from-app/Cmlx.framework/Versions/A/Resources/default.metallib \
  -DCMAKE_INSTALL_PREFIX=$PWD/build/mlx-jit-install
cmake --build build/mlx-jit && cmake --install build/mlx-jit      # 206 steps, real 54 s (user 4m58s)
cmake -S mlx-swift/Source/Cmlx/mlx-c -B build/mlxc-jit -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_DEPLOYMENT_TARGET=14.4 \
  -DMLX_C_USE_SYSTEM_MLX=ON -DMLX_C_BUILD_EXAMPLES=OFF -DBUILD_SHARED_LIBS=OFF \
  -DMLX_DIR=$PWD/build/mlx-jit-install/share/cmake/MLX -DCMAKE_INSTALL_PREFIX=$PWD/build/mlx-jit-install
cmake --build build/mlxc-jit && cmake --install build/mlxc-jit   # → lib/{libmlx.a 36.6 MB, libmlxc.a, mlx.metallib 3,817,916 B}
```
CMake still FetchContents `metal-cpp_26.zip` (developer.apple.com), fmt and nlohmann-json — vendor them for offline
builds. The CMake also bakes the absolute build path of `mlx.metallib` as the last-resort `METAL_PATH`
(`strings` shows `/…/build/mlx-jit/mlx/backend/metal/kernels//mlx.metallib`) — harmless, but it masks a missing
bundled metallib on the build machine; test bundles on a machine/user without that path or rename it (as done here).
The 3.8 MB metallib must be vendored (taken from the 1.7.1 bundle, or from any mlx-swift 0.31.6 build on a Mac with Xcode).

Rust side (`EvalMLStack/mlx-qwen3/`): `build.rs` runs `bindgen 0.72` on `mlx/c/mlx.h`
(`LIBCLANG_PATH=/Library/Developer/CommandLineTools/usr/lib`), then for mode D:
`rustc-link-lib=static=mlxc`, `static=mlx`, frameworks `Metal Foundation QuartzCore Accelerate`, `c++`;
`MACOSX_DEPLOYMENT_TARGET=14.4`. Result: `otool -L` shows only system frameworks + libc++/libSystem/libiconv/libobjc,
`minos 14.4`, 21,370,736 B. (Modes B and C are the same file with `MLX_LIB_DIR` / `CMLX_FRAMEWORK_DIR`.)

```sh
cd EvalMLStack/mlx-qwen3
MLX_STATIC=1 MLXC_DIR=$PWD/../build/mlx-jit-install LIBCLANG_PATH=/Library/Developer/CommandLineTools/usr/lib \
  MACOSX_DEPLOYMENT_TARGET=14.4 CARGO_TARGET_DIR=target-static cargo build --release
./target-static/release/mlx-qwen3 <model_dir> <max_tokens> "<user prompt>"   # DUMP_PROMPT=1 prints prompt + ids
```

### 2.4 The spike (`EvalMLStack/mlx-qwen3/src/main.rs`, ~490 lines)

- Loads every `*.safetensors` in the dir with `mlx_load_safetensors` on the CPU stream, merges maps, `eval`s all weights
  (unified memory; safetensors are mmapped → "load" is 0.03–0.23 s from the page cache).
- Qwen3 block exactly as `MLXLLM/Models/Qwen3.swift:15-194`: `mlx_quantized_matmul(x, w, scales, biases, transpose=true,
  gs 64, bits 4, "affine")` for every Linear; embedding = `take_axis` on weight/scales/biases + `mlx_dequantize`; q/k
  RMSNorm on head_dim before RoPE (`mlx_fast_rms_norm`, eps from config); `mlx_fast_rope(dims=head_dim, traditional=false,
  base=rope_theta, scale=1, offset=cache.offset)`; `mlx_fast_scaled_dot_product_attention(scale=head_dim^-0.5,
  mask "causal" when L>1 else "")`; MLP `down(silu(gate)·up)` with **compiled silu** (`mlx_compile(closure, shapeless=true)`);
  tied head = `quantized_matmul` against `embed_tokens`; last position sliced before the final norm.
- KV cache = port of `KVCacheSimple` (step 256, `mlx_zeros` + `mlx_concatenate_axis` growth, `mlx_slice_update`, view slice).
- Prefill chunking + pipelined greedy decode exactly like mlx-swift-lm (`mlx_async_eval`, `mlx_array_item_int32`);
  `mlx_set_cache_limit(128 MiB)`; `mlx_clear_cache` between prefill chunks.
- Chat template via minijinja, tokenization via `tokenizers` (see §2.6).

Sample output (static D build, user's 4B model, `"Перечисли ключевые решения встречи списком."`):
```
- Утвердить стратегию развития компании на следующий год.
- Определить приоритеты в области цифровизации.
- Обсудить и согласовать распределение ресурсов между отделами.
…
load 0.09s | prompt 39 tok, TTFT 0.044s (884 tok/s prefill) | gen 114 tok in 1.14s = 99.9 tok/s | mlx peak 2283 MB
```

Performance (warm page cache; 4B = Qwen3-4B-Instruct-2507-4bit-DWQ-2510, 1.7B = Qwen3-1.7B-4bit-DWQ; "long" = 3567/3571-token prompt):

| build | 4B short decode | 4B long prefill | 4B long decode | 1.7B short decode | 1.7B long prefill | 1.7B long decode | MLX peak (4B long / 1.7B long) |
|---|---|---|---|---|---|---|---|
| **D static JIT** | **100.9 tok/s** | **2921 tok/s** | 77.4 | **214.3** | **7194** | 144.3 | 3289 / 2035 MB |
| C Ember Cmlx | 97.0 | 2753 | 78.4 | 210.3 | 6950 | 146.7 | 3303 / 2037 MB |
| B26 wheel macOS 26 | 92.3 | 2852 | 73.6 | 200.1 | 7008 | 142.3 | 3289 / 2035 MB |
| B14 wheel macOS 14 | 95.1 | **770** | 70.4 | 209.7 | **1807** | 105.6 | 3289 / 2035 MB |
| python mlx-lm 0.31.2 (mlx 0.31.1, swift-like driver) | 91.2 | ~2045 (TTFT 1.744 s) | 72.3 | 192.9 | — | — | — |

Process memory (`/usr/bin/time -l`): 4B short → max RSS 2.42–2.44 GB, peak footprint 2.59–2.72 GB; 4B 2.3k-token prompt →
footprint 3.51 GB; 6.7k-token prompt → 4.23 GB; 1.7B short → RSS 1.13 GB, footprint 1.33 GB; 1.7B 2.3k prompt → 2.34 GB.
First ever run of a JIT build: TTFT 0.57–2.5 s extra (runtime Metal compile of the kernels used; cached afterwards by the
system Metal shader cache, per process identity — `$(getconf DARWIN_USER_CACHE_DIR)/com.apple.metal`).

### 2.5 Numerical parity (proven)

- **Rust (D) vs Ember's own `Cmlx.framework` (C)**, greedy, `GEN_IDS` compared: 4B short 114/114 identical, 4B 3567-token
  prompt 100/100, 1.7B short 174/174, 1.7B long 100/100. ⇒ the Rust forward on a source-built MLX reproduces Ember's
  engine bit-for-bit (given the same graph).
- **Rust vs python mlx-lm** (the upstream mlx-swift-lm ports), mlx 0.31.1 macOS-26 wheel, both sides driven
  mlx-swift-lm style (`EvalMLStack/pyref/parity_swiftlike.py`, `parity.sh`): 4B 122/122, 1.7B 180/180, 4B with a
  3567-token prompt (4 prefill chunks of 1024 + 2.5k KV growth) 102/102 — **FULL MATCH**.
- Two drift sources found and fixed: (1) un-compiled silu → divergence at token 38 in both models; (2) python's
  "hold back one prompt token" prefill ≠ mlx-swift-lm's "remaining tokens in one call" → also diverges at token 38.
- Different MLX builds (B14/B26 vs C/D) give different greedy continuations after a few dozen tokens: **the kernel
  build is part of the observable behavior.** D is the only option that is both rebuildable here and identical to Ember.

### 2.6 Tokenizer + chat template parity

Rust: `tokenizers = { version = "0.23.2", default-features = false, features = ["onig"] }`,
`minijinja = { version = "3.1.0", features = ["json", "builtins", "loop_controls"] }`,
`minijinja-contrib = { version = "3.1.0", features = ["pycompat"] }`.
- `Environment::set_syntax(SyntaxConfig::builder().trim_blocks(true).lstrip_blocks(true).build())` (HF semantics; the
  minijinja 3 API moved from `set_trim_blocks`), `set_unknown_method_callback(minijinja_contrib::pycompat::unknown_method_callback)`
  — the Qwen3 1.7B/4B/8B template calls `.startswith`, `.endswith`, `.split`, `.strip`, `.lstrip`, `.rstrip` (without it:
  `UnknownMethod: string has no method named startswith`).
- Context: `messages`, `add_generation_prompt: true`, `bos_token`, `eos_token`, and `enable_thinking: false` **only on the live path**.
- `Tokenizer::encode(text, add_special_tokens=false)` (Qwen2 tokenizer adds nothing either way).
- Reference built here with CLT: `EvalMLStack/swift-tokparity` (swift-transformers 0.1.24 + Jinja 1.3.0, mirrors
  `EmberTokenizerLoader` + `TokenizerBridge`). Results: identical ids for the plain RU prompt (39/43 tokens) and a
  Unicode-heavy prompt (emoji ZWJ sequences, flags, ligatures, combining accents, CJK, `«»`, `₽`, tabs, `{{ }}`) on both
  the 2507 template and the 1.7B tokenizer_config template (172/176 tokens).
- **Known divergence**: `".\r\n"` — HF `tokenizers` (= python transformers) yields one token 3224 (`".\r\n"`), swift-transformers
  0.1.24 yields `13 ('.') + 319 ('\r\n')`. Rust is the "correct" one; Ember transcripts use `\n` only, so impact ≈ none,
  but a user-edited template/system prompt containing CRLF would tokenize differently.
- WhisperKit side: `tokenizers::decode(ids, false)` matched swift-transformers on every Whisper segment (FINDINGS §5.10).

### 2.7 LLM components to (re)implement in Rust

1. mlx-c FFI (bindgen) + RAII array wrapper; **install `mlx_set_error_handler`** (default handler prints and exits the
   process — e.g. a missing metallib kills the app).
2. Qwen3 model (tied + untied head), safetensors loading across shards, config parsing (`quantization.mode` optional, default affine).
3. `KVCacheSimple`, `QuantizedKVCache` (8-bit, group 64, start 256) + quantized SDPA, `trimPromptCache` (live prefix cache).
4. Prefill (step 1024) + pipelined token iterator; samplers (argmax, TopP/minP/topK chain, categorical — all exist in mlx-c:
   `mlx_argsort`, `mlx_cumsum`, `mlx_put_along_axis`, `mlx_take_along_axis`, `mlx_argpartition`, `mlx_logsumexp`,
   `mlx_random_categorical`, `mlx_where`); repetition penalty ring (128).
5. Stop-token set (config/generation_config/tokenizer/unknown); `NaiveStreamingDetokenizer` (Character-count diff → use
   grapheme count, U+FFFD hold-back, `\n` segment reset); `ThinkStripper`.
6. Chat-template loader with the 3-way fallback; `enable_thinking` only on live; `/no_think` suffix on summary.
7. Memory policy: cache limit 128 MiB, `clear_cache` on unload/after summary, RAM gate, unload-after-use lifecycle.
8. Threading: MLX streams are not thread-safe across concurrent graph building — keep one generation at a time per
   model (Swift serializes via `ModelContainer.perform`); live and summary models are separate containers and never run
   concurrently by design (live unloaded before summary, `LiveLLM.swift:7-12`).

---

## 3. Whisper (CoreML) — objc2-core-ml spike

Full report with every constant and `file:line` into WhisperKit 0.14.1: **[`whisperkit-coreml-findings.md`](whisperkit-coreml-findings.md)** (copy of `EvalMLStack/whisper-coreml/FINDINGS.md`; cited as "FINDINGS §n" throughout this doc)
(506 lines; code `src/{coreml.rs,whisper.rs,main.rs}` 1344 lines; Swift reference harness `parity-swift/` built with CLT
against the real WhisperKit 0.14.1; raw outputs `parity-out/`). Highlights:

- Crates: objc2 0.6.5, objc2-foundation 0.3.2, objc2-core-ml 0.3.2 (features `MLModel MLModelConfiguration MLMultiArray
  MLFeatureProvider MLDictionaryFeatureProvider MLFeatureValue MLModelDescription MLFeatureDescription
  MLMultiArrayConstraint MLFeatureType objc2-core-video`), objc2-core-video 0.3.2, half 2.7.1, tokenizers 0.23.2, rand 0.9.5;
  libcompression for the compression ratio.
- Apple APIs: `MLModel modelWithContentsOfURL:configuration:error:`, `MLModelConfiguration.computeUnits`
  (mel `.cpuAndGPU`, encoder `.cpuAndNeuralEngine`, decoder `.cpuAndNeuralEngine`, prefill `.cpuOnly`),
  `MLMultiArray initWithShape:dataType:error:` (Float16/Int32/Float32) or `initWithPixelBuffer:shape:` over a
  `kCVPixelFormatType_OneComponent16Half` IOSurface (WhisperKit style; no speed difference), `MLFeatureValue
  featureValueWithMultiArray:`, `MLDictionaryFeatureProvider initWithDictionary:error:`, `predictionFromFeatures:error:`,
  `featureValueForName:` → `multiArrayValue`, `strides`, `dataPointer` (deprecated → `getMutableBytesWithHandler:`),
  `compression_encode_buffer(…, COMPRESSION_ZLIB)`.
- IO: small — mel `audio F16[480000]` → `[1,80,1,3000]`; encoder → `[1,768,1,1500]`; decoder KV `[1,9216,1,224]`, logits
  51865. turbo — mel `[1,128,1,3000]`, encoder `[1,1280,1,1500]`, KV `[1,40960,1,224]` (32 layers × 1280), logits 51866,
  plus `TextDecoderContextPrefill` (`task`,`language` → KV `[1,40960,1,3]`).
- **Parity**: small 9/9 and turbo 5/5 cases token-id identical to WhisperKit (live and strict, forced `ru`/`en`, `nil`,
  52.8 s mixed file with VAD chunking and multi-window seek, 1.8 s and 0.9 s live clips); turbo strict 1 window differs
  only because it falls back to T>0 sampling, where WhisperKit itself is non-deterministic (3 runs, 3 results).
- Performance (warm ANE cache): small — encoder 44–59 ms, 8.7–12 ms/token, RTF 0.064–0.094 on 9.45 s, RSS 196 MB;
  turbo — encoder 275–282 ms, 35 ms/token, RTF 0.25–0.26 (9.45 s), 0.136 (52.8 s strict), RSS 339 MB.
- **First load (ANE compile)**: small 26 s, turbo **184.5 s** (RSS 1.89 GB during compile). Cached in
  `~/Library/Caches/<bundle id or executable name>/com.apple.e5rt.e5bundlecache/<OS build>/…`; a different executable
  name or a different model path forces a full recompile. ⇒ **the Rust app must keep bundle id `com.kslff.ember` and the
  exact model directory**, otherwise every Whisper user pays up to 3 minutes after the OTA (needs a "preparing model" UI
  state either way; whether a signature change invalidates the cache is untested).
- Gotchas: CoreML outputs have **padded strides** (`key_cache_updates [1,9216,1,1]` strides `[294912,32,32,1]`, logits
  `[51872,51872,1]`) — always index through `strides()`; objc2 CoreML types are not `Send`/`Sync` (wrap; WhisperKit shares
  one MLModel across ≤16 concurrent VAD chunks); wrap every predict in `objc2::rc::autoreleasepool`; no entitlements or
  signing needed for CoreML/ANE.
- **Ember-visible WhisperKit quirks to keep** (not fix): `noSpeechProb` hard-coded 0 (silence check inert); `language=nil`
  forces `<|en|>` (Russian audio gets translated) — Ember always passes `AppLanguage.current.rawValue`
  (`AppModel.swift:449-451`); audio ≤ 1.0 s is never decoded (`windowClipTime`); a window decoded with a single
  timestamp pair skips the rest of the window; live and strict differ **only** in fallback count (5 vs 2: T ∈ {0..1.0} vs
  {0,0.2,0.4}, f16 steps of 0.2) and VAD chunking for >30 s (strict); thresholds 2.4 / −1.0 / 0.6 / first-token −1.5 are the
  DecodingOptions defaults in both modes (Ember's comment "strict enables thresholds" is wrong).
- Tokenizer files: `<root>/models/openai/whisper-{small,medium,large-v3}/tokenizer.json` (turbo → `whisper-large-v3`);
  WhisperKit/swift-transformers also hit the HF hub on every init even when local files exist — the Rust port should load
  locally and only download when missing (same layout).
- Not yet in the spike (tracked in FINDINGS §6 ✱): lazy load on first transcribe, live early-stop hook, tokenizer
  download, AVFoundation audio loading for non-16 kHz files, concurrent VAD chunks.

### 3.1 Fallback: whisper.cpp via whisper-rs (evaluated, not recommended)

`EvalMLStack/whisperrs-spike/`: `whisper-rs = { version = "=0.16.0", features = ["metal"] }` builds here with CLT
(22 s; ggml Metal shaders are embedded and compiled at run time, statically linked — `otool -L` shows only libc++/
libSystem/libobjc). Model `ggml-large-v3-turbo.bin` (1,624,555,275 B from `ggerganov/whisper.cpp`).
Greedy, `language=auto`, warm: test_ru 9.45 s → 1.10 s (RTF 0.116), test_en 7.98 s → 1.04 s (0.131), long_ru 54.5 s →
2.08 s (**0.038**), RSS 1.92 GB; model load 475 ms warm (first process after download ≈ 20 s wall incl. reading 1.6 GB +
first Metal shader compile). Text quality good (numbers as digits: «12%», «2000»).
Migration cost: **every Whisper user re-downloads 1.6 GB** (different file format), timestamps/segmentation/punctuation
differ from WhisperKit (e.g. `[0.00-1.54] Добрый день, коллеги!` vs WhisperKit-small `[0.00-1.80]`), and none of
WhisperKit's fallback/VAD quirks apply. Only worth it if the CoreML port proves unmaintainable.

---

## 4. GigaAM v3 via sherpa-onnx

Ember (`TranscriptionService.swift:322-371`): `SherpaOnnxOfflineRecognizer` with feat `{sampleRate 16000, featureDim 64}`,
model `{tokens, transducer {encoder.int8.onnx, decoder.onnx, joiner.onnx}, numThreads 4, modelType "nemo_transducer"}`
and the Swift wrapper defaults: provider `"cpu"`, debug 0, modelingUnit `"cjkchar"`, decodingMethod `"greedy_search"`,
maxActivePaths 4, hotwordsScore 1.5, blankPenalty 0 (`Vendor/SherpaOnnxAPI.swift:142-145, 589-610, 655-666`).
Built off-main in a detached task; one recognizer behind an `NSLock` (`GigaBox`, `:11-31`) because the final pass decodes
mic + system concurrently; `beginNativeWork/endNativeWork` counter so Quit waits for zero in-flight ORT runs
(`:392-416` — ORT throws during C++ static destruction otherwise).

Rust (`EvalMLStack/sherpa-spike/`, `sherpa-spike-static/`):
```toml
sherpa-onnx     = { version = "=1.13.2", default-features = false, features = ["static"] }   # or "shared"
sherpa-onnx-sys = { version = "=1.13.2", default-features = false, features = ["static"] }
```
- **Pin the -sys crate**: `sherpa-onnx 1.13.2` depends on `sherpa-onnx-sys ^1.13.2`, which resolves to 1.13.8 →
  `error[E0063]: missing field window_shift_ratio / compute_confidence / attenuation_limit_db` (FFI structs grew).
  Also an ABI hazard against 1.13.2 libraries.
- **Static** (recommended): the build script downloads `sherpa-onnx-v1.13.2-osx-arm64-static-lib.tar.bz2` (18.7 MB;
  set `SHERPA_ONNX_ARCHIVE_DIR` to a vendored copy for offline/reproducible builds). Binary 23.9 MB, no extra dylibs,
  libs minos 11.0/13.4 (OK for 14.4).
- **Shared** (works but worse): `libsherpa-onnx-c-api.dylib` + `libonnxruntime.1.24.4.dylib`; **libonnxruntime minos 15.5
  → would break macOS 14.4–15.4 users**; the -sys crate's `rustc-link-arg=-Wl,-rpath,…` does **not** reach the final binary
  (dependency build scripts can't add link args to dependents) → `dyld: Library not loaded: @rpath/libsherpa-onnx-c-api.dylib
  … no LC_RPATH's found` until the app crate's own `build.rs` adds `-rpath @executable_path/../Frameworks`.
- Ember's own artifact (willwade `sherpa-onnx-spm` release 1.13.2: `sherpa-onnx.xcframework` `libsherpa-onnx.a` 40 MB +
  `onnxruntime.xcframework` `libonnxruntime.a` 128 MB, universal, minos 11.0/13.4) is the same 1.13.2/ORT 1.24.4 code;
  usable only with custom link lines (the crate expects 13 separately named static libs).

Run on the user's copied model (`models/gigaam`, config above, `giga_chunks` + `giga_utterances` ported 1:1 from
`TranscriptionService.swift:592-654`):
```
load: 306–688 ms, maxrss 344–358 MB
[test_ru.wav] добрый день коллеги сегодня мы обсуждаем бюджет на третий квартал и сроки запуска нового продукта пожалуйста подготовьте отчет до пятницы
  tokens=137 ts=137   utt [0.08-9.54] …          audio 9.45 s, decode 456 ms, RTF 0.048
[test_en.wav] text: "   " (4 tokens — Russian-only model; Ember's hasSpeech filter drops it)
[long_ru.wav 54.5 s] chunks at 0 / 24.10 / 46.25 s (quietest-0.3 s cut near 25 s), 8 utterances split at ≥0.9 s pauses,
  decode 3724 ms, RTF 0.068, maxrss 413 MB
```
Notes for the port: output is lowercase, no punctuation, `ё`→`е`; `tokens.txt` is a 34-symbol **character** vocabulary
(token 0 = space), so the `▁` replacement in `gigaUtterances` is a no-op for this model but must stay; the Swift code clamps
an utterance end to the chunk end (`min(base+piece.end, chunkEnd)`, `:579`) — the spike printout didn't clamp, the port must.
API: `OfflineRecognizer::create(&OfflineRecognizerConfig)`, `create_stream()`, `accept_waveform(16000, &samples)`,
`decode(&stream)`, `get_result() → {text, tokens, timestamps}`; the crate marks both types `Send + Sync` — still keep the
mutex (C API not documented re-entrant), and the in-flight counter for clean quit.

---

## 5. TinyASR (external process — keep as is)

Ember never links TinyASR; it runs the downloaded binary (`TinyASR.swift`, `TinyASRLiveStream.swift`). The binary is a
self-contained arm64 Mach-O (links only Security, CoreFoundation, libSystem; ad-hoc signed,
`Identifier=ember-tinyasr-macos-arm64-55554944…`). Its `--help`:
```
Usage: ember-tinyasr --model MODEL.tzf --vad VAD.onnx (--input AUDIO.wav | --stream)
                     [--language en|ru|uk|auto] [--beam 1|4] [--start-language en|ru|uk]
Stream mode reads a 32-bit little-endian sample count (1...5120) followed by that many signed PCM16 LE samples
at 16 kHz. Each frame receives one flushed line of TinyASR session events as a JSON array, plus one on EOF.
```
- File mode (`TinyASR.swift:186-222`): temp dir `$TMPDIR/ember-tinyasr-<UUID>` (0700), write `audio.wav` 16 kHz mono
  **PCM16** (AVAudioFile float→int16), stdout → `words.jsonl`, stderr → /dev/null; args
  `--model <dir>/en-ru-uk.tzf --vad <dir>/silero_vad.onnx --language <en|ru|uk|auto> --beam <1|4> --input <wav>`;
  poll every 20 ms for abort → `terminate()`; non-zero exit → error "TinyASR exited with code N". Each JSONL line = one
  segment `[{"text","start","end","join"?}]`; words joined with " " unless `join==true`; start/end clamped to [0, duration].
  Beam 4 for final/strict/interruptible, 1 for live (`TranscriptionService.swift:438-441`).
- Stream mode (`TinyASRLiveStream.swift`): args + `--stream --start-language <lang or en>` and beam 1; frame =
  `u32 LE count (≤5120)` + `i16 LE` (`round(clamp(x,−1,1)·32767)`, non-finite → 0); `F_SETNOSIGPIPE` on stdin; one reply line
  per frame read with `poll(150 ms)` + raw `read(8192)`, 8 s deadline, 1 MiB line cap; events `commit` (words) / `partial`
  (open + tail, provisional) / others ignored (`TinyASR.swift:132-146`).
- Measured from the lab copy: file mode test_ru 0.69 s wall / test_en 0.38 s, RSS ≈ 146 MB. `--language auto` on the
  Milena RU clip came out **Ukrainian** ("Добрий день, колеги! Сьогодні…"); `--language ru` gives correct Russian
  ("Добрый день, коллеги! … отчёт до пятницы."). Stream mode: 30 frames, max reply latency 183 ms, events seen
  `commit, eou, language, partial` (event keys `at, lang, open, p, tail, type, words`); EOF reply carries the final
  `eou` + `commit`.
- Rust: `std::process::Command` with piped stdin/stdout, `libc::fcntl(fd, F_SETNOSIGPIPE, 1)`, `libc::poll`, serde_json.
  Download/verify/unpack with `sha2` + `flate2` (or keep `/usr/bin/gzip -dc` for identical behavior).

---

## 6. Audio utilities

- Ember resamples **only with `AVAudioConverter`** (default quality): mic/system capture → 16 kHz live + 48 kHz files
  (`RecordingEngine.swift:31-49,174-176`, `SystemAudioTap.swift:35-37,136-137`), file → 16 kHz for GigaAM/TinyASR
  (`TranscriptionService.swift:524-546`), mixer (`AudioMixer.swift:96-97`); WhisperKit's `transcribe(audioPath:)` reads with
  AVAudioFile + AVAudioConverter in 10-min chunks and sums channels (FINDINGS §3.3). Writes: CAF/WAV float32 (AVAudioFile),
  AAC `.m4a` (`kAudioFormatMPEG4AAC`, `AVEncoderAudioQualityKey .medium`, `AudioMixer.swift:143-152`), PCM16 WAV for TinyASR.
- Because Whisper/GigaAM outputs depend on exact samples (FINDINGS risk §7 "audio front-end"), **use AVFoundation through
  objc2-avf-audio 0.3.2 for every path that feeds a recognizer**: `AVAudioFile initForReading:error:`,
  `processingFormat`, `readIntoBuffer:error:`, `AVAudioConverter initFromFormat:toFormat:`,
  `convertToBuffer:error:withInputFromBlock:` (block2), `AVAudioPCMBuffer initWithPCMFormat:frameCapacity:`,
  `floatChannelData`, `AVAudioFile initForWriting:settings:commonFormat:interleaved:error:`, `writeFromBuffer:error:`.
  AAC encoding has no pure-Rust equivalent — AVAudioFile (or ExtAudioFile from AudioToolbox) is required anyway.
- `rubato` 5.1.1 spike (`EvalMLStack/audio-spike`, API: `Fft::<f32>::new(48000, 16000, 1024, 1, FixedSync::Input)`,
  `process_all_into_buffer` with `audioadapter_buffers::direct::SequentialSlice` 5.2.0): 48 k→16 k of 6.4 s in 3.9 ms
  (1648× realtime), 60 min in 2.17 s; vs `afconvert` (CoreAudio SRC): 103,010 vs 103,009 samples, **SNR 38.2 dB at lag 0**
  (not bit-identical); GigaAM text identical on both. Use rubato only for display/levels or non-recognizer paths. Note
  rubato ≥1.0 changed API completely (audioadapter buffers; `SincFixedIn` is gone) — 0.16.2 examples don't apply.
- `hound` 3.5.1: reads/writes PCM16/f32 WAV; matches AVAudioFile for 16 kHz s16 input bit-for-bit (FINDINGS §3.3). TinyASR
  temp WAV written as `round(clamp(x)·32767)` i16 — check against AVAudioFile's float→int16 conversion (Ember uses
  AVAudioFile with `commonFormat .pcmFormatFloat32` → file PCM16; rounding mode unverified, see Open questions).

---

## 7. Build, link, bundle, sign — consolidated gotchas

1. **No `metal` compiler**: anything that compiles `.metal` at build time fails (mlx-rs/mlx-sys, MLX CMake as is). Runtime
   compilation (`newLibraryWithSource`) works: MLX JIT, ggml/whisper.cpp, CoreML.
2. **Deployment target 14.4**: PyPI `mlx-metal` macOS-26 wheel is minos 26.0; k2-fsa sherpa **shared** `libonnxruntime`
   is minos 15.5. Static MLX (D) and static sherpa are fine. Set `MACOSX_DEPLOYMENT_TARGET=14.4` for cargo and
   `-DCMAKE_OSX_DEPLOYMENT_TARGET=14.4` for CMake.
3. **rpath**: dependency build scripts cannot add `-rpath` to the final binary; put
   `cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks` in the app crate's `build.rs` if any dylib is bundled.
4. **Non-code in Frameworks/MacOS** breaks `codesign --verify --deep --strict` ("code object is not signed at all — In
   subcomponent: …mlx.metallib"). Put data in `Contents/Resources`, or wrap a dylib + its resources as a real
   `X.framework` (`Versions/A/{X, Resources/Info.plist, Resources/mlx.metallib}`, `Current` + top-level symlinks,
   `install_name_tool -id @rpath/X.framework/Versions/A/X`, `-change` in the executable) — both verified.
5. **Hardened runtime + ad-hoc signing**: with `codesign -o runtime`, every bundled dylib/framework fails to load
   ("mapping process and mapped file (non-platform) have different Team IDs") unless the app has
   `com.apple.security.cs.disable-library-validation` (verified both ways). Ember 1.7.1 signs **without** hardened runtime.
   Fully static linking (MLX D + sherpa static + whisper via system CoreML) avoids the issue entirely.
6. **Sign inside-out**: sign dylibs/frameworks, then helper executables, then the `.app` (avoid `--deep` for production).
   The downloaded TinyASR binary keeps its own ad-hoc signature (lives in Application Support, not in the bundle).
7. **ANE compile cache identity**: keep `CFBundleIdentifier = com.kslff.ember` and model paths (FINDINGS §5.7).
8. **mlx-c error handler** exits the process by default — set one.
9. **Build-time downloads**: MLX CMake fetches metal-cpp/fmt/json; sherpa-onnx-sys fetches its archive. Vendor them.
10. `bindgen` needs `LIBCLANG_PATH=/Library/Developer/CommandLineTools/usr/lib` (CLT ships `libclang.dylib`).

---

## 8. Master list — components to (re)implement in Rust

LLM (MLX): see §2.7 (1–8). Whisper: FINDINGS §6 items 1–13 (+ Ember post-processing `cleanText`, `hasSpeech`,
`isHallucination`, `collapseRepeats`, `TranscriptionService.swift:656-717`). GigaAM: recognizer config, `gigaChunks`
(28 s max / 25 s target / ±3 s search / 0.3 s window, 800-sample step), `gigaUtterances` (0.9 s pause, 0.3 s tail),
mutex + in-flight counter. TinyASR: asset download/verify/unpack/stage, presence check by exact sizes, file mode, stream
mode framing + reply reader, JSON → segments. Shared: model download managers for all 4 layouts (incl. HubFetch's
`?blobs=true` listing and size-based resume), dirSize progress, cancel = delete dir (except TinyASR), RAM gate,
load/unload lifecycle and status enums (`TranscriptionStatus`, `SummaryStatus`), abort flags, quit-waits-for-native-work.

### 8.1 Spike inventory (`/Users/kslff/ember-rs-lab/EvalMLStack/`, ~14 GB incl. model copies)

| Path | What | Rebuild / run |
|---|---|---|
| `mlx-qwen3/` | Qwen3 forward + greedy decode over mlx-c (modes: `MLX_STATIC=1` → D; `CMLX_FRAMEWORK_DIR` → C; `MLX_LIB_DIR` → B) | §2.3 commands; `DUMP_PROMPT=1` prints prompt/ids/`GEN_IDS`; `PROMPT_REPEAT=n` |
| `mlx-src-patched/`, `build/mlx-jit*/` | patched MLX 0.31.1 source + static JIT build + mlx-c | §2.3 |
| `mlx-swift/`, `mlx-swift-lm/`, `whisperkit-src/` | upstream sources at Ember's pinned tags (0.31.6 / 3.31.4 / v0.14.1) | read-only references |
| `cmlx-from-app/Cmlx.framework` | copy of Ember 1.7.1's MLX engine (source of the JIT metallib) | — |
| `dl/mlxwheel{,14}/`, `build/mlxc*` | PyPI mlx-metal 0.31.1 wheels (macOS 26 / 14) + mlx-c built against them | option B |
| `pyref/` (`parity.py`, `parity_swiftlike.py`, `compare.py`), `parity.sh` | uv venv python 3.13, mlx 0.31.1, mlx-lm 0.31.2 reference | `PY=parity_swiftlike.py ./parity.sh <bin> <model> <n> "<prompt>"` |
| `swift-tokparity/` | swift-transformers 0.1.24 + Jinja 1.3.0 tokenization reference (CLT `swift build`) | `.build/release/tokparity <model> "<prompt>"` |
| `whisper-coreml/` | CoreML Whisper port + Swift WhisperKit parity harness + FINDINGS.md | FINDINGS §1 |
| `whisperrs-spike/` | whisper.cpp fallback | `whisperrs-spike <ggml.bin> <wav…>` |
| `sherpa-spike/` (shared), `sherpa-spike-static/` | GigaAM via sherpa-onnx 1.13.2 | `<bin> ../models/gigaam <wav…>` (shared needs `SHERPA_ONNX_LIB_DIR` at build) |
| `audio-spike/` | rubato 5.1.1 vs afconvert, hound PCM16 writer | `<bin> src48.wav af16.wav out.wav` |
| `bundle-test/{EmberLab,Static}.app`, `lab.entitlements` | packaging/signing experiments (§7) | — |
| `audio/` | `say` test files: `test_ru.wav` (Milena, 9.45 s), `test_en.wav` (Samantha, 7.98 s), `long_ru.wav` (54.5 s with pauses), `test_ru44.wav`, `src48.wav` | — |
| `models/` | copies: gigaam, tinyasr, Qwen3-4B-2507 (APFS clone), Qwen3-1.7B-4bit-DWQ (downloaded), whisperkit-coreml small + large-v3_turbo (downloaded), ggml large-v3-turbo | — |

Side effects outside the lab dir: ANE compile caches `~/Library/Caches/{whisper-coreml (838 MB), wc-alt-name (78 MB),
parity (300 MB)}` created by the Whisper spike (safe to delete; keeping `whisper-coreml` avoids a 3-min recompile when
re-running that spike); system Metal shader caches for the lab binaries. Homebrew `cmake` and `ninja` were installed.

---

## 9. Port risks / hard parts

1. **Bit-exactness depends on the kernel build.** Only the Ember-identical MLX build (D or C) reproduces today's
   summaries/live text token-for-token. Upgrading MLX later = new outputs; treat it as a product change.
2. **Swift-graph fidelity**: tiny graph differences (uncompiled silu, prefill split) change greedy text after ~40 tokens.
   Every op of `Qwen3.swift`, `KVCache.swift` (incl. quantized cache + quantized SDPA), samplers and penalty must be ported
   literally; verify with token-id diffs, not by eye. Sampled (T>0) paths can only be compared statistically (unseeded RNG
   in Swift too).
3. **Quantized KV cache (summary path)** wasn't spiked: `QuantizedKVCache` (`KVCache.swift:821-1108`) +
   `quantizedScaledDotProductAttention` (`:1884-1972`) + `trimPromptCache` (`:1871`) — all plain mlx ops
   (`mlx_quantize`, `mlx_quantized_matmul`, softmax), but they shape numerics of every >256-token summary pass.
4. **ANE recompile after OTA** (up to ~3 min for turbo) if bundle id or model path changes; RSS spike 1.9 GB during compile.
5. **WhisperKit quirks are behavior** (§3) — "fixing" them changes transcripts.
6. **Audio front-end** must stay on AVAudioConverter for identical recognizer input.
7. **Vendored binary artifacts**: the 3.8 MB JIT metallib (from Ember 1.7.1 / mlx-swift build), mlx-swift's pre-generated
   JIT sources, sherpa static archive. Need provenance + checksums in the repo/CI.
8. **Thread-safety**: objc2 CoreML types not Send/Sync; sherpa recognizer behind a mutex; one MLX generation at a time.
9. **First-run JIT Metal compile** adds 0.5–2.5 s to the first LLM pass after install/OS update (cached per process identity).
10. **Network on startup**: WhisperKit pings HF on every init; the Rust port should be offline-first — a behavior change
    that is desirable but must be deliberate (no user-visible effect except offline robustness).

## 10. Open questions

1. Is dropping macOS 14.4–15.x acceptable? If yes, the macOS-26 PyPI wheel (B26) is a simpler build but is **not**
   bit-identical to Ember and adds a 125 MB metallib + dylib framework. (Recommendation stays D.)
2. Where should the 3.8 MB JIT metallib come from in CI: extracted from the 1.7.1 bundle (checksum
   `default.metallib` = `mlx.metallib`, 3,817,916 B) or rebuilt on a Mac with Xcode from mlx-swift 0.31.6?
3. Does an ad-hoc signature change (new Rust binary, same bundle id) invalidate the e5rt ANE cache? (Untested; needs a
   machine that already has Ember's Whisper cache.)
4. AVAudioFile float→PCM16 rounding (TinyASR temp WAV): truncation vs rounding vs dither — verify before choosing hound.
5. Should the catalog size of `openai_whisper-large-v3_turbo` (1600 MB vs 3.0 GB on disk) stay as is (progress bar
   parity) or be corrected?
6. The `\r\n` tokenization difference (§2.6) — accept (Rust matches HF) or emulate swift-transformers?

## 11. Behavioral test checklist (1:1 verification)

LLM
- [ ] Greedy token ids for fixed prompts identical to Ember 1.7.1 (`Cmlx`) for each of the 6 catalog models (tied/untied heads, θ 1e6/5e6).
- [ ] Prompt ids for summary prompts (with `/no_think`, no `enable_thinking`) and live prompts (`enable_thinking=false`) identical to swift-transformers+Jinja for all 3 template variants (2507 `chat_template.jinja`, hybrid tokenizer_config template, ChatML fallback when template is missing/broken).
- [ ] Stop on `<|im_end|>`, on generation_config eos (151645/151643), on unknown token; maxTokens 1536/6144/1024/110 honored.
- [ ] Summary pass with kvBits 8 / start 256: output matches for a >256-token prompt.
- [ ] Repetition penalty 1.1 over last 128 (incl. prompt) — compare logits after processor on a fixed step.
- [ ] Live prefix cache: second pass prefills only the delta (`P=` stat), shrinking transcript re-anchors, >3000 tokens re-anchors, abort mid-pass returns partial text, `onText` every 3 chunks.
- [ ] Streaming detokenizer: Cyrillic/emoji never emitted half (U+FFFD hold-back); `\n` resets segment.
- [ ] `<think>` stripping; empty result → status error "empty".
- [ ] RAM gate messages (`low-memory`, `low-memory (8GB needed)`), unload frees memory (RSS returns near baseline), cache limit 128 MiB.
- [ ] Missing metallib / MLX error surfaces as an error state, never a process exit.

Whisper (see FINDINGS §4 cases)
- [ ] small + turbo: ru/en forced, `nil`→English, strict 52.8 s VAD file, live multi-window, 1.8 s clip, ≤1.0 s clip → empty.
- [ ] Fallback count 5 (live) vs 2 (strict); deterministic windows identical.
- [ ] Hallucination filters/collapse repeats unchanged; `<|…|>` stripped.
- [ ] First launch after OTA reuses ANE cache (no multi-minute "loading") when bundle id/path unchanged; "loading" state shown otherwise.
- [ ] Interruptible final pass stops between windows on abort; live pass ignores abort.
- [ ] Tokenizer loaded from `<root>/models/openai/whisper-*` offline; downloaded there when missing.

GigaAM
- [ ] Same text/tokens/timestamps as Ember on short and >28 s audio (chunk cut points 25 s ± 3 s at the quietest 0.3 s).
- [ ] Utterance split at ≥0.9 s gaps, end = last token + 0.3 s clamped to chunk end; English audio → filtered out.
- [ ] Concurrent mic+system decode serialized; quit during decode doesn't crash.

TinyASR
- [ ] Presence check by exact sizes + exec bit; re-download reuses verified weights (sha256) when only the binary changes.
- [ ] File mode beam 4 (final) / 1 (live); language auto/en/ru/uk mapping (unsupported → auto); abort terminates process.
- [ ] Stream mode: ≤5120-sample frames, partial/commit updates, 8 s timeout, EOF flush, stop() terminates.

Audio / packaging
- [ ] File→16 kHz samples identical to Ember (AVAudioConverter) for 48 kHz mic CAF and system-tap files.
- [ ] Release `.app`: `codesign --verify --deep --strict` passes; runs on macOS 14.4 (deployment target) and 26.x; no
      dylib load failures with/without hardened runtime as chosen.
- [ ] Offline launch with all models present: no network access needed for any engine.
