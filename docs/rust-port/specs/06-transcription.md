# 06 — Transcription (ASR) porting spec

Source of truth: `/Users/kslff/ember-rs/native` @ release/1.7.1. Paths below are relative to `native/` unless absolute.
Upstream library sources used for the WhisperKit section were checked out read-only at
`~/ember-rs-lab/SpecTranscription/WhisperKit` (tag `v0.14.1`, commit `3900754c`) and
`~/ember-rs-lab/SpecTranscription/swift-transformers` (tag `0.1.24`). Lines cited as `WK:<file>:<line>` are in
`WhisperKit/Sources/WhisperKit/`.

**Read this first: some assumptions in the brief are wrong for 1.7.1.**
- **Ember does no ML diarization.** No speaker-embedding extractor, no clustering, no `[С1]/[С2]`. The speaker label
  comes only from the **capture channel**: mic → `[Я]`, system → `[С]` (`Modules/Core/Core/Sources/Logic/Diarization.swift:3-26`,
  `Tests/DiarizationLogicTests.swift:4-5`). Ember uses no sherpa-onnx VAD, online recognizer or speaker API. The only
  sherpa-onnx object it uses is `SherpaOnnxOfflineRecognizer` (GigaAM).
- **`strict: true` is never used in production.** Every production call passes `strict: false`: live at
  `App/Sources/AppModel.swift:429`, final at `:930`, file fallback at `:757`. So Ember always runs WhisperKit with
  **`DecodingOptions()` defaults + `skipSpecialTokens = true` + `language`**. Those defaults *already* include the
  thresholds 2.4 / −1.0 / 0.6 / −1.5, so the code comment saying "lenient = no thresholds" is wrong (see §4.3).
- The GigaAM v3 model on disk uses a **33-character Cyrillic vocabulary with a space token**, not sentencepiece `▁` BPE
  (see §5.1). The code's comment says BPE; the algorithm still works.
- On the user's machine the selected engine is **TinyASR** (`ember.whisperModel = "tinyasr-en-ru-uk"`,
  `ember.tinyASRLanguage = "ru"`, `ember.language = "ru"`). No Whisper model is downloaded.

---

## 1. Data model

### 1.1 `TranscriptSegment` (`Modules/Core/Core/Sources/Models/TranscriptSegment.swift:22-45`)
| field | type | notes |
|---|---|---|
| `id` | String | default `UUID().uuidString` (uppercase hyphenated UUID) |
| `meetingId` | String | |
| `text` | String | |
| `startSeconds`, `endSeconds` | Double | seconds on the **shared capture clock** (0 = recording start) |
| `source` | `TranscriptSource` | `mic` / `system` / `unknown` (raw values persisted). Default `.unknown` |

- `TranscriptSource.tag` is the debug/live-timeline tag: `mic → "[mic]"`, `system → "[mac]"`, `unknown → nil`
  (`TranscriptSegment.swift:13-19`).
- `timecode` = `Format.timecode(startSeconds)` (mm:ss; defined in the Format helpers, see the shell/UI spec).

### 1.2 Persistence (`Modules/Services/Persistence/Sources/MeetingStore.swift`)
- Table `segment` (`:52-59`, plus a later `source` column, see the data spec):
  `id TEXT PK, meetingId TEXT NOT NULL indexed, text TEXT NOT NULL, startSeconds DOUBLE NOT NULL, endSeconds DOUBLE NOT NULL,
  idx INTEGER NOT NULL, source TEXT` (`SegmentRow` `:202-222`).
- `saveTranscript(meetingId:segments:)` (`:133-140`) runs one write transaction: `DELETE FROM segment WHERE meetingId=?`,
  then inserts each segment with `idx` = its array position. The whole transcript is **replaced** every time.
- `transcript(meetingId:)` reads `ORDER BY idx`. Unknown `source` strings decode to `.unknown`.
- Ember stores **no flat transcript text**. The "text format" exists only in derived forms (§9).

---

## 2. Engines and model catalog

### 2.1 Catalog (`Modules/Core/Core/Sources/Models/TranscriptionCatalog.swift`)
`TranscriptionEngine` = `whisperKit | gigaAM | tinyASR`. `all` is sorted by size, ascending (`:46-57`):

| id (persisted) | displayName | sizeMB | ramHintGB | badge | engine | group titleKey |
|---|---|---|---|---|---|---|
| `tinyasr-en-ru-uk` (`tinyASRId`) | `tinyasr` | 37 | 1 | – | tinyASR | `models.group.compact` |
| `gigaam-v3-rnnt` | `GigaAM v3` | 230 | 1 | – | gigaAM | `models.group.russian` |
| `openai_whisper-small` | `Small` | 480 | 1 | – | whisperKit | `models.group.multilingual` |
| `openai_whisper-medium` | `Medium` | 1500 | 2 | – | whisperKit | `models.group.multilingual` |
| `openai_whisper-large-v3_turbo` (`defaultId`) | `Large V3 Turbo` | 1600 | 3 | `.recommended` | whisperKit | `models.group.multilingual` |

- Group order: compact, russian, multilingual (`:60-64`).
- `engine(for:)`: an unknown id maps to `.whisperKit` (`:71-73`).
- Descriptions: `model.tinyasr.desc`, `model.gigaam.desc` (+ `model.ramHint`). Whisper cards use the generic RAM hint.
  Group and description strings live in `LocalizedStrings.swift` (en ≈`:45-47,120-121`, ru ≈`:304-306,379-380`,
  zh ≈`:640-641`).

### 2.2 Settings and selection rules
- `ember.whisperModel` (`SettingsStore.whisperKey`, `Settings/SettingsStore.swift:24`). It holds the selected ASR model
  id for **all** engines (the name is historical). The default is `openai_whisper-large-v3_turbo`.
  `SettingsStore.currentWhisperModelId()` (`:169-172`) returns the stored id only if it exists in the catalog; otherwise
  it returns `defaultId`. The pipeline always reads the model through this function (`AppModel.swift:269,713`).
- When a model is deleted in Settings while selected, the selection resets to `defaultId`
  (`Features/Settings/Sources/SettingsView.swift:111`).
- Selecting a card in Settings or Onboarding (`SettingsView.swift:659-666`, `OnboardingView.swift:258-266`):
  - `ready` → select the model.
  - `absent` or `failed` → select it and call `startDownload(id)`.
  - `downloading` → call `cancelDownload(id)`.
  - Onboarding's "Done" button is enabled only when `states[selected] == .ready` (`OnboardingView.swift:48`).
- `ember.tinyASRLanguage` (`SettingsStore.swift:25`): enum `TinyASRLanguage` with values `interface | auto | en | ru | uk`.
  The default and any invalid value both give `.interface` (`:179-181`). Mapping (`:7-16`):
  - `interface` → the app language if it is `en` or `ru`, else `nil` (zh → nil, i.e. auto-detect).
  - `auto` → `nil`.
  - `en`, `ru`, `uk` → the code itself.
  - `currentTinyASRLanguage()` applies this mapping to `AppLanguage.current`.
  - Settings shows this picker row only when the selected model is TinyASR (`SettingsView.swift:303-305,332-340`).
    Label keys: `settings.tinyasr.language` and `settings.tinyasr.language.<raw>`.
- Whisper language: `whisperLang()` = `AppLanguage.current.rawValue` (`en`/`ru`/`zh`) (`AppModel.swift:449-451`).
  Whisper is **always** given an explicit language. Auto-detect is never used, because Whisper otherwise translates
  ru→en. Deferred jobs capture the language when they are enqueued (`:565`) and pass it as `langOverride`.
- GigaAM ignores `language` (Russian only).

### 2.3 On-disk paths (`Modules/Core/Core/Sources/Models/ModelPaths.swift`)
`appSupport()` = `~/Library/Application Support/Ember` (created on access). **These paths must never change**, because
existing installs keep models there.
- Whisper: `<appSupport>/models/argmaxinc/whisperkit-coreml/<variant>/`. WhisperKit's `downloadBase` = `<appSupport>`;
  the Hub client appends `models/<repo>/`.
