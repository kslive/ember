# ember-asr — porting notes (Transcription part)

## Ember 2.0: Whisper removed (owner decision, PLAN.md §10)

- Catalog = TinyASR (default, badge «recommended») + GigaAM; `TranscriptionCatalog::engine` → `Option`
  (no "unknown id = Whisper" fallback). `ember.whisperModel` keeps its persisted name.
- Whisper-only Swift surface removed: `decodeOptions`, `strict`, the `language` argument of
  `transcribeSamples`/`transcribe(url:)`, `TranscriptionStatus.transcribing` (only set by the Whisper
  file pass), `whisperLang()` for transcription (the app keeps the UI language for summaries only),
  the `lang` field of the deferred-queue job (it only fed Whisper).
- One-time cleanup `migration::drop_whisper` (see API.md): Whisper selection → TinyASR + immediate
  TinyASR download; `ember.tinyASRLanguage` untouched (default `interface`: the en/ru UI language;
  forcing `ru` would mistranscribe English speakers); Whisper caches
  deleted from the flavor's Application Support (`models/argmaxinc/whisperkit-coreml`,
  `models/openai/whisper-*`, empty parents). Guard key `ember.whisperRemoved`.
- Consequence: only English, Russian and Ukrainian speech can be transcribed; Chinese was removed
  from the product with it (`ember_core::chinese_removal`).

## Verification against Swift (lab: `/Users/kslff/ember-rs-lab/Transcription/`)

- `swiftref/load16k.swift` = verbatim `loadSamples16k`; Rust `load_samples_16k` gives the same sample
  count and bit pattern hash (`tests/golden/load16k.txt`, 16 kHz and 22.05 kHz inputs).
- `swiftref/writewav.swift` = verbatim `TinyASR.writeWAV`; the Rust writer produces the identical file
  (sha256 in `audio_file::tests`). TinyASR then runs the same downloaded binary with identical arguments
  → identical output by construction; outputs recorded in `tests/golden/tinyasr_{file,stream}.txt`.
- `swiftref/main.swift` = Ember's GigaAM config + `SherpaOnnxAPI.swift` + verbatim
  `gigaChunks/gigaUtterances/filters`, linked against Ember's libs. `tests/golden/gigaam.txt` is that
  Swift output; the Rust service reproduces it byte-for-byte (ru, en, 32.7 s chunked, 22.05 kHz).
- Fixtures: `say` WAVs (Milena/Samantha) in `audio/`, model copies in `appsupport/models/…`.

## sherpa-onnx linking

- Ember links willwade `sherpa-onnx-spm` 1.13.16 (`Package.resolved` rev 45fc962) whose binary
  targets are sherpa-onnx 1.13.2 + onnxruntime xcframeworks (sha256 62de3c14…, 38bc65b3…).
- k2-fsa's own `sherpa-onnx-v1.13.2-osx-arm64-static-lib` (what `sherpa-onnx-sys` downloads) gives a
  40 ms different utterance end on `long_ru.wav` (verified: Swift code + k2-fsa libs = that diff).
  So `scripts/prepare-sherpa-libs.sh` repackages Ember's exact `.a` files under the 13 library names
  `sherpa-onnx-sys =1.13.2` links (11 empty archives) and `SHERPA_ONNX_LIB_DIR` points at them.
- Only `sherpa-onnx-sys` is used (not the high-level `sherpa-onnx` crate): its `get_result` goes
  through JSON and its config defaults differ from the Swift wrapper (NULL vs `""` strings,
  `hotwords_score` 0.0). `SherpaOnnxGetOfflineStreamResult` / `DestroyOfflineRecognizerResult` are
  declared locally (present in the C library, missing from the -sys bindings) and read like Swift.

## GigaAM recognizer config — field by field (`giga::recognizer_config`)

Swift: `TranscriptionService.swift:341-353` + wrapper defaults in `Vendor/SherpaOnnxAPI.swift`.
Every string is a non-NULL C string like Swift's `toCPointer`.

