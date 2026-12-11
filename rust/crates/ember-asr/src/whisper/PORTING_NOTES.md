# ember-asr::whisper — porting notes (T13 Whisper)

Port of the WhisperKit 0.14.1 (commit 3900754c) + swift-transformers 0.1.24 code paths Ember 1.7.1 reaches.
Research: `docs/rust-port/research/whisperkit-coreml-findings.md` (constants with WhisperKit file:line).

## Files
| file | ports |
|---|---|
| `mod.rs` | `WhisperKit` handle (init → download, lazy `loadModels`, `transcribe(audioArray:)`, `transcribe(audioPath:)`, VAD chunk fan-out + `updateSeekOffsetsForResults`), result types |
| `pipeline.rs` | `loadModels`, `ModelComputeOptions`, `DecodingInputs` (+`reset`), `TranscribeTask.run` seek loop, `prefillDecoderInputs` (incl. `TextDecoderContextPrefill`), `decodeText`, `decodeWithFallback`, `TimestampRulesFilter`/`SuppressBlank`/`SuppressTokens`, `GreedyTokenSampler` (MLTensor path), `SegmentSeeker` |
| `coreml.rs` | MLModel load/predict, IOSurface-backed F16 `MLMultiArray`s, stride-aware reads/writes, `updateKVCache` |
| `tokenizer.rs` | `WhisperTokenizerWrapper` special tokens + fallback ids, `detectVariant`, `tokenizerNameForVariant`, `loadTokenizer` search order + hub fallback |
| `hub.rs`, `netmon.rs` | swift-transformers `HubApi` (`getFilenames`, `snapshot`, `HubFileDownloader`, `Downloader` resume/retry, offline mode + sha256 integrity, `NetworkMonitor` via `NWPathMonitor`) |
| `download.rs` | `WhisperKit.download(variant:downloadBase:)` + Ember progress (`min(0.99, dirSize / (sizeMB·1e6))`, 0.5 s poll) |
| `vad.rs`, `accel.rs` | `EnergyVAD`, `VADAudioChunker`; libcompression zlib compression ratio, `vDSP_rmsqv` |
| `audio.rs` | `AudioProcessor.loadAudioAsFloatArray` over AVFAudio (10-min chunks, per-chunk `AVAudioConverter`, peak-preserving channel sum) |
| `parity_tests.rs` | token-level parity vs recorded WhisperKit outputs |

## Quirks kept on purpose (do not fix)
- **Network on every init**: `WhisperKit::new` always runs `download` → HF `getFilenames` + per-file HEAD (`snapshot`). Offline → `modelsUnavailable("Model not found. …\nError: …")`. On an expensive/constrained network (`NWPathMonitor`), snapshot takes the offline branch and sha256-verifies every LFS file. Metadata files under `<repo>/.cache/huggingface/download/` are rewritten as in Swift.
- **Lazy load**: CoreML models + tokenizer load on the first transcription (first call pays the ANE compile).
- **nil language ⇒ `<|en|>`** (Russian speech is translated); no detection (`detectLanguage` default false).
- **Last second never transcribed**: `while seek < count − windowClipTime·16000`; audio ≤ 1 s yields no result segments.
- **`noSpeechProb ≡ 0`**: the silence check never fires; thresholds 2.4 / −1.0 / −1.5 are active in both modes.
- **Single-timestamp window** (`<|0.00|> text <|t|> EOT`): one segment and `seek += segmentSize` (rest of window dropped).
- `avgLogProb` includes the prompt zeros and the finalize EOT (logprob 0); compression ratio is over Int32-LE token ids.
- Temperatures computed in Float16; the last fallback result is kept even if it also failed.
- Failed VAD chunks are silently dropped from the results.
- Progress for turbo reaches 0.99 at ≈ half the real download (catalog sizeMB 1600 vs 3.2 GB on HF).

## Deviations (unavoidable / documented)
- **Callback / early stop**: Swift runs the progress callback on a detached low-priority task and the early-stop flag is set asynchronously, so a window stops "a few tokens" after abort. Here the callback runs inline after each non-prefill token and a `Some(false)` stops right after that token (deterministic). Abort still only ends the current window; later windows start again (as in Swift).
- **`kvCacheUpdateMask[-1]` write** in `DecodingInputs.reset` (Swift out-of-range subscript into linear storage) is skipped.
- **kv_cache_update_mask dtype**: Swift allocates it as Int32 and lets CoreML convert to the declared F16; we allocate F16 directly (same values).
- **Sampling at T>0** uses `rand` (Swift: unseeded `Float.random`) — both are non-deterministic; parity is defined on the T=0 path only. Both Swift sampler paths are ported and chosen by OS version like `#available(macOS 15)`: MLTensor (15+, `cum >= rnd`) and BNNS (14.x: Float16-scaled logits, `rnd < cum`, argmax on raw logits). The BNNS softmax summation order is emulated in f32, so logprobs may differ by an ulp on 14.x (unverified: no macOS 14 machine).
- **Tokenizer**: HF `tokenizers` decode + swift-transformers `cleanUp(text:)` (10 replacements in Swift order, gated by `clean_up_tokenization_spaces`, default true); token lookups fall back to `unk_token` (`<|endoftext|>`) before the wrapper constants, so `whitespaceToken` = 50257 and unknown languages prompt with 50257 as in Swift.
- **Timestamp-mass rule** emulates BNNS Float16 logSoftmax/logSumExp by rounding intermediates to f16 (matched on every recorded case).
- **Downloads**: bytes are appended to `*.incomplete` per received chunk (Swift buffers 10 MiB before each write). Errors before the first byte fail at once (Swift: `session.bytes(for:)` throws outside its retry loop); mid-stream transport errors retry after 1 s with a budget of 5 that resets after every 10 MiB, like Swift — but each retry recomputes `Range` from the bytes on disk (Swift resends its stale `Range`, which can corrupt the file). Downloads of the same file are serialized per process (Swift's two downloaders write identical bytes at the same offsets; append-mode would duplicate them); an `.incomplete` larger than the remote size is restarted. Cancellation (`WhisperKit::new_cancellable`) aborts listing, HEAD requests and transfers like Swift task cancellation. Swift `"\(error)"` texts inside "Model not found…" are approximated (`HubError::swift_description`).
- **Progress `windowId`**: computed at callback time as `windows − fallbacks` (signed, as Swift's `Int`); `totalDecodingFallbacks` is assigned the attempt index like Swift; VAD chunks override it with `audioIndex + batchIndex · batchCount`.
- `TranscriptionSegment.tokenLogProbs` is flattened to one logprob per token; word timestamps, prompt/prefix tokens, translate task, clip timestamps, `maxInitialTimestamp`, background URLSession are not ported (unreachable from Ember).
- Concurrent VAD chunks share the `MLModel`s across threads (as WhisperKit does); decoder state is per task.

## Verification (lab harness; API in `src/whisper/API.md`)
- `ember-rs-lab/Whisper/harness` compiles this module standalone; `cargo test --release --lib -- --test-threads=1 --nocapture`.
- Fixtures: `ember-rs-lab/Whisper/{base,audio,parity-out}` (models are APFS clones of the spike's copies; never the user's dirs).