- Whisper tokenizer (written by WhisperKit/swift-transformers): `<appSupport>/models/openai/whisper-<size>/tokenizer.json`
  (+ `tokenizer_config.json`). The repo name comes from `tokenizerNameForVariant` (`WK:Utilities/ModelUtilities.swift:235-263`),
  and the variant is detected from logits dim / encoder dim (`:154+`): small → `openai/whisper-small`,
  medium → `openai/whisper-medium`, large-v3_turbo (logits 51866) → `openai/whisper-large-v3`. [INFERENCE: the mapping
  for 51866 is in the elided part of `detectVariant`. Verify it if a Whisper model gets installed.]
- GigaAM: `<appSupport>/models/gigaam/gigaam-v3-rnnt/`.
- TinyASR: `<appSupport>/models/tinyasr/tinyasr-en-ru-uk/`.

### 2.4 User's installed models (read-only listing, 2026-12-11)
```
models/gigaam/gigaam-v3-rnnt/        (dir 0755, files 0600)
  decoder.onnx          3,331,651
  encoder.int8.onnx   224,570,814
  joiner.onnx           1,440,448
  tokens.txt                  196
models/tinyasr/tinyasr-en-ru-uk/
  ember-tinyasr-macos-arm64   1,957,440  (0755, sha256 0f5513a9…5ca4b = matches the asset)
  en-ru-uk.tzf               38,257,705  (0644)
  silero_vad.onnx             2,204,103  (0644)
```
No `models/argmaxinc` directory exists, so no Whisper model is installed.

### 2.5 Download state machine (`Modules/Services/Transcription/Sources/TranscriptionService.swift:45-238`)
`states: [id: ModelDownloadState]` takes the values `absent | downloading(Double 0…1) | ready | failed(String)`.
- `refreshStates()` sets every catalog model not currently `downloading` to `isDownloaded ? ready : absent`. It runs in init.
- `isDownloaded(id)`:
  - tinyASR → `TinyASR.installed(dir)` (§6.1).
  - gigaAM → all 4 files in `GigaAMFiles.names` exist (existence only, no size check).
  - whisper → the directory contains entries with prefixes `MelSpectrogram`, `AudioEncoder` and `TextDecoder`, each with
    suffix `.mlmodelc` or `.mlpackage`.
- `startDownload(id)`:
  - Does nothing if a task already exists.
  - If the model is already downloaded, sets `.ready` and returns.
  - Otherwise sets `.downloading(0)` and starts the download task. When the task finishes uncancelled, its entry is removed.
- Progress for whisper and gigaAM: a poller sleeps 0.5 s, reads `dirSize(dir)` (recursive sum of `fileSizeKey`), and
  sets `min(0.99, size / (sizeMB*1_000_000))`. It updates only while the state is still `.downloading`.
  - Note: the real HF size of large-v3_turbo is ≈3.195 GB against the catalog's 1600 MB, and medium is ≈1.53 GB.
    Turbo's progress therefore reaches 0.99 at about half the download. This behaviour is shipped and must be kept 1:1.
- Progress for TinyASR: no poller. After each asset completes, progress = `min(0.99, Σ downloaded compressed file
  sizes / 37_000_000)`.
- When the download ends: `ready` if `isDownloaded`, else `failed("incomplete")`. On error: `failed(error.localizedDescription)`
  (or `ready` if the files happen to be complete). A cancelled task does not touch state.
- `cancelDownload`: cancels the task. For non-TinyASR models it **deletes the model dir**; TinyASR stages in a separate
  directory, so its installed dir survives. Then `state = isDownloaded ? ready : absent`. `cancelAllDownloads` applies
  the same steps to every task.
- `delete(id)`:
  1. `cancelDownload` and remove the dir; set `.absent`.
  2. If the model is loading, cancel the load and set `status = isReady ? .ready : .idle`.
  3. If the model is loaded, drop all engine handles and set `status = .idle`.
- Init side effect (`:64-71`): if the selected model is TinyASR **and** its weights are cached with correct sizes,
  `startDownload(tinyId)` runs. This upgrades the CLI binary (asset size mismatch → not "installed") while reusing the
  verified weights.

#### Whisper download
`WhisperKit.download(variant:downloadBase:progressCallback:)` with the default repo `argmaxinc/whisperkit-coreml`
(`WK:Core/WhisperKit.swift:241-298`):
1. `getFilenames(matching: "*<variant>/*")` (a network call to the HF API).
2. If more than one top-level folder matches, retry with `"*openai*<variant>/*"`.
3. `snapshot(matching:)` downloads every matching file to `<appSupport>/models/argmaxinc/whisperkit-coreml/<folder>/…`,
   with metadata under `.cache/huggingface/download/*.metadata` (etag, commit).

HF file lists (2026-12 tree API; mlmodelc folders also contain `weights/weight.bin` and analytics):
- small: `AudioEncoder.mlmodelc`, `MelSpectrogram.mlmodelc`, `TextDecoder.mlmodelc`, `config.json`, `generation_config.json` (total 486,487,465 B).
- medium: the same plus `*.mlcomputeplan.json` (1,529,654,233 B).
- large-v3_turbo: the same plus `TextDecoderContextPrefill.mlmodelc` (3,195,115,988 B).

#### GigaAM download (`Modules/Core/Core/Sources/Models/GigaAMFiles.swift`, `TranscriptionService.swift:174-187`)
- Repo `csukuangfj/sherpa-onnx-nemo-transducer-giga-am-v3-russian-2025-12-16`.
- URL `https://huggingface.co/<repo>/resolve/main/<name>`.
- Files in order: `encoder.int8.onnx`, `decoder.onnx`, `joiner.onnx`, `tokens.txt`.
- Downloads are sequential with `URLSession.shared.download`. Files already present are skipped. A non-2xx response
  throws `URLError(.badServerResponse)`. The temp file is moved into place directly, with no staging and no checksum.

#### TinyASR download
See §6.1.

---

## 3. TranscriptionService lifecycle (`TranscriptionService.swift`)
- `status`: `idle | loading | ready | transcribing | error(String)`. `isReady` = any of `kit`, `giga` or `tinyDirectory`
  is non-nil (at most one is ever set).
- `ensureLoaded(model:)` (`:241-261`):
  - If a load of the **same** model is already in flight, await it.
  - Otherwise cancel any other load in flight.
  - If this model is already loaded and ready, set `status = .ready` (unless `.transcribing`) and return.
  - Otherwise set `status = .loading`, start the load task, and await it. A request UUID guards against clearing a newer load.
- WhisperKit load (`:274-291`): `WhisperKit(WhisperKitConfig(model: id, downloadBase: appSupport))`, with no other
  options. Effects with WhisperKit 0.14.1 defaults (`WK:Core/Configurations.swift:49-92`, `WhisperKit.swift:60-91,300-350`):
  - `download = true`. It **always** calls `WhisperKit.download` → HF `getFilenames` (network), then `snapshot`. The
    snapshot switches to offline mode only when `NetworkMonitor` reports offline, and then it verifies the sha256 of LFS
    files against the metadata etags. [INFERENCE] Offline, `getFilenames` throws, so the Whisper load fails with
    `status = .error("Model not found…")`.
  - `prewarm = nil`, and `load = nil` → `config.modelFolder != nil` → **false**. CoreML models therefore load **lazily**
    on the first `transcribe` (`runTranscribeTask` checks `modelState != .loaded` → `loadModels()`, `WhisperKit.swift:991-993`).
  - `verbose = true`, `logLevel = .info`.
  - Compute units (`ModelComputeOptions` defaults, `WK:Core/Models.swift:137-166`, macOS ≥ 14):

    | model | compute units |
    |---|---|
    | MelSpectrogram | `.cpuAndGPU` |
    | AudioEncoder | `.cpuAndNeuralEngine` |
    | TextDecoder | `.cpuAndNeuralEngine` |
    | TextDecoderContextPrefill | `.cpuOnly` |
  - On success: `kit` set, others nil, `loadedModel = id`, `states[id] = .ready`, `status = .ready`.
  - On error: everything nil, `status = .error(localizedDescription)`.