| field | Swift | Rust |
|---|---|---|
| feat_config.sample_rate / feature_dim | 16000 / 64 | 16000 / 64 |
| model.transducer.encoder/decoder/joiner | `<dir>/encoder.int8.onnx`, `decoder.onnx`, `joiner.onnx` | same |
| model.paraformer/nemo_ctc/tdnn/dolphin/zipformer_ctc/wenet_ctc/omnilingual/medasr/fire_red_asr_ctc .model | "" | "" |
| model.whisper | enc "", dec "", language "", task "transcribe", tail_paddings -1, token/segment timestamps 0/0 | same |
| model.tokens | `<dir>/tokens.txt` | same |
| model.num_threads / debug | 4 / 0 | 4 / 0 |
| model.provider / model_type / modeling_unit | "cpu" / "nemo_transducer" / "cjkchar" | same |
| model.bpe_vocab / telespeech_ctc | "" / "" | same |
| model.sense_voice | model "", language "", use_itn 0 | same |
| model.moonshine | 5 × "" | same |
| model.fire_red_asr | "" / "" | same |
| model.canary | "", "", src "en", tgt "en", use_pnc 1 | same |
| model.funasr_nano | 4 × "", system "You are a helpful assistant.", user "语音转写：", max_new_tokens 512, temperature 1e-6, top_p 0.8, seed 42, language "", itn 1, hotwords "" | same |
| model.qwen3_asr | 4 × "", max_total_len 512, max_new_tokens 128, temperature 1e-6, top_p 0.8, seed 42, hotwords "" | same |
| model.cohere_transcribe | "", "", language "", use_punct 1, use_itn 1 | same |
| lm_config | model "", scale 1.0 | same |
| decoding_method / max_active_paths | "greedy_search" / 4 | same |
| hotwords_file / hotwords_score | "" / 1.5 | same |
| rule_fsts / rule_fars / blank_penalty | "" / "" / 0.0 | same |
| hr | dict_dir "", lexicon "", rule_fsts "" | same |

## Quirks kept

- `loadSamples16k` never signals end-of-stream: the converter keeps its tail (ru16.wav 9.445 s →
  148,096 samples, not 151,121) — identical in Swift.
- `gigaUtterances` replaces `▁` although the GigaAM v3 vocabulary is characters (no-op, kept).
- Download progress: GigaAM polls `dirSize / (sizeMB·1e6)` every 0.5 s capped at 0.99;
  TinyASR per asset (compressed bytes / 37 MB). `failed("incomplete")` when files are missing after a
  successful run. Cancel deletes the GigaAM dir, never the installed TinyASR dir.
- TinyASR binary upgrade on init when weights are cached (size match) — reuses sha-verified weights.
- `transcribeSamples` ignores `language` for TinyASR (reads `ember.tinyASRLanguage`) and GigaAM.
- Live calls are never interruptible; only final channel passes honor `abortRequested`.
- Hallucination filter is not applied to TinyASR output (only `collapseRepeats`).

## Deviations (unavoidable)

- Added diagnostics (not in Swift): os_log category `transcription`, default level, public metadata
  only (sample counts, peaks, beam, language, abort flag, segment counts, error messages — never
  transcript text). Source: `src/diag.rs`.

- Swift `SherpaOnnxOfflineRecognizer` `fatalError`s on a NULL recognizer; Rust takes the Swift code's
  own `else` branch (`status = .error("gigaam load failed")`) instead of crashing.
- `@Published` → listener events emitted only when the value actually changed.
- Error strings: URL/Cocoa/Decoding errors use the Foundation `localizedDescription` texts for the
  codes Swift throws (`-1011`, `-1016`, "The data couldn’t be read…"); network errors come from
  `ember_platform::http` (NSURLSession's own description). Shown only in model cards/toasts.
- `AudioLevel.peak/leadingSilence` are small local copies in `live.rs` (owner of `AudioLevel` is
  ember-audio; ember-asr must not depend on it).
- Swift `Task` cancellation → explicit `ember_asr::Cancel` tokens; `async let` → `thread::scope`.
  Loads link their `Cancel` to an HTTP `CancelToken` (GigaAM files), and
  every post-await write re-checks cancellation under the state lock (Swift's `@MainActor` made
  "check `Task.isCancelled`, then write" atomic).
- TinyASR live posts `liveSegments` while holding the shared rows lock, so mic/system merges reach the
  app in order (Swift assigned on the main actor).
- `TinyASRLiveStream::push` blocks the calling thread (Swift used a private serial queue + await).