- GigaAM load (`:322-371`):
  - Downloads first if missing. A download error sets `status = .error(msg)`.
  - Then a detached `.userInitiated` task builds the recognizer (inside `beginNativeWork/endNativeWork`). Config in §5.
  - A nil box gives `status = .error("gigaam load failed")`.
- TinyASR load (`:294-318`):
  - If the model is not downloaded, `startDownload` and await it.
  - Still not downloaded → `status = .error(msg)` when the state is `.failed(msg)`, else `.idle`.
  - Otherwise `tinyDirectory = dir`, `status = .ready`. No process is spawned at load time.
- `unload()` (`:418-427`): no-op while `.transcribing`. Otherwise cancels the load, drops all handles and sets `.idle`.
  Called right after each session's final pass (`AppModel.swift:791`), on phantom discard (`:499`), when nothing was
  captured (`:518`), after the deferred queue drains (`:597`), and before the summary LLM loads (`:820`). Each of these
  is skipped while a recording is active.
- Abort (`:382-390`): `abortRequested` is a non-isolated Bool.
  - `requestAbort()` is called when a call starts during deferred processing (`AppModel.swift:224`) and on quit (`:1067`).
  - `clearAbort()` runs before each final pass (`:716`).
  - Only `interruptible` calls honour it (the final per-channel passes). Live calls never do.
- In-flight counter (`:397-416`): a static `inFlightJobs` behind `NSLock`. `beginNativeWork/endNativeWork` wrap every
  WhisperKit/sherpa/TinyASR job and the ONNX session build. Quit waits until `hasInFlightWork == false`
  (`AppModel.awaitQuitDrain`, up to 80 polls). Otherwise `exit()` tears down C++ statics during `Ort::Session::Run`,
  which causes a SIGABRT. **The Rust port must keep an equivalent quit barrier** (or join worker threads before exit).

### 3.1 Public transcription entry points
`transcribeSamples(samples, meetingId, language, strict=false, interruptible=false)` (`:435-473`) does not change
`status`. Empty input returns `[]`. Dispatch:

1. **TinyASR**: `transcribeTiny(beam: (interruptible || strict) ? 4 : 1)`.
   - `language` comes from `currentTinyASRLanguage()`; the `language` argument is ignored.
   - Result is `collapseRepeats`.
   - Errors: `CancellationError` → `[]`. Any other error sets `status = .error("TinyASR: " + msg)` (only if the same dir
     is still loaded) and returns `[]`.
   - abort = `interruptible ? abortRequested : false`.
2. **GigaAM**: `transcribeGiga` (§5), aborting between chunks when interruptible.
3. **WhisperKit**: `kit.transcribe(audioArray:decodeOptions:callback:)`.
   - `decodeOptions(language, strict)` builds the options.
   - When interruptible, the callback returns `false` once `abortRequested` is set (early stop of the current window
     only; see §4.6), else `nil`.
   - Results: `results.flatMap(\.segments)` → `cleanText` → drop segments where `!hasSpeech || isHallucination` →
     `TranscriptSegment(start: Double(s.start), end: Double(s.end))` → `collapseRepeats`. Any error → `[]`.

`transcribe(url:meetingId:language:strict=false)` (`:723-758`) is used only for the mixed-file fallback:
- TinyASR: `loadSamples16k(url)` (detached), then `transcribeTiny(beam 4, non-interruptible)`.
- GigaAM: `loadSamples16k` on the **main actor** (a blocking read), then `transcribeGiga`.
- Whisper:
  1. Set `status = .transcribing`.
  2. `kit.transcribe(audioPath:decodeOptions:)` (WhisperKit's own loader resamples via `AudioProcessor.loadAudioAsFloatArray`).
  3. Apply the same filters.
  4. Set `status = .ready`, or `.error(msg)` and return `[]`.

`loadSamples16k(url)` (`:524-546`):
- Reads with `AVAudioFile(forReading:)` in 48,000-frame blocks.
- Converts each block with one shared `AVAudioConverter(from: file.processingFormat, to: Float32 16 kHz mono non-interleaved)`,
  feeding one buffer per `convert` call (`.haveData`, then `.noDataNow`).
- The output capacity is `frames*16000/sr + 32`. It stops at the first error.
- The port needs an equivalent resampler. Exact parity with AVAudioConverter's SRC is not achievable; document the
  difference.

---

## 4. WhisperKit pipeline (to re-implement over the same CoreML files)

### 4.1 Effective `DecodingOptions` (`TranscriptionService.swift:508-520`; defaults `WK:Core/Configurations.swift:158-222`)
Start from `DecodingOptions()`, then set `skipSpecialTokens = true`, and `language = lang` if it is non-nil.

| option | production value (strict=false) | strict=true (unused) |
|---|---|---|
| task | transcribe | same |
| language | `en`/`ru`/`zh` (app language) | same |
| temperature | 0.0 | same |
| temperatureIncrementOnFallback | 0.2 | same |
| temperatureFallbackCount | **5** → temps [0,0.2,0.4,0.6,0.8,1.0] | **2** → [0,0.2,0.4] |
| sampleLength | 224 (`maxTokenContext = 448/2`) | same |
| topK | 5 (used only when temp > 0) | same |
| usePrefillPrompt | true | same |
| usePrefillCache | true | same |
| detectLanguage | `!usePrefillPrompt` = false | same |
| skipSpecialTokens | true | same |
| withoutTimestamps | false (timestamps on) | same |
| wordTimestamps | false | same |
| maxInitialTimestamp | nil | same |
| maxWindowSeek | nil | same |
| clipTimestamps | [] → one seek clip `[0, count)` | same |
| windowClipTime | 1.0 s | same |
| promptTokens / prefixTokens | nil (no previous-text conditioning; the KV cache is reset each window) | same |
| suppressBlank | false | same |
| supressTokens | [] | same |
| compressionRatioThreshold | 2.4 | same |
| logProbThreshold | −1.0 | same |
| firstTokenLogProbThreshold | −1.5 | same |
| noSpeechThreshold | 0.6 (**inert**: `noSpeechProb` is hard-coded to 0, `WK:Core/TextDecoder.swift:≈993`) | same |
| concurrentWorkerCount | 16 (macOS) | same |
| chunkingStrategy | **nil** | `.vad` |

`verbose` is forced to `logLevel != .none` inside TranscribeTask.

### 4.2 Top level (`WK:Core/WhisperKit.swift:893-950`)
- `windowSamples` = the MelSpectrogram model's `audio` input length = **480,000** (30 s at 16 kHz).
- When `chunkingStrategy == nil` (production), or the audio is ≤ 480,000 samples, it runs a single `TranscribeTask.run`
  over the whole array, which yields one `TranscriptionResult`.
- When `.vad` and the audio is longer than 480,000 (strict, unused):
  - `VADAudioChunker(EnergyVAD(frameLength 0.1 s, overlap 0, energyThreshold 0.02))` splits at the middle of the
    longest silence within each ≤ 30 s span.
  - Chunks are transcribed concurrently (16 workers) with `clipTimestamps = []`.
  - Segment times are offset by `seekOffsetIndex/16000`.

### 4.3 TranscribeTask.run (`WK:Core/TranscribeTask.swift:60-330`)
1. Decoder inputs: the initial prompt is `[SOT]`. Prefill (`TextDecoder.swift:300-385`):
   - Multilingual: `prompt = [SOT, <|lang|>, <|transcribe|>, <|0.00|>]`. `<|lang|>` falls back to `<|en|>` if the token
     is unknown.
   - English-only models omit the lang and task tokens.
   - If `TextDecoderContextPrefill.mlmodelc` exists (turbo only) and there are no promptTokens, it runs the prefill
     model with `task=[0]` (transcribe) and `language=[langTokenId]`. It copies `key_cache_prefill`/`value_cache_prefill`
     into the KV cache at index 0, and sets `cacheLength = prefill length`.
   - It sets `kvCacheUpdateMask`/`decoderKeyPaddingMask` = 0 for the first `prefilledCacheSize + 1` positions and
     `updateMask[prefilledCacheSize] = 1`.
2. `seek = 0`. While `seek < count − 16000` (windowClipTime 1 s):
   - The **trailing < 1 s of audio is never decoded**, and input of ≤ 1 s yields **no segments**.
   - `segmentSize = min(480000, count − seek)`.
   - Clip `[seek, seek+segmentSize)`, zero-padded to 480,000 (`padOrTrim`).
   - MelSpectrogram (`audio` → `melspectrogram_features`), then AudioEncoder (→ `encoder_output_embeds`,
     1×D×1×1500 fp16).
   - `decodeWithFallback` (§4.4).
   - `findSeekPointAndSegments` (§4.5) → `seek = max(seek, newSeek)`.
   - Append the segments, then reset the decoder inputs to the prefilled cache size.
3. Result: `text` = decode of all non-special tokens, trimmed. Ember ignores this; it uses `segments` only.

### 4.4 Decode loop and fallback (`TextDecoder.swift:730-1045`, `TranscribeTask.swift:285-320`, `Models.swift:410-444`)
For each temperature `t` in turn:
- Greedy sampler:
  - `t == 0` → argmax.
  - `t > 0` → softmax(logits/t), top-k = 5, sample proportionally (**random**; the port's fallback outputs therefore
    cannot be bit-identical).
  - logprob = log(softmax(logits/t)[token]).
- Token loop:
  - `tokenIndex` runs from `prefilledIndex` up to `min(224, 223)`.
  - Prompt tokens are forced. The exception: at the last prompt position, if both the prompt token and the predicted
    token are timestamps, the prediction is kept.
  - Model inputs: `input_ids`, `cache_length`, `key_cache`, `value_cache`, `kv_cache_update_mask`,
    `encoder_output_embeds`, `decoder_key_padding_mask`.
  - Model outputs: `logits`, `key_cache_updates`, `value_cache_updates`, (`alignment_heads_weights`).
  - The KV slice is written at `tokenIndex`; then `paddingMask[tokenIndex+1] = 0`, `updateMask[tokenIndex] = 0`,
    `updateMask[tokenIndex+1] = 1`.
- Logits filters: **only `TimestampRulesFilter`** (`Text/LogitsFilter.swift`), because suppressBlank is off and
  suppressTokens is empty.
  - `sampleBegin` = max(index of `<|transcribe|>`/`<|translate|>` among the first 3 tokens + 1, initialPromptIndex).
    For multilingual models without a task token, the filter does nothing.
  - Always set `<|notimestamps|>` = −inf.
  - Over the sampled tokens: if the last token was a timestamp, then
    - if the penultimate token was also a timestamp (or fewer than 2 sampled tokens), suppress all timestamps;
    - else suppress all text tokens `< EOT`.
  - Timestamps must not decrease: suppress `[timeBegin, lastTs)` if the last token is a lone timestamp, else
    `[timeBegin, lastTs+1)`.
  - If logsumexp(logprobs over timestamps) > max(text logprobs), suppress all non-timestamp tokens.
- Stop conditions:
  - The sampled token is EOT.
  - `currentTokens.count ≥ 223`.
  - **First-token logprob < −1.5** (checked on the first sampled token).
  - The callback asked to stop (§4.6).
  - The stopping token is not appended. `finalize` appends EOT (logprob 0) if it is missing.
- Result: tokens from SOT through EOT; `avgLogProb` = mean of their logprobs (forced prompt tokens contribute 0).
- **compressionRatio** = `len(bytes) / len(zlib(bytes))`:
  - The input is the **word tokens** (ids < specialTokenBegin), each serialized as **Int32 little-endian** (4 bytes),
    *not* the text.
  - It is compressed with `NSData.compressed(using: .zlib)`, which is raw DEFLATE (RFC 1951) from Apple's
    libcompression, `COMPRESSION_ZLIB` (level 5 [INFERENCE]).
  - Port: call `compression_encode_buffer(..., COMPRESSION_ZLIB)` through FFI for identical ratios. flate2 levels may
    differ at the margin.
  - A compression error gives +inf.
- Fallback decision. Order matters:
  1. First-token logprob too low → fallback.
  2. Otherwise, if `noSpeechProb (0) > 0.6` → "silence", no fallback (never happens).
  3. Otherwise, if compressionRatio > 2.4 → fallback.
  4. Otherwise, if avgLogProb < −1.0 → fallback.
  5. Otherwise accept.

  On fallback the decoder inputs are reset and the next temperature is tried. After the last temperature, the **last
  result is used even if it failed**.

### 4.5 Segmenting (`Text/SegmentSeeker.swift`, `findSeekPointAndSegments`)
- No-speech skip: `noSpeechProb (0) > 0.6` is never true, so nothing is skipped.
- `isTs[i]` = `token ≥ timeTokenBegin` (50364 for v3-family vocabularies; read it from the tokenizer).
- `sliceIndexes` = every i where `isTs[i-1] && isTs[i]`.
- Over the last 3 flags:
  - `singleTimestampEnding` = [F,T,F] → also append (last ts index + 1).
  - `noTimestampEnding` = [F,F,F] → also append `tokens.count`.
- If there are slices: each slice `[lastStart, end)` becomes one segment.
  - `start = seek/16000 + (firstTs − timeBegin) * 0.02`, `end = seek/16000 + (lastTs − timeBegin) * 0.02`.
  - `text` = tokenizer.decode(word tokens only) (skipSpecialTokens).
  - `seek` advances by `(tokens[lastStart − (single?1:0)] − timeBegin) * 0.02 * 16000` samples, or by `segmentSize`
    when `noTimestampEnding`.
- With no consecutive-timestamp pairs: one segment `[seek/16000, seek/16000 + dur]`.
  - `dur` = (last token `> timeBegin` − timeBegin) × 0.02 if one exists, else segmentSize/16000.
  - `seek += segmentSize`.
- Text decoding uses `tokenizer.json` (HF BPE byte-level). Port with the `tokenizers` crate. Segment text usually has a
  leading space; Ember trims it in `cleanText`.

### 4.6 Callback and abort
Ember's callback returns `false` when `abortRequested`. WhisperKit runs callbacks on a detached low-priority task and sets
an early-stop flag for the **current window only**. The flag is checked once per token, after the callback task was
spawned, so the stop is asynchronous. The window loop then **continues with the next window**: abort does not end the
whole transcribe. Every following window starts its callback chain again, and each stops early within a few tokens.
In practice the remaining windows yield tiny or empty outputs. Port: stop the window loop entirely when aborted. The
result is discarded anyway (`requeueIfInterrupted`, `AppModel.swift:723`).

### 4.7 Post-filters (Ember side)
Applied in order to each WhisperKit segment: `cleanText` → `hasSpeech` → `!isHallucination`, then `collapseRepeats` on
the list (§7).

---

## 5. GigaAM v3 via sherpa-onnx 1.13.16

### 5.1 Model
- `nemo_transducer` RNN-T with int8 encoder.
- `tokens.txt` has 34 entries:
  - id 0 = `" "` (space; the file line is `  0`, i.e. the token is a space)
  - ids 1–32 = `а б в г д е ж з и й к л м н о п р с т у ф х ц ч ш щ ъ ы ь э ю я`
  - id 33 = `<blk>`
- Output is **lowercase, no punctuation, no `ё`**, and Russian only (`model.gigaam.desc`).

### 5.2 Recognizer config (`TranscriptionService.swift:341-354`, defaults from `Vendor/SherpaOnnxAPI.swift:142-666`)
```
SherpaOnnxOfflineRecognizerConfig {
  feat_config: { sample_rate: 16000, feature_dim: 64 },
  model_config: {
    transducer: { encoder: <dir>/encoder.int8.onnx, decoder: <dir>/decoder.onnx, joiner: <dir>/joiner.onnx },
    tokens: <dir>/tokens.txt, num_threads: 4, provider: "cpu", debug: 0,
    model_type: "nemo_transducer", modeling_unit: "cjkchar", bpe_vocab: "" (all other model blocks empty)
  },
  lm_config: default (none), decoding_method: "greedy_search", max_active_paths: 4,
  hotwords_file: "", hotwords_score: 1.5, rule_fsts: "", rule_fars: "", blank_penalty: 0.0, hr: default
}
```
- C API: `SherpaOnnxCreateOfflineRecognizer`.
- Per decode: `SherpaOnnxCreateOfflineStream` → `SherpaOnnxAcceptWaveformOffline(stream, 16000, samples, n)` →
  `SherpaOnnxDecodeOfflineStream` → `SherpaOnnxGetOfflineStreamResult` (`text`, `tokens_arr`, `timestamps`) → destroy
  the result and the stream.
- Access goes through `GigaBox` with an `NSLock` (`:11-31`): the mic and system final passes run concurrently, but
  their decodes are serialized.
- Port: link sherpa-onnx 1.13.16's C API (static, onnxruntime CPU) or use a Rust binding pinned to the same version.

### 5.3 Chunking (`gigaChunks`, `:622-654`)
SR = 16000, `maxLen = 28 s = 448,000` samples, target = 25 s.
- `count ≤ maxLen`: return `[]` if empty, else one chunk `(0, all)`.
- Otherwise, `from = 0`, and while `count − from > maxLen`:
  - `lo = from + 22 s` (352,000 samples).
  - `hi = min(from + 28 s, count − 16000)`.
  - `cut = quietestCut(lo, hi)`. Chunk `[from, cut)`, then `from = cut`.
  - The last chunk is `[from, count)`.
- `quietestCut`: window 4800 (0.3 s), step 800.
  - For `i = lo`, stepping by 800, while `i + 4800 ≤ hi`: `e = Σ|x|` over the window. The first strict minimum wins
    (`<`); initial best = `lo`.
  - Returns `best + 2400`.
  - If no window fits, it returns `lo + 2400`.

### 5.4 Decode and utterance split (`transcribeGiga` `:553-585`, `gigaUtterances` `:592-618`)
For each chunk, on a detached `.userInitiated` task inside `beginNativeWork`:
- Break early if `shouldAbort()`.
- `base = offset/16000`, `chunkEnd = (offset+n)/16000`.
- `pieces = gigaUtterances(tokens, timestamps, pause 0.9)`. Timestamps are per-token **start** times in seconds,
  relative to the chunk.
- If `pieces` is empty (no tokens, or a count mismatch): one segment `cleanText(result.text)` covering `[base, chunkEnd]`,
  if it passes the filters.
- Otherwise each piece becomes `[base+start, min(base+end, chunkEnd)]` after `cleanText` and the filters.

`gigaUtterances`:
- `start = last = ts[0]`, `cur = ""`.
- For each token: if `cur` is non-empty and `ts − last ≥ 0.9`, flush and set `start = ts`. Then `cur += token`,
  `last = ts`.
- Flush at the end.
- flush: `text = cur.replace("▁"," ").trim(ws+nl)`. If non-empty, emit `(text, start, last + 0.3)`.
- Expected values (tests `Tests/TranscriptionLogicTests.swift:218-246`):
  - `["▁при","вет","▁мир","▁как","▁дела"]` with ts `[0,.2,.5,2,2.3]` → `("привет мир",0,0.8)`, `("как дела",2,2.6)`.
  - A count mismatch → `[]`.

The final list is `collapseRepeats(segs)`.

---

## 6. TinyASR (external CLI, `TinyASR.swift`, `TinyASRLiveStream.swift`)

### 6.1 Assets and install (`TinyASR.swift:19-96`)
- `upstream` = `https://raw.githubusercontent.com/dkaraush/tinyasr/5ee3fa3c24119d34ef9789da3b27111e1c1d40c8/models`
- `release` = `https://github.com/kslive/ember/releases/download/v1.7.1`

| name | URL | download sha256 | installed bytes | installed sha256 | unpack | exec |
|---|---|---|---|---|---|---|
| `ember-tinyasr-macos-arm64` | `<release>/ember-tinyasr-macos-arm64` | `0f5513a9956ffb990626f98aec442d690c1a0f965a8a6fa8c874ca831bf5ca4b` | 1,957,440 | – | no | yes (0755) |
| `en-ru-uk.tzf` | `<upstream>/en-ru-uk.tzf.gz` | `5215d4e6c90b9c119f1267862d83833ba5b6ea9c28c5df4ebefe4265e26f2f53` | 38,257,705 | `78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69` | gzip | no |
| `silero_vad.onnx` | `<upstream>/silero_vad.onnx.gz` | `4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13` | 2,204,103 | `f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31` | gzip | no |

- `installed(dir)`: every asset is a regular file of size > 0 that equals `installedBytes`, and the exec asset passes
  `isExecutableFile`.
- `hasCachedWeights(dir)`: the two unpack assets match their sizes.
- `downloadTinyFiles` (`TranscriptionService.swift:190-220`):
  1. Create the stage dir `<models/tinyasr>/.partial-<UUID>` (removed at the end in every case).
  2. For each asset in order:
     - `reuseVerified`: if the old installed file matches its size **and** `installedSHA256`, copy it into the stage.
       This applies to the weights only; the binary has no installedSHA, so it is always downloaded.
     - Otherwise `URLSession.download`. A non-2xx response throws `badServerResponse`.
     - `prepare`: sha256 of the downloaded file must equal `sha256`, else `URLError(.cannotDecodeContentData)`.
       Unpack assets are written via `/usr/bin/gzip -dc -- <tmp>` (non-zero exit throws). Others are copied, then
       chmod 0755 if exec.
     - Update progress.
  3. Remove the old dir and move the stage into place (atomic swap).
- Port: replicate this with `sha2` + `flate2` gunzip (byte output is identical to gzip's).

### 6.2 CLI contract (verified with `--help` on a scratch copy)
```
Usage: ember-tinyasr --model MODEL.tzf --vad VAD.onnx (--input AUDIO.wav | --stream)
                     [--language en|ru|uk|auto] [--beam 1|4] [--start-language en|ru|uk]
```
- Model arguments (`:159-163`): `--model <dir>/en-ru-uk.tzf --vad <dir>/silero_vad.onnx --language <en|ru|uk|auto> --beam N`.
  `language` = `currentTinyASRLanguage()` filtered to {en,ru,uk}, else `auto`.
- The binary depends only on Security, CoreFoundation and libSystem. The Rust port keeps spawning **the same binary**,
  which gives identical outputs for free.

### 6.3 File mode (final pass; `:165-222`)
1. Create a temp dir `$TMPDIR/ember-tinyasr-<UUID>` with mode 0700 (always removed).
2. Write `audio.wav`: 16 kHz mono **PCM16 LE**, written from Float32 via `AVAudioFile` in 16,000-frame blocks. Port:
   write a canonical WAV with the same conversion as AVAudioFile (float → int16; the rounding/clipping is
   [INFERENCE] — compare bytes). The stop flag is checked between blocks.
3. Run `<dir>/ember-tinyasr-macos-arm64 <model args> --input <wav>`. stdout → `words.jsonl` (file), stderr → /dev/null.
4. Poll every 20 ms until the process exits or `stopped()` (task cancellation or abort). When stopped: `terminate()`
   (SIGTERM), wait, and return `[]`.
5. A non-zero exit throws `NSError(domain "TinyASR", code: status, desc "TinyASR exited with code N")`.
6. Parse (`segments(from:)`):
   - Split on `\n`; **empty lines are dropped**.
   - Each line is a JSON array of `{text, start, end, join?}`.
   - An invalid line throws, and the whole pass fails.
   - Each non-empty array → `segment(words, duration = samples/16000)`.

`segment(words, duration, provisional=false)` (`:112-122`):
- `start = clamp(first.start, 0, duration)`.
- `end = min(max(last.end, start), duration)`.
- `text` = first.text plus, for each later word, `(join==true ? "" : " ") + word.text`, trimmed.
- Drop the segment if `text` is empty, or if it is not provisional and `end ≤ start`.
- Test: `[{"Привет",-0.1,0.1},{",",join},{"мир!",0.2,0.5}]`, `[]`, `[{"Далі.",1.0,2.1}]` with duration 2 →
  `["Привет, мир!" 0–0.5, "Далі." 1–2]`.

Beam: final channel passes use **4** (interruptible). The mixed-file fallback uses 4. Live in non-stream mode would use 1,
but TinyASR live uses stream mode.

### 6.4 Stream mode (live; `TinyASRLiveStream.swift`)
- Spawn args: model args with `beam 1` + `--stream --start-language <app lang ∈ {en,ru,uk} else "en">`
  (`TinyASR.swift:148-153`).
- Pipes: stdin and stdout; stderr → null. stdin gets `F_SETNOSIGPIPE`. The parent closes its copies of the child ends.
- A serial queue `com.kslff.ember.tinyasr.live` (`.userInitiated`) handles all exchanges.
- `push(samples)`:
  - Empty → `[]`. More than `maxSamplesPerPush = 5120` → throws.
  - Write a frame, then read **exactly one reply line**.
  - Frame (`pcmFrame` `:68-78`): `u32 LE count` + count × `i16 LE`, where each sample = `round(clamp(x,−1,1)*32767)`
    and non-finite → 0.
  - Test: `[0,1,−2,NaN]` → bytes `04 00 00 00 | 00 00 | FF 7F | 01 80 | 00 00`.
- `readReply`:
  - Deadline 8 s; `poll(fd, POLLIN, 150 ms)` loop with single `read()` calls of up to 8192 bytes into `pending`.
  - Returns the bytes up to the first `\n`; the rest stays in `pending`.
  - Errors: if `pending` exceeds 1 MiB → corrupt; deadline passed → `ETIMEDOUT`; EOF → `EPIPE` (or `CancellationError`
    if stopped). EINTR → retry.
- Reply = JSON array of events `{type, words?, open?, tail?}` (`liveUpdates` `:132-146`), with `duration` =
  total samples fed / 16000:
  - `commit` → `segment(words)` (non-provisional) → `committed=[seg]`. A nil segment drops the event.
  - `partial` → `segment(open + tail, provisional=true)` → `partial=seg` (nil = clear the provisional line).
  - Any other type is ignored.
- `stop()`: only the first call has an effect, and it terminates the process if it is running. Called on deinit, on
  cancel and at the end of the loop.

---

## 7. Text filters (`TranscriptionService.swift:656-717`)
- **`cleanText(s)`**: regex-remove `<\|[^>]*\|>`, then trim whitespace and newlines.
  - `"<|startoftranscript|>Привет<|0.00|>"` → `"Привет"`.
- **`hasSpeech(t)`**: at least one scalar in `CharacterSet.alphanumerics`, i.e. Unicode categories L*, M*, N*.
  - `"-"`, `"—"`, `"..."` and `""` → false; `"- Выложи"` → true.
- **`isHallucination(t)`**: `n = lowercased(t)`, trimmed of the characters ` []()【】.,!?…—-*"'«»\n\t`.
  - For each marker `m` in [`музыка, music, аплодисменты, applause, субтитры, субтитров, редактор субтитров, корректор,
    продолжение следует, спасибо за просмотр, спасибо за внимание, подписывайтесь, thanks for watching, subscribe`]:
    true if `n == m`, or if `n.hasPrefix(m) && n.count ≤ m.count + 18`. Counts are in **grapheme clusters**.
  - Also true if `n` contains any of [`dimatorzok, торзок, amara.org, субтитры создавал, субтитры сделал`].
  - Expected results:

    | input | result |
    |---|---|
    | `"музыка слышна"` | true |
    | `"музыка для релаксации и хорошего настроения вечером"` | false |
    | `"мне нравится эта музыка в проекте"` | false |
  - Not applied to TinyASR output (only `collapseRepeats` is).
- **`collapseRepeats(segs)`**:
  - `norm` = `lowercased(text)`, trimmed of `CharacterSet.punctuationCharacters` (Unicode P*) and whitespace/newlines
    (trim only, not interior).
  - If the previous **kept** segment's norm equals this one, set `out.last.end = max(out.last.end, seg.end)` and drop
    the segment.
  - Tests:
    - 12× `"и"` collapse into one segment covering 0–11.5.
    - `"И."`, `"и"`, `" и "` collapse into one.
    - The alternating sequence `и, да, и` is kept as is.
- Rust note: use full Unicode lowercase (Swift `lowercased()` is locale-independent) and `unicode-segmentation` for
  `.count`.

---

## 8. Pipeline orchestration (AppModel)

### 8.1 Shared timeline ([mic]/[mac] sync)
- `RecordingEngine` keeps two 16 kHz mono Float accumulators (`liveAccumulator` for the mic, `systemAccumulator`).
  Before appending, each pads with zeros up to the absolute capture offset (`padSilence(&acc, toOffset:)`,
  `Modules/Services/Audio/Sources/RecordingEngine.swift:285-286,329-330`; details in the audio spec).
- **Index i in either accumulator = time i/16000 s since recording start.** All segment times are on this clock: they
  are offset by `confirmedSamples+lead` (live Whisper), by `lead` (final Whisper/GigaAM), or used natively (TinyASR,
  which is fed from index 0, silence included).
- Accessors: `liveMicCount/liveSystemCount`, `liveMicSlice(from:)/liveSystemSlice(from:)` (copy under lock; an
  out-of-range index → `[]`), and `liveSamples()/systemSamples()` (full copies at stop).

### 8.2 Silence gate helpers (`Modules/Core/Core/Sources/Audio/AudioLevel.swift`)
- `silencePeak = 0.02` (`AppModel.swift:262`). `peak` = max |x|.
- `leadingSilence(x, thr, leadIn=1600)`: `i` = first index with |x| > thr (or count), then `max(0, i − 1600)` (keeps
  0.1 s of lead-in).

### 8.3 Live — Whisper and GigaAM (growing window; `AppModel.swift:239-298, 404-445`)
- `startLiveLoop` → `ensureLoaded(selected)`. If the engine is TinyASR → §8.4.
- Per-channel `LiveState {confirmed:[Seg], confirmedSamples:Int, live:[Seg], lastTotal:Int, settled:Bool}`.
- Loop: `sleep(sleepNs)`, initially 1.8 s. It skips ticks unless `engine.status == .recording && transcription.isReady`.
  It runs `advanceLive(mic)` and then `advanceLive(system)` **sequentially**, then
  `liveSegments = TranscriptMerge.merge(mic.live, system.live)`, then `updateLiveOverlay()`.
  The next sleep = `clamp(cycleSeconds, 1.8, 4.0)`.

`advanceLive(state, total)`:
1. If `total − confirmedSamples ≤ 16000` (less than 1 s pending), return unchanged.
2. `deltaLoud = total > lastTotal && peak(slice(from: max(confirmedSamples, lastTotal))) > 0.02`.
3. If `!deltaLoud && settled`: `lastTotal = total`, return (no decode).
4. `rawTail = slice(from: confirmedSamples)`. If `peak(rawTail) ≤ 0.02`: `lastTotal = total`, `settled = true`, return.
5. `lead = leadingSilence(rawTail, 0.02)`, `tail = rawTail[lead…]`, `base = (confirmedSamples + lead)/16000`.
6. `segs = transcribeSamples(tail, language: whisperLang(), strict:false, interruptible:false)`.
7. `lastTotal = total`, `settled = !deltaLoud`. If `segs` is empty, return.
8. Adjust each segment: `start/end += base`, `source = channel`, fresh UUID.
9. `LiveMerge.apply(confirmed, fresh, confirmedSamples, total)` (`Modules/Core/Core/Sources/Logic/AppLogic.swift:33-52`):
   - Empty `fresh` → no change.
   - If `fresh.count > 1`: confirm all but the last; `cs = min(total, Int(lastConfirmed.end * 16000))`.
   - `live = conf + [fresh.last]`.
10. If `total − confirmedSamples > 480,000` (the tail exceeds 30 s): force-confirm everything,
    `confirmed = live = merged.live` and `confirmedSamples = total`. Else take `merged`.

### 8.4 Live — TinyASR (streaming; `AppModel.swift:300-395`)
- A task group runs `consumeTinyASRAudio(.mic)` and `consumeTinyASRAudio(.system)` **in parallel**, each with its own
  process. A third loop calls `updateLiveOverlay()` every 1.8 s while recording.
- `consume`:
  1. `makeTinyASRLiveStream`. A nil stream reports the failure with `status`'s error or
     "The live recognizer was not loaded.".
  2. `cursor = 0`. Every **100 ms**, if recording and the id matches: `samples = slice(from: cursor)`. For each
     **3200-sample (0.2 s)** block: `updates = push(block)`, then `cursor += len`.
  3. For each update:
     - Append committed segments with `source` set.
     - `nextPartial = update.partial` with `source` set. **If the update has no commits and a partial already exists,
       the new partial reuses the old partial's `id`** (stable row for the typewriter UI).
     - `partial = nextPartial`.
  4. If the committed count or the partial changed: `rows = committed + [partial?]` goes to `output.mic` or
     `output.system`, then `liveSegments = merge(output.mic, output.system)`.
- Errors other than cancellation: `reportTinyASRLiveFailure`, once per session. It logs (private) and shows the error
  toast `toast.tinyASRLiveFailed`.

### 8.5 Stop → final pass (`AppModel.swift:480-541, 678-792, 918-939`)
`stopRecording`:
1. Cancel the live task and snapshot `liveFinal = liveSegments`.
2. `engine.stop()` → mic and system file URLs. Take the 16 kHz accumulators.
3. Phantom rule: auto-start and `discardIfPhantom` and less than 25 s → discard, `unload`, toast `toast.autoDiscarded`.
4. Upsert the meeting. If neither file exists, `unload` and return.
5. Deferred mode → `enqueueDeferred`:
   - Save `liveFinal.filter(hasSpeech)` right away.
   - Spill the accumulators to `<recordingsDir>/<id>-mic16k.caf` / `-sys16k.caf`.
   - Delete the 48k files and queue `.full(mic16k, sys16k, lang)`.
6. Otherwise, after awaiting the live task, run `process(...)`.

`process`:
1. `segs = liveFinal.filter(hasSpeech)`. Save immediately if non-empty.
2. (Queue) Bail and requeue if interrupted.
3. `ensureLoaded(model)`, `clearAbort()`, then run **concurrently**
   `transcribeChannel(mic, .mic)` and `transcribeChannel(sys, .system)`:
   - Empty → `[]`.
   - Non-TinyASR: return `[]` if `peak ≤ 0.02`, else `lead = leadingSilence(...)`.
   - TinyASR: `lead = 0` (full track, native timing).
   - `transcribeSamples(trimmed, language: lang, strict: false, interruptible: true)`, then
     `start/end += lead/16000` and `source = channel`.
4. Requeue check, then log `channels mic=…s (n segs a–b s) system=…`.
5. `rePass = TranscriptMerge.merge(micSegs, sysSegs)`.
6. Choose the final source:
   - TinyASR and `rePass` non-empty:
     - Channels with no final segments fall back to their live rows (`segs.filter{source==…}`).
     - If there are no fallbacks, `segs = rePass` ("repass").
     - Otherwise `segs = merge(micSegs + fbMic, sysSegs + fbSys)` ("repass+live").
   - Other engines: `segs = rePass` if it is non-empty **and** `Σ rePass.text.count ≥ Σ live.text.count` (grapheme
     counts), else keep live.
7. If `segs` is still empty: mix `mic`+`system` (`AudioMixer.mix` → `<recordingsDir>/<id>.m4a`, falling back to mic
   or system). Then `transcribe(url:, strict:false)` and delete the mix file.
8. If the selected model is TinyASR and `status` is `.error(msg)`, show an error toast with the raw `msg`.
9. `saveTranscript(segs)`, delete the capture files, build `speakerTranscript(segs)`, and summarize if enabled
   (summary spec).
10. `unload()` if not recording.

---

## 9. Echo dedup / channel merge (`AppLogic.swift:55-226`)
`TranscriptMerge.merge(mic, system, window=6, threshold=0.6, containment=0.85, minWords=3, bleedThreshold=0.65,
bleedMinContent=5, nestSlack=1.5)` is used for live and final alike.

1. `kept` = system sorted by start (stable sort, Swift `sorted` — use a stable sort in Rust).
   Per system segment: `ordered = tokenizeOrdered(text)`, `tokens = Set(ordered)`, `content = contentTokens(ordered)`,
   `end = max(end, start)`.
2. For each mic segment, sorted by start, with its own `ordered`/`tokens`/`content`/`end`, check against **every**
   system segment:
   - **Strict tier:** both token sets have ≥ 3 words, the gap `max(s1,s2) − min(e1,e2) ≤ 6`, and
     `jaccard ≥ 0.6 || containment ≥ 0.85` → dup.

     The Swift source is a comma condition list (`if a, b, gap, jac >= t || cont >= c {`,
     `AppLogic.swift:112-115`). The commas are AND separators, so the `||` applies only inside the last clause.
     Port as `a && b && gap && (jac >= t || cont >= c)`.
   - **Bleed tier:** `content.count ≥ 5`, `mic.start ≥ sys.start − 1.5`, `mic.end ≤ sys.end + 1.5`, and
     `LCS(content, sys.content) / content.count ≥ 0.65` → dup.
3. Non-duplicate mic segments are appended. Return all, sorted by start (stable). Mic is never compared with mic, and
   system segments are never dropped.

Helpers:
- `tokenizeOrdered(s)`: over the scalars of `lowercased(s)`:
  - An alphanumeric scalar (`CharacterSet.alphanumerics`) extends the current run. A change in CJK-ness flushes the run.
  - Any other scalar flushes.
  - flush: a CJK run of 1 char → [char]; n > 1 → overlapping bigrams `c[i]c[i+1]`. A non-CJK run → the whole word.
  - CJK = U+3040–30FF, 3400–4DBF, 4E00–9FFF, AC00–D7AF, F900–FAFF.
- `contentTokens`: drop the stoplist {уже тот как был это что все так вот там нет еще ещё the and was not you for}.
  Keep tokens with ≥ 3 graphemes, or non-empty tokens made only of CJK scalars.
- `containmentRatio(a,b) = |a∩b| / min(|a|,|b|)` (0 if the min is 0).
- `jaccard = |a∩b| / |a∪b|` (0 if either is empty).
- `lcsLength`: classic two-row DP.

---

## 10. Speaker labels and transcript text format
- UI tag (`SpeakerLabel.tag`): `mic → "[<speaker.me.short>]"`, `system → "[<speaker.them.short>]"`, `unknown → no tag`.
  Short tokens: ru `Я`/`С`, en `Me`/`S`, zh `我`/`对`. Rendered as `EmberType.mono(11)` in `EmberColor.accentText`
  (`Features/Meetings/Sources/MeetingDetailsView.swift:263-266`, `Features/Recording/Sources/RecordingView.swift:135-137`).
- AI text (`speakerTranscript`, `AppModel.swift:960-968`): one line per segment, `"<label>: <text>"`, where the label is
  `speaker.me`/`speaker.them` (ru `Я`/`Собеседник`, en `Me`/`Speaker`, zh `我`/`对方`). Unknown-source segments have no
  prefix. Lines are joined with `\n`. This text is used for the summary, regenerate, and the live overlay ingest.
- The localized `[mic]`/`[mac]` tags are the timeline tags of `TranscriptSource.tag`; see the recording UI spec for
  where they are shown.

---

## 11. Apple / native APIs used (for objc2 / FFI)
- CoreML: `MLModel(contentsOf:configuration:)` with `MLModelConfiguration.computeUnits` (`.cpuAndGPU`,
  `.cpuAndNeuralEngine`, `.cpuOnly`); `MLModel.prediction(from:options:)`; `MLMultiArray` (Float16/Float32/Int32);
  `MLDictionaryFeatureProvider`. These are used by WhisperKit; the port can call them through `objc2-core-ml`.
- libcompression: `compression_encode_buffer(COMPRESSION_ZLIB)` (via `NSData.compressed(using: .zlib)`).
- Accelerate: BNNS softmax/argmax/topK/logSumExp in the sampler and filters (plain Rust math is fine).
- AVFAudio: `AVAudioFile(forReading:)`, `AVAudioFile(forWriting:settings:commonFormat:interleaved:)`, `AVAudioConverter.convert(to:error:withInputFrom:)`, `AVAudioPCMBuffer`.
- Foundation: `Process`, `Pipe`, `FileHandle`, `fcntl(F_SETNOSIGPIPE)`, `poll`, `read` (Darwin);
  `URLSession.shared.download(from:)`; `FileManager`; CryptoKit `SHA256`; `/usr/bin/gzip`.
- sherpa-onnx C API (§5.2); `os.Logger(subsystem "com.kslff.ember", category "pipeline")`.

---

## 12. Port risks / hard parts
1. **WhisperKit re-implementation.** Over 2,000 lines of logic have to be reproduced:
   - The KV-cache masks and prefill-model wiring.
   - The timestamp rules filter.
   - The segment seeker.
   - Fallback and compression ratio. The ratio is computed over **Int32 token bytes**, with Apple zlib.
   - The 1 s window clip.
   - The tokenizer decode.

   Bit-exact output is only realistic for temperature-0 windows, because fallback temperatures sample randomly. A golden
   test harness is required: run the Swift app/WhisperKit and the Rust port on the same WAVs and diff the tokens. No
   Whisper model is installed on this Mac, so one must be downloaded into a scratch base dir.
2. **CoreML from Rust** (`objc2-core-ml`). Problems to solve: MLMultiArray fp16 strides, async prediction, ANE compile
   latency on first load, and loading `.mlmodelc` without Xcode (compiled models are shipped, so this is fine).
3. **HF Hub semantics.** `WhisperKit(config)` hits the network on every load. Decide whether the port reproduces this
   (it fails when offline) or goes local-first. This is a behaviour difference that needs a product decision.
4. **sherpa-onnx linking.** 1.13.16 static libs + onnxruntime for arm64. The quit barrier must be preserved (ORT static
   destructors).
5. **Swift-isms that change results.** The comma condition list in the merge strict tier (§9); grapheme `count`;
   `CharacterSet.alphanumerics`/`punctuationCharacters` membership (use the matching Unicode general categories);
   `lowercased()`; stable sorts.
6. **Resampling parity.** `loadSamples16k` (AVAudioConverter), and WhisperKit's file loader for the mixed fallback.
   Float→PCM16 WAV conversion in TinyASR file mode.
7. **Concurrency.**
   - mic and system final passes run concurrently, with GigaAM decodes serialized.
   - Live Whisper channels run sequentially; TinyASR live runs two processes in parallel.
   - The abort flag is read across threads (use an `AtomicBool`).
8. TinyASR binary upgrades are tied to the GitHub release URL `v1.7.1`, and the installed-size check pins the binary
   size. A new Ember release must update both.

## 13. Open questions
1. Should the Rust port keep WhisperKit's "network on every load" behaviour, or load local files when present? (§3,
   risk 3)
2. Whisper ids not in the catalog are unreachable, because `currentWhisperModelId` resets them. Is `engine(for:)`'s
   unknown→whisper fallback still needed?
3. (none for the merge: it behaves as documented in §9.)
4. Exact `detectVariant` mapping for large-v3_turbo (tokenizer repo `openai/whisper-large-v3`). Verify on a real download.
5. AVAudioFile Float32→Int16 rounding mode for the TinyASR WAV. Verify by byte-diffing a Swift-written WAV.

## 14. Behavioral test checklist
- [ ] Catalog: 5 models in 3 groups, in order, with the sizes and badges shown; an unknown stored id resolves to turbo.
- [ ] Download each engine:
  - [ ] Progress behaviour (Whisper and GigaAM poll at 0.5 s with a 0.99 cap; TinyASR advances per asset).
  - [ ] Cancel removes Whisper/GigaAM dirs but keeps an installed TinyASR.
  - [ ] Failure → `failed` state.
  - [ ] A checksum mismatch rejects the asset.
- [ ] TinyASR binary upgrade on launch reuses verified weights (the weights are not re-downloaded).
- [ ] Deleting the selected model resets the selection to turbo; deleting a loaded model sets status to idle.
- [ ] TinyASR language picker is visible only when TinyASR is selected; `interface` under zh UI → `--language auto`;
  `--start-language` falls back to `en` for zh.
- [ ] Live Whisper/GigaAM:
  - [ ] Text appears after ≥ 1 s of speech; the cadence is 1.8–4 s.
  - [ ] A silent channel is never decoded.
  - [ ] The settle pass happens once after speech stops.
  - [ ] Confirmed rows stay stable; the last row is replaced.
  - [ ] Force-confirm happens after a 30 s tail.
- [ ] Live TinyASR:
  - [ ] Partial row updates in place (same id) and turns into a committed row.
  - [ ] Both channels progress independently.
  - [ ] Killing the helper shows `toast.tinyASRLiveFailed` once.
- [ ] Echo: speaker bleed on the mic is removed live and in the final transcript (system wins). A user backchannel
  ("да") is kept. CJK bleed is handled via bigrams.
- [ ] Final pass:
  - [ ] Live text is saved immediately and then replaced by the re-pass per the length rule (Whisper/GigaAM) or always
    (TinyASR, with per-channel live fallback).
  - [ ] Timecodes align with the recording clock for both channels, including a late-starting system tap and leading
    silence.
- [ ] Mixed-file fallback when both passes are empty.
- [ ] Hallucination filter: "[музыка]", "Продолжение следует...", "Субтитры создавал DimaTorzok" never appear;
  punctuation-only rows never appear; "и и и…" collapses into one row.
- [ ] GigaAM: audio longer than 28 s splits at quiet points; utterance rows split at ≥ 0.9 s pauses; output is lowercase
  with no punctuation.
- [ ] Deferred mode:
  - [ ] An incoming call aborts the in-flight final pass, the job is requeued, and it resumes after the call with the
    language captured at enqueue.
  - [ ] Quit while a decode is running does not crash (quit barrier).
- [ ] Model unload after each final pass (memory drops); it is not unloaded while a new recording is live.
- [ ] Transcript rows show `[Я]/[С]` (ru), `[Me]/[S]` (en), `[我]/[对]` (zh); summary input uses `Я:/Собеседник:` lines.
- [ ] Phantom auto-recording under 25 s is discarded with `toast.autoDiscarded`.
