> Companion to `ml-stack.md` §3. Copied from the spike at `/Users/kslff/ember-rs-lab/EvalMLStack/whisper-coreml/FINDINGS.md` (relative paths like `src/whisper.rs`, `parity-swift/`, `parity-out/` refer to that lab directory). WhisperKit `file:line` citations are into WhisperKit v0.14.1 `Sources/WhisperKit/`.

# WhisperKit → Rust (objc2 + CoreML) spike — findings

Verdict: **it works, and it matches WhisperKit token for token.** A Rust binary using objc2-core-ml loads the
WhisperKit `.mlmodelc` files unchanged (openai_whisper-small and openai_whisper-large-v3_turbo) and reproduces
the WhisperKit 0.14.1 pipeline. I checked it against the real WhisperKit 0.14.1 (a Swift harness built here with
the same Ember `DecodingOptions`). Segment times, text and **token ids** are identical in 14/15 runs. The one
difference comes from WhisperKit's random temperature-fallback sampling, and WhisperKit's own output changes from
run to run there too (§4).

Machine: Apple M5 Pro, macOS 26.5 (build 25F80), Rust 1.100.1, Apple Swift 6.3.3 (Command Line Tools only).
Nothing under `~/Library/Application Support/Ember` was modified (only listed).

---------------------------------------------------------------------------------------------------------------

## 1. Crate, versions, build/run

Layout (`/Users/kslff/ember-rs-lab/EvalMLStack/whisper-coreml/`):

| path | what |
|---|---|
| `src/coreml.rs` (262 l) | MLModel load/predict, MLMultiArray alloc (plain + IOSurface), stride-aware read/write, KV-cache copy |
| `src/whisper.rs` (906 l) | 1:1 port of the WhisperKit pipeline (options, tokenizer, prefill, decode loop, filters, sampler, fallback, SegmentSeeker, seek loop, EnergyVAD + VADAudioChunker, compression ratio) |
| `src/main.rs` (176 l) | CLI + timings |
| `tokenizers/openai/whisper-small/`, `tokenizers/openai/whisper-large-v3/` | `tokenizer.json` + `tokenizer_config.json` from `https://huggingface.co/openai/<repo>/resolve/main/` |
| `parity-swift/` | Swift package that depends on `../../whisperkit-src` (v0.14.1) and runs the real WhisperKit with Ember's options (reference) |
| `parity-out/*.{swift,rust}.txt` | raw outputs of the parity runs |
| `testdata/` | `long_mix_ru_en.wav` (52.8 s: ru+3s sil+en+2s+ru+2s+en+1.5s+ru), `live_ru_1p8s.wav`, `live_ru_0p9s.wav` (cut from test_ru.wav) |

Resolved versions (`cargo tree --depth 1`): objc2 0.6.5, objc2-foundation 0.3.2, objc2-core-ml 0.3.2,
objc2-core-video 0.3.2, objc2-core-foundation 0.3.2, block2 0.6.2 (transitive), half 2.7.1, hound 3.5.1,
tokenizers 0.23.2 (onig backend), rand 0.9.5. Reference side: WhisperKit v0.14.1 (commit 3900754) + swift-transformers 0.1.15.

```toml
[package]
name = "whisper-coreml"
version = "0.1.0"
edition = "2021"
publish = false

[dependencies]
objc2 = "0.6"
objc2-foundation = { version = "0.3.2", features = ["NSArray", "NSDictionary", "NSError", "NSString", "NSURL", "NSValue", "NSObject", "NSAutoreleasePool"] }
objc2-core-ml = { version = "0.3.2", features = ["MLModel", "MLModelConfiguration", "MLMultiArray", "MLFeatureProvider", "MLDictionaryFeatureProvider", "MLFeatureValue", "MLModelDescription", "MLFeatureDescription", "MLMultiArrayConstraint", "MLFeatureType", "objc2-core-video"] }
objc2-core-video = { version = "0.3.2", features = ["CVBuffer", "CVImageBuffer", "CVReturn", "CVPixelBuffer"] }
objc2-core-foundation = { version = "0.3.2", features = ["CFDictionary", "CFString"] }
half = "2"
hound = "3.5.1"
tokenizers = { version = "0.23", default-features = false, features = ["onig"] }
rand = "0.9"

[profile.release]
debug = 1
```
(`objc2-core-ml` has no `MLComputeUnits` feature. The enum lives in the `MLModelConfiguration` feature.)

Build and run:
```sh
export PATH="$HOME/.cargo/bin:$PATH"
cd /Users/kslff/ember-rs-lab/EvalMLStack/whisper-coreml
cargo build --release                       # clean, 0 warnings
M=../models/whisperkit-coreml/openai_whisper-small
./target/release/whisper-coreml --model $M --tokenizer tokenizers/openai/whisper-small/tokenizer.json \
    --audio ../audio/test_ru.wav --language ru [--strict] [--detect] [--reload] [--describe] \
    [--plain-f16] [--mel gpu|ane|cpu|all] [--enc ...] [--dec ...]
# reference (real WhisperKit 0.14.1):
(cd parity-swift && swift build -c release)
./parity-swift/.build/release/parity <modelFolder> <tokenizerFolder> <lang|nil> <strict 0|1> <wav>...
```
`--strict` turns on Ember's final-pass options. With no flag you get Ember's live options. With no `--language`
you get what Ember sends when the language is nil. `--detect` sets WhisperKit's `detectLanguage=true`, which Ember never does.
Peak RSS was measured with `/usr/bin/time -l`.

No entitlements, no code signing and no sandbox exceptions are needed. A plain unsigned CLI binary loads `.mlmodelc`
and runs on the ANE.

---------------------------------------------------------------------------------------------------------------

## 2. Real outputs

### openai_whisper-small, test_ru.wav, `--language ru`, first run ever (cold ANE compile), `--reload --describe`
```
load#1 ms: mel=68 prefill=0 decoder=2786 encoder=23145 total=25999
load#2 (same process) ms: mel=13 prefill=0 decoder=80 encoder=263 total=357
MelSpectrogram:
  in  audio: F16 [480000]
  out melspectrogram_features: F16 [1, 80, 1, 3000]
AudioEncoder:
  in  melspectrogram_features: F16 [1, 80, 1, 3000]
  out encoder_output_embeds: F16 [1, 768, 1, 1500]
TextDecoder:
  in  cache_length: I32 [1]
  in  decoder_key_padding_mask: F16 [1, 224]
  in  encoder_output_embeds: F16 [1, 768, 1, 1500]
  in  input_ids: I32 [1]
  in  key_cache: F16 [1, 9216, 1, 224]
  in  kv_cache_update_mask: F16 [1, 224]
  in  value_cache: F16 [1, 9216, 1, 224]
  out alignment_heads_weights: F16 [1, 1500]
  out key_cache_updates: F16 [1, 9216, 1, 1]
  out logits: F16 [1, 1, 51865]
  out value_cache_updates: F16 [1, 9216, 1, 1]
tokenizer load ms: 118
logits_dim=51865 multilingual=true kv_embed_dim=9216 kv_max_seq=224

== test_ru.wav (9.45s) language=Some("ru") detect=false strict=false
detected/used language: ru
text: Добрый день, коллеги! Сегодня мы обсуждаем бюджет на третий квартал и сроки запуска нового продукта. Пожалуйста, подготовьте отчет до пятницы!
  [  0.00 -->   1.80] T=0 avgLogProb=-0.174 cr=1.21 | Добрый день, коллеги!
  [  1.80 -->   4.88] T=0 avgLogProb=-0.174 cr=1.21 | Сегодня мы обсуждаем бюджет на третий квартал и сроки
  [  4.88 -->   6.64] T=0 avgLogProb=-0.174 cr=1.21 | запуска нового продукта.
  [  6.64 -->   9.40] T=0 avgLogProb=-0.174 cr=1.21 | Пожалуйста, подготовьте отчет до пятницы!
timing: wall=2142ms RTF=0.2268 mel=1370.0ms encoder=58.8ms (1 runs) decoder_steps=60 decoder_pred_total=688ms per_token_mean=11.47ms p50=11.58ms first=19.21ms ...
process total 28625ms
       28.92 real         3.25 user         0.68 sys
           350978048  maximum resident set size
           230556632  peak memory footprint
```
Tokens of the first segment: `[50258, 50263, 50359, 50364, 3401, 13829, 4851, 13509, 11, 10706, 36446, 435, 0, 50454]`.
WhisperKit produces exactly the same ids.

### small: warm process (ANE cache already populated), three passes in one process
```
load#1 ms: mel=50 prefill=0 decoder=61 encoder=108 total=219
timing: wall=640ms RTF=0.0677 mel=21.3ms encoder=44.6ms decoder_steps=60 per_token_mean=9.08ms p50=8.94ms first=16.06ms
timing: wall=612ms RTF=0.0648 mel=6.6ms  encoder=43.6ms decoder_steps=60 per_token_mean=8.91ms p50=8.82ms first=9.97ms
timing: wall=602ms RTF=0.0637 mel=6.6ms  encoder=43.5ms decoder_steps=60 per_token_mean=8.75ms p50=8.73ms first=8.91ms
        2.39 real   195969024 maximum resident set size   233997272 peak memory footprint
```
Per-token latency was 8.7–12 ms across runs, depending on system load.

### small: other cases (all identical to WhisperKit, see §4)
```
== test_ru.wav, language=nil (Ember semantics → forced <|en|>, no detection)
text: Good afternoon, colleagues! Today we are discussing the budget for the third quarter of the launch of a new product. Please, prepare the report to Friday.
  [  0.00 -->   2.00] | Good afternoon, colleagues!
  [  2.00 -->   6.60] | Today we are discussing the budget for the third quarter of the launch of a new product.
  [  6.60 -->   9.40] | Please, prepare the report to Friday.
== test_ru.wav, --detect (WhisperKit detectLanguage=true; not reachable from Ember)
detected/used language: ru  → same 4 Russian segments as forced ru
== test_en.wav, --language en
text: Good afternoon everyone. Today we will discuss the budget for the third quarter and the launch date of the new product. Please prepare the report by Friday.
  [  0.00 -->   1.60] | Good afternoon everyone.
  [  1.60 -->   5.96] | Today we will discuss the budget for the third quarter and the launch date of the new product.
  [  5.96 -->   7.96] | Please prepare the report by Friday.
timing: wall=642ms RTF=0.0804 encoder=58.7ms decoder_steps=39 per_token_mean=12.29ms
== test_en.wav --detect → en, identical segments
== long_mix_ru_en.wav (52.8 s) --language ru --strict (VAD chunking: 3 chunks at 0 / 21.4 / 42.5 s)
  [  0.00 -->   9.40] | Добрый день, коллеги! Сегодня мы обсуждаем бюджет на третий квартал и сроки запуска нового продукта. Пожалуйста, подготовьте отчет до пятницы.
  [ 21.40 -->  32.40] | Добрый день, коллеги! Сегодня мы обсуждаем бюджет на 3 квартал и ...
  [ 42.50 -->  52.50] | Добрый день, коллеги! ...
timing: wall=1771ms RTF=0.0335 encoder=137.3ms (3 runs) decoder_steps=160 per_token_mean=9.44ms   RSS 210960384 / footprint 244827072
== long_mix_ru_en.wav --language ru (live options, no VAD → seek windows 0 s and 22.4 s)
  [  0.00 -->   9.40] ...  [ 22.40 -->  29.80] ...  [ 29.80 -->  31.80] ...  [ 43.28 -->  45.04] ...  [ 45.04 -->  49.82] ...  [ 49.82 -->  52.82] ...
timing: wall=1672ms RTF=0.0317 encoder=88.8ms (2 runs) decoder_steps=164
== live_ru_1p8s.wav --language ru (live window)
  [  0.00 -->   1.60] | Добрый день, коллеги!        wall=214ms RTF=0.1187
== live_ru_0p9s.wav --language ru
text: (empty — 0 windows; audio ≤ windowClipTime 1.0 s is never decoded)
```
With a forced `ru`, the model skips the English speech in the mixed file. WhisperKit does exactly the same.

### openai_whisper-large-v3_turbo (download complete: Mel, Encoder, Decoder, **TextDecoderContextPrefill**)
Model IO (`--describe`):
```
MelSpectrogram:  in audio F16[480000] → melspectrogram_features F16[1,128,1,3000]
AudioEncoder:    → encoder_output_embeds F16[1,1280,1,1500]
TextDecoder:     input_ids I32[1], cache_length I32[1], key_cache/value_cache F16[1,40960,1,224],
                 kv_cache_update_mask F16[1,224], decoder_key_padding_mask F16[1,224], encoder_output_embeds F16[1,1280,1,1500]
                 → logits F16[1,1,51866], key_cache_updates/value_cache_updates F16[1,40960,1,1], alignment_heads_weights F16[1,1500]
TextDecoderContextPrefill: task I32[1], language I32[1] → key_cache_prefill / value_cache_prefill F16[1,40960,1,3]
```
40960 = 32 decoder layers × 1280, so this "turbo" is the full 32-layer large-v3 decoder.
Cold run (first ever, `--reload`, RU twice):
```
load#1 ms: mel=73 prefill=88 decoder=15276 encoder=169082 total=184518
load#2 (same process) ms: mel=10 prefill=8 decoder=127 encoder=428 total=572
text: Добрый день, коллеги! Сегодня мы обсуждаем бюджет на третий квартал и сроки запуска нового продукта. Пожалуйста, подготовьте отчет до пятницы.
  [  0.00 -->   1.54] | Добрый день, коллеги!
  [  1.84 -->   4.94] | Сегодня мы обсуждаем бюджет на третий квартал и сроки
  [  4.94 -->   6.36] | запуска нового продукта.
  [  6.66 -->   9.28] | Пожалуйста, подготовьте отчет до пятницы.
timing: wall=2534ms RTF=0.2683 mel=189.6ms encoder=282.0ms decoder_steps=57 per_token_mean=35.39ms first=54.44ms
timing: wall=2456ms RTF=0.2600 mel=7.8ms   encoder=274.7ms decoder_steps=57 per_token_mean=37.38ms first=34.88ms
      190.15 real  22.59 user  3.43 sys   1886355456 maximum resident set size   519013624 peak memory footprint
```
Warm process (RU then EN):
```
load#1 ms: mel=49 prefill=10 decoder=226 encoder=716 total=1001
test_ru: wall=2433ms RTF=0.2576 encoder=282.7ms decoder_steps=57 per_token_mean=35.37ms p50=35.00ms
test_en: wall=1472ms RTF=0.1845 encoder=275.7ms decoder_steps=32 per_token_mean=35.16ms
      5.43 real   339345408 maximum resident set size   288490576 peak memory footprint
```
EN with `--language en`: `[0.00 --> 4.46] Good afternoon everyone. Today we will discuss the budget for the third quarter and the launch` / `[4.46 --> 7.98] date of the new product. Please prepare the report by Friday.`
The prefill model fills KV positions 0..2, so decoding starts at index 3 and needs 57 steps instead of small's 60.

### Timing summary (warm, ANE cache populated)

| | small | large-v3_turbo |
|---|---|---|
| first load ever (ANE compile) | 26.0 s (encoder 23.1 s) | 184.5 s (encoder 169.1 s) |
| load, new process, cache warm | 0.22–0.44 s | 0.50–1.0 s |
| load again in same process | 0.36 s | 0.57 s |
| mel (GPU) | 6–20 ms (first prediction in a process 60 ms; first ever 1.37 s for the Metal compile) | 8–30 ms |
| encoder (ANE) | 44–59 ms | 275–282 ms |
| decoder per token (ANE) | 8.7–12 ms (first token 9–24 ms) | 35 ms (first 35–54 ms) |
| RTF, 9.45 s RU clip | 0.064–0.094 | 0.25–0.26 |
| RTF, 52.8 s strict (VAD) | 0.034 | 0.136 (one fallback) |
| peak RSS / footprint | 196 MB / 234 MB (cold compile run: 351 MB) | 339 MB / 288 MB (cold compile run: 1.89 GB RSS) |

Other compute units on small (one warm process, second pass):

| config | decoder per token | encoder | first prediction |
|---|---|---|---|
| decoder on GPU | 8.6 ms | 44 ms | 4.1 s (Metal compile) |
| encoder + decoder on GPU | 6.9 ms | 49 ms | encoder 1.86 s (Metal compile) |

WhisperKit's defaults (encoder and decoder on ANE, §3.1) are kept for parity. On the M5 Pro the GPU decoder is
not slower once warm.

---------------------------------------------------------------------------------------------------------------

## 3. WhisperKit 0.14.1 algorithm notes (paths relative to `whisperkit-src/Sources/WhisperKit/`)

### 3.1 Model loading and compute units
- Ember calls `WhisperKitConfig(model: variant, downloadBase: ~/Library/Application Support/Ember)` (TranscriptionService.swift:275, ModelPaths.swift:16-18). There is no `modelFolder`, `prewarm` or `load`.
- `WhisperKit.init` (Core/WhisperKit.swift:56-93) always runs `setupModels`. With `download=true` it calls `WhisperKit.download` (WhisperKit.swift:241-297), which goes through HubApi: `getFilenames` and then `snapshot` of `*<variant>/*`. This returns `<downloadBase>/models/argmaxinc/whisperkit-coreml/<variant>`. That HubApi call is a network request on every init. [INFERENCE: whether it works offline was not tested.]
- `load = config.load ?? (config.modelFolder != nil)` (WhisperKit.swift:89) is **false for Ember**. Models load lazily on the first `transcribe`, in `runTranscribeTask` (WhisperKit.swift:991-993). Ember's first transcription therefore pays the full load, including any ANE compile. Prewarm is off (WhisperKit.swift:83).
- `loadModels` (WhisperKit.swift:355-451) loads in this order: Mel, then the optional `TextDecoderContextPrefill`, then TextDecoder, then AudioEncoder, then the tokenizer. `.mlmodelc` takes priority over `.mlpackage` (Utilities/ModelUtilities.swift:89-103).
- Each model is loaded with `MLModelConfiguration()` plus `computeUnits` only, via `MLModel.load(contentsOf:configuration:)` (Core/Models.swift:31-39). Prewarm mode loads and then drops the model (`model = prewarmMode ? nil : loadedModel`).
- `ModelComputeOptions` defaults (Core/Models.swift:137-166): mel `.cpuAndGPU`; audio encoder `.cpuAndNeuralEngine` (macOS 14+, else `.cpuAndGPU`); text decoder `.cpuAndNeuralEngine`; prefill `.cpuOnly`.
- Variant detection (ModelUtilities.swift:150-199): `isMultilingual = logitsDim != 51864`.
  - logitsDim 51865 maps by encoder dim: 768 → small, 1024 → medium.
  - logitsDim 51866 → `.largev3`.
  - Dims come from the model descriptions: decoder `logits[2]`, `key_cache[1]`/`[3]`, `encoder_output_embeds[1]`/`[3]` (TextDecoder.swift:500-518), and encoder output `[1]` (AudioEncoder.swift:24-30).

### 3.2 Tokenizer: source and cache location
- Repo ids (ModelUtilities.swift:235-263): small → `openai/whisper-small`, medium → `openai/whisper-medium`, large-v3_turbo (logits 51866) → `openai/whisper-large-v3`.
- `tokenizerFolder = config.tokenizerFolder ?? config.downloadBase` (WhisperKit.swift:69). For Ember that is `~/Library/Application Support/Ember`.
- `loadTokenizer` (ModelUtilities.swift:20-87) looks for `tokenizer.json` in this order:
  1. `HubApi(downloadBase: tokenizerFolder).localRepoLocation(repo)` = **`<Ember>/models/openai/whisper-<x>/`**
  2. the top level of tokenizerFolder
  3. modelFolder
  4. `<modelFolder>/models/openai/whisper-<x>` (WhisperKit.swift:471-482)

  If none is found it downloads into (1) with `AutoTokenizer.from(pretrained:hubApi:)`.
- I checked this layout by running the real WhisperKit here. It created `tokenizers/openai/whisper-large-v3/models/openai/whisper-large-v3/{tokenizer.json,tokenizer_config.json,config.json}` (and `.../whisper-small/tokenizer_config.json`) inside the tokenizerFolder I passed, even though a local `tokenizer.json` existed. swift-transformers still fetches from the hub at load time.
- On this machine `<Ember>/models` contains only `gigaam/` and `tinyasr/`. There is no `argmaxinc/whisperkit-coreml/` and no `openai/` (listed read-only). So no Whisper tokenizer or ANE cache from Ember exists to reuse here.
- Special tokens (Core/Models.swift:1306-1328, fallback ids 1415-1425) are looked up by string: `<|endoftext|>` (also `specialTokenBegin`), `<|startoftranscript|>`, `<|en|>`, `<|transcribe|>`, `<|translate|>`, `<|notimestamps|>`, `<|startofprev|>`, `<|0.00|>` (timeTokenBegin), and `<|nospeech|>`.
  - `<|nospeech|>` is missing from the v2 vocabulary, so small and medium fall back to 50362.
  - `" "` is never a vocabulary token, so the whitespace token falls back to 220.
- `allLanguageTokens` = ids of `<|code|>` for every code in `Constants.languages` (Models.swift:1439-1553, 100 codes incl. `yue`) that are > specialTokenBegin.
- Ids differ between vocabularies. Small: transcribe 50359, `<|0.00|>` 50364, ru 50263. Large-v3: transcribe 50360, `<|0.00|>` 50365.

### 3.3 Audio input and padding
- `transcribe(audioPath:)` reads the file with `AVAudioFile` as Float32 and resamples to 16 kHz mono with `AVAudioConverter`, in 10-minute chunks (Core/Audio/AudioProcessor.swift:290-333). Channels are summed by default (`.sumChannels(nil)`, AudioProcessor.swift:46).
- Int16 samples become `s/32768`. The Rust `hound` path gives bit-identical samples for 16 kHz input; that is what the parity runs exercised.
- `padOrTrimAudio` (AudioProcessor.swift:140-163) writes `audio[seek..<seek+segmentSize]` into a **Float32** `MLMultiArray[480000]` and zero-pads the rest. The model declares F16 and CoreML converts implicitly; Rust does the same.
- `windowSamples` comes from the mel model's `audio` shape (FeatureExtractor.swift:32-38) = 480000 (Models.swift:1561).

### 3.4 Mel / encoder
- Mel: input `audio`, output `melspectrogram_features` (FeatureExtractor.swift:40-56).
- Encoder: input `melspectrogram_features`, output `encoder_output_embeds` (AudioEncoder.swift:48-63).
- Both use `MLPredictionOptions()`. The output `MLMultiArray`s are passed straight on to the next model without copying.

### 3.5 Decoder inputs, prefill and the KV-cache protocol
`prepareDecoderInputs` (Core/TextDecoder.swift:241-297):
- `input_ids` I32[1]=0 and `cache_length` I32[1]=0.
- `key_cache`/`value_cache` F16 `[1, E, 1, 224]` = 0, where `E = layers × d_model`.
- `kvCacheUpdateMask` [1,224] = 0. It is created as **Int32** while the model declares F16; CoreML converts.
- `decoderKeyPaddingMask` [1,224] = −10000 (F16).
- Then `kvMask[0]=1` and `padMask[0]=0`.
- All F16 arrays are IOSurface-backed CVPixelBuffers (`OneComponent16Half`, width = last dim, height = product of the others) (Utilities/Extensions+Public.swift:58-95, 130-145).

`prefillDecoderInputs` (TextDecoder.swift:299-387):
- The prompt is `[SOT, <|lang|>, <|transcribe|>, <|0.00|>]`. The language is `options.language ?? "en"`; an unknown code falls back to `<|en|>`.
  - `<|notimestamps|>` replaces `<|0.00|>` only when `withoutTimestamps`.
  - `promptTokens` are prefixed with `<|startofprev|>`; `prefixTokens` are appended. Neither is used by Ember.
- **Prefill cache**, only when `TextDecoderContextPrefill` exists and `usePrefillCache` (default true) and `promptTokens == nil`:
  - `task` = 0 for transcribe / 1 for translate; `language` = the language token id.
  - The outputs `key_cache_prefill`/`value_cache_prefill` `[1,E,1,3]` are written at the SOT index (0) with `updateKVCache`, and `cacheLength = 3`.
- Masks: `prefilledCacheSize = cacheLength + 1`. `kvMask[0..<p]=0`, `padMask[0..<p]=0`, then `kvMask[p-1]=1`.
  - small: p=1, and decoding starts at tokenIndex 0.
  - turbo: p=4, and decoding starts at tokenIndex 3.

`updateKVCache` (TextDecoder.swift:414-452): `tensor[0, j, 0, index+k] = slice[0, j, 0, k]` for every j < E and k < slice width. It uses the real strides of both tensor and slice.

Per decode step (TextDecoder.swift:762-947):
- `input_ids = nextToken`, `cache_length = tokenIndex`, then predict.
- If the segment did not complete:
  - KV updates are written at `tokenIndex`.
  - `padMask[tokenIndex+1]=0`, `kvMask[tokenIndex]=0`, `kvMask[tokenIndex+1]=1` (lines 887-896).

`DecodingInputs.reset(prefilledCacheSize, maxTokenContext)` (Models.swift:365-385) runs between windows and on fallback:
- `cacheLength = p`.
- For i ≤ p: `padMask[i]=0`, `kvMask[i-1]=0`, `kvMask[i]=1`. **For i=0 the Swift code writes `kvMask[-1]`**; the Rust port skips that write.
- For other i: `padMask=-10000`, `kvMask=0`.
- The KV data itself is not cleared; the masks hide it.

### 3.6 Decode loop (`TextDecoder.decodeText`, TextDecoder.swift:730-1045)
- `loopCount = min(sampleLength=224, 223)` (line 755).
- tokenIndex runs from `prefilledIndex` (= `cacheLength`, 0 or 3) to `loopCount`.
- `currentTokens` starts as the whole initial prompt, and `logProbs` starts as zeros of the same length.
- **Forced prompt** (lines 770-783): while `tokenIndex < promptLen`, the input is the prompt token. The exception is the last prompt token (`<|0.00|>`): if the model's previous argmax was also a timestamp, that predicted timestamp replaces the prompt token. Because TimestampRules already apply on prefill steps, this is how the initial timestamp actually gets chosen.
- Logits filters are applied to the F16 logits in place (lines 829-832).
- The sampler then runs. `isFirstToken = tokenIndex == prefilledIndex`. For small that is the step after SOT, i.e. the *language-position* prediction, not the first text token. For turbo it is the step at `<|0.00|>`.
  - `isFirstTokenLogProbTooLow = isFirstToken && logprob < firstTokenLogProbThreshold (-1.5)` (lines 851-856).
- `completed = token == EOT || currentTokens.count >= 223 || firstTokenTooLow` (lines 857-867). EOT is not appended.
- On non-prefill steps the token and its logprob are appended (lines 871-875).
- Finalize (lines 966-1016):
  - `GreedyTokenSampler.finalize` appends EOT with logprob 0 if it is missing (Core/Text/TokenSampler.swift:271-281). A real EOT logprob is therefore always replaced by 0.
  - Tokens are sliced from the first SOT to the first EOT, inclusive.
  - `avgLogProb` = mean over that slice. It includes the zeros for the 4 prompt tokens and the final EOT.
  - `compressionRatio` is computed over the word tokens (< 50257).
  - Temperature is rounded to 3 decimals.
  - **`noSpeechProb` is hard-coded to 0** (line 992, "TODO").
  - `language` = `options.language ?? "en"`, or the first language token found in the tokens.

### 3.7 Logits filters (`createLogitsFilters`, TextDecoder.swift:1047-1089)
- `SuppressBlankFilter` runs only if `suppressBlank` (default false). It sets `-inf` on 220 and EOT when `tokens.count == sampleBegin` (Core/Text/LogitsFilter.swift:29-52).
- `SuppressTokensFilter` runs only if `supressTokens` is non-empty. The default is `[]`; OpenAI's non-speech list is **not** applied (Configurations.swift:209).
- `TimestampRulesFilter` runs unless `withoutTimestamps` (LogitsFilter.swift:55-157):
  - `sampleBegin`: the index of transcribe/translate within the first 3 tokens + 1, then `max` with promptLen. If there is no task token, the filter does nothing. If `sampleBegin > count`, it returns.
  - Always set `<|notimestamps|>` to `-inf`.
  - Pairing: if the last token was a timestamp, then (penultimate also a timestamp) → all timestamps `-inf`; otherwise → `[0, EOT)` `-inf`.
  - Monotonic: timestamps `< last` (or `≤ last` unless the previous step closed a pair) are `-inf`.
  - The `maxInitialTimestamp` / initial "timestamps only" rule is commented out (lines 113-123).
  - If `logsumexp(logSoftmax[ts..])` > `max(logSoftmax[..ts])`, every text token is set to `-inf`. This is computed with BNNS on **Float16** buffers (lines 143-224). The Rust port emulates it by rounding the intermediates to f16.
- `LanguageLogitsFilter` keeps only `allLanguageTokens` (LogitsFilter.swift:226-260). It is used only in `detectLanguage`.

### 3.8 Sampling and temperature fallback
- On macOS 15+ the sampler uses the MLTensor path (TokenSampler.swift:40-82, chosen at 219-228).
  - Logits are cast to Float32. If T≠0 they are divided by T, then softmax is applied.
  - **T=0**: `argmax(logits)`; logprob = `log(softmax[argmax])`.
  - **T>0**: `topK(5)` of the probabilities. `rnd = sum(topK) · U[0,1)` from **unseeded** `Float.random`. The pick is the first index whose cumulative sum is ≥ rnd. logprob = `log(prob)` from the *temperature-scaled* softmax.
  - The BNNS path (lines 84-218) is used only on older OSes.
- `decodeWithFallback` (Core/TranscribeTask.swift:285-384):
  - `temperatures = (0...fallbackCount).map { FloatType(T0) + FloatType(i)·FloatType(0.2) }` in **Float16** (line 298).
    - Ember strict: `[0, 0.2, 0.4]`.
    - Ember live (default count 5): `[0, 0.2, 0.4, 0.6, 0.8, 1.0]`.
  - Each attempt builds a new `GreedyTokenSampler`. After a fallback the masks are `reset`.
  - The **last** attempt's result is kept even if it also asked for fallback.
- `DecodingFallback` (Core/Models.swift:420-444) checks in this order:
  1. firstTokenLogProbTooLow → fallback.
  2. `noSpeechProb > noSpeechThreshold` → "silence", no fallback. This never fires because noSpeechProb is always 0.
  3. `compressionRatio > 2.4` → fallback.
  4. `avgLogProb < -1.0` → fallback.
- Compression ratio (Utilities/TextUtilities.swift:14-28): tokens as **little-endian Int32 bytes**, `NSData.compressed(using: .zlib)` (raw DEFLATE, Compression.framework). Ratio = `bytes / compressed`.
  - It is token-based, not text-based like OpenAI's.
  - Rust calls `compression_encode_buffer(..., COMPRESSION_ZLIB=0x205)` from libcompression for identical bytes.
  - Empty input gives `0`.

### 3.9 Language detection
- `TranscribeTask` (TranscribeTask.swift:312-330) runs detection **only if** `options.language == nil && options.detectLanguage`.
  - `DecodingOptions.detectLanguage` defaults to `!usePrefillPrompt` = **false** (Configurations.swift:198).
  - **Ember never sets it.** Ember also always passes `AppLanguage.current.rawValue` (AppModel.swift:449-451, 686).
  - With `language=nil`, WhisperKit simply forces `<|en|>`. This was checked with real WhisperKit: Russian audio is *translated* to English (output above).
- When detection is enabled (`TextDecoder.detectLanguage`, TextDecoder.swift:609-728):
  - One step with SOT at `cache_length=0`, the masks left as prefill set them, `LanguageLogitsFilter`, and the **fallback temperature** of the current attempt (so T>0 samples the language).
  - Unknown → "en". Then `prefillDecoderInputs` runs again with the detected language.
  - Detection repeats on every temperature attempt and every window.

### 3.10 Segments (`SegmentSeeker.findSeekPointAndSegments`, Core/Text/SegmentSeeker.swift:42-190)
- No-speech skip (lines 58-75): skip if `noSpeechProb > 0.6`, unless `avgLogProb > -1`. Never taken.
- `sliceIndexes` = indexes i where tokens[i-1] and tokens[i] are both ≥ timeTokenBegin.
- If `sliceIndexes` is non-empty:
  - Append `lastTimestampIndex+1` for a single-timestamp ending `[F,T,F]`, or `count` for `[F,F,F]`.
  - Each slice becomes a segment with start = first ts and end = last ts in the slice. Times are `(ts − timeTokenBegin) · 0.02 + seek/16000`.
  - Text = `decode(slice.filter{ < 50257 })` because `skipSpecialTokens`.
  - Seek advances by the last timestamp, or by `segmentSize` for `[F,F,F]`.
- If `sliceIndexes` is empty, all tokens form **one** segment from `timeOffset` to the last ts > `<|0.00|>` (or the window length), and **seek += segmentSize**.
  - This means a window decoded as `<|0.00|> text <|9.40|> EOT` throws away the rest of that window. It is why the strict small run emits one 9.4 s segment per VAD chunk and drops the English in between.
- Seek loop (TranscribeTask.swift:111-278):
  - `windowPadding = windowClipTime(1.0)·16000`.
  - `while seek < clipEnd − 16000`, so audio ≤ 1.0 s produces nothing.
  - `segmentSize = min(480000, n − seek)`.
  - `seek = max(seek, newSeek)`. Segments and tokens are appended, and the masks are reset.
- Final text = `decode(allTokens.filter{<50257}).trimmingCharacters(in: .whitespaces)` (TranscribeTask.swift:400-414). Language = detected ?? "en".

### 3.11 VAD chunking (`chunkingStrategy = .vad`, Ember strict only)
- This path is used only when `audio.count > 480000` (WhisperKit.swift:902-937). Otherwise a single `runTranscribeTask` runs.
- `EnergyVAD()` defaults (Core/Audio/EnergyVAD.swift:16-28): frame 0.1 s = 1600 samples, overlap 0, `energyThreshold 0.02`.
  - Per-frame **RMS** (`vDSP_rmsqv`) > 0.02 counts as voice (AudioProcessor.swift:657-685).
  - The frame count is `ceil(n/1600)`.
- `VADAudioChunker.chunkAll` (Core/Audio/AudioChunker.swift:48-106), with `windowPadding 16000`:
  - `while start < n − 16000`: if `start + 480000 < n`, then end = the midpoint of the **longest silent run in the 2nd half** of `[start, start+480000)`, or `start+480000` if there is no silence. Otherwise end = n.
  - Chunks are contiguous: start = end.
- Chunks are transcribed via `transcribeWithOptions` **concurrently**, in batches of up to `concurrentWorkerCount` = 16 on macOS (Configurations.swift:214-220; WhisperKit.swift:725-815).
  - Every chunk gets its own TranscribeTask and DecodingInputs while sharing the MLModels. Results are sorted back by index.
- `updateSeekOffsetsForResults` (AudioChunker.swift:14-38, Utilities/TranscriptionUtilities.swift:55-69) adds `chunkStart/16000` to segment start/end and seek.
- Ember receives one `TranscriptionResult` per chunk and flattens `.segments` (TranscriptionService.swift:740-751).

### 3.12 Ember's options, as WhisperKit actually sees them
`TranscriptionService.decodeOptions` (TranscriptionService.swift:508-520) starts from `DecodingOptions()` defaults (Configurations.swift:158-221) and sets `skipSpecialTokens=true`, `language=AppLanguage`. The same defaults apply in both modes:
`temperature 0`, `+0.2`, `topK 5`, `sampleLength 224`, `usePrefillPrompt/Cache true`, `withoutTimestamps false`, `windowClipTime 1.0`, `suppressBlank false`, `supressTokens []`, `compressionRatioThreshold 2.4`, `logProbThreshold −1.0`, **`firstTokenLogProbThreshold −1.5`**, `noSpeechThreshold 0.6`.

| | live (`strict:false`, `transcribe(audioArray:)`) | final (`strict:true`, `transcribe(audioPath:)`) |
|---|---|---|
| fallback count | 5 → T ∈ {0,…,1.0} | 2 → T ∈ {0, 0.2, 0.4} |
| chunking | none (single seek loop, even for >30 s) | VAD when >30 s |
| thresholds | **same as strict.** The defaults already set them, so Ember's comment "strict enables thresholds" is wrong | 2.4 / −1.0 / 0.6 (no-op) / −1.5 |
| early stop | `interruptible` callback returning `false` → `earlyStopActor`, the window loop breaks (TextDecoder.swift:921-946) | — |

The only real differences between the two modes are VAD chunking and the fallback count.

---------------------------------------------------------------------------------------------------------------

## 4. Parity against real WhisperKit 0.14.1 (same models, same options)

A comparison script ran `parity-swift` and the Rust binary on each case and compared the segment lines
(start/end/avgLogProb/cr/text), segment **token ids**, full text and language.

| model | case | result |
|---|---|---|
| small | ru `ru` live · ru `nil` live · en `en` live · en `nil` strict · long_mix `ru` strict (3 VAD chunks) · long_mix `ru` live (2 seek windows) · long_mix `en` strict (VAD + multi-window) · 1.8 s live clip · 0.9 s live clip (empty) | **9/9 identical** |
| turbo | ru `ru` · ru `nil` · en `en` · long_mix `ru` live · 1.8 s live clip | **5/5 identical** (prefill-cache path included) |
| turbo | long_mix `ru` strict | the deterministic part is identical; one window differs, see below |

The turbo strict difference: in both implementations the window at 9.30 s fails at T=0 (`firstTokenLogProbThreshold`), and the retry samples randomly.
- Rust succeeded at T=0.2 with "Продолжение следует...".
- WhisperKit, run 3 times, gave three different results: T=0.4 "Продолжения следует. / Простите…", then T=0.4 empty, then T=0.4 an English→Russian paraphrase + "Редактор субтитров…".

WhisperKit is itself non-deterministic once a fallback with T>0 happens (unseeded RNG). Bit-exact parity is only defined on the T=0 path.

Swift reference process times were similar to Rust (e.g. small ru 0.9 s vs 1.2 s, turbo long strict 8.5 s vs 7.9 s, including load).
On a long strict run WhisperKit wins wall time on small because it decodes the VAD chunks concurrently.

---------------------------------------------------------------------------------------------------------------

## 5. Gotchas (measured)

1. **Output strides are padded and non-contiguous.** CoreML pads the last axis to 64 B:
   - `logits [1,1,51865]` strides `[51872,51872,1]`
   - `melspectrogram_features [1,80,1,3000]` `[240640,3008,3008,1]`
   - `encoder_output_embeds [1,768,1,1500]` `[1155072,1504,1504,1]`
   - `alignment_heads_weights [1,1500]` `[1504,1]`
   - **`key_cache_updates [1,9216,1,1]` strides `[294912,32,32,1]`**: each element sits 64 B apart, so a contiguous `memcpy` of 9216 halves gives garbage.

   Always index via `strides()` (`coreml.rs: last_axis_f32, update_kv_cache, fill_f16`). Inputs we allocate are contiguous (`key_cache` `[2064384,224,224,1]`), but IOSurface-backed arrays may pad rows, so fill them with strides too.
2. **Float16 arrays.** There is no f16 in objc2. Allocate with `MLMultiArray initWithShape:dataType:Float16` (or `initWithPixelBuffer:shape:` over a `kCVPixelFormatType_OneComponent16Half` IOSurface CVPixelBuffer, like WhisperKit) and write `half::f16` through `dataPointer`. `dataPointer` is deprecated (`#![allow(deprecated)]`); production code should use `getMutableBytesWithHandler` (block2), which also locks pixel-buffer-backed arrays. IOSurface vs plain made **no measurable difference** (8.75–9.08 vs 8.84–9.32 ms/token).
3. **Dtype coercion works.** WhisperKit feeds a Float32 audio array to an F16 input and an Int32 `kv_cache_update_mask` to an F16 input, and CoreML converts both. The port feeds F32 audio as well, which is identical.
4. **objc2 API notes.**
   - `MLModel::modelWithContentsOfURL_configuration_error` + `MLModelConfiguration::setComputeUnits(MLComputeUnits::CPUAndNeuralEngine)`.
   - Inputs: `NSDictionary<NSString, AnyObject>::from_slices` of `MLFeatureValue::featureValueWithMultiArray` → `MLDictionaryFeatureProvider::initWithDictionary_error` → `predictionFromFeatures_error(ProtocolObject::from_ref(&*provider))`.
   - Outputs: `featureValueForName(..).multiArrayValue()`.
   - All of these are `unsafe`. `AnyThread` gives you `::alloc()`.
5. **autoreleasepool.** Each `predict` and output extraction is wrapped in `objc2::rc::autoreleasepool`. Without it, the autoreleased temporaries (NSString keys, feature providers, NSNumber shapes) pile up on non-main threads that have no run loop. RSS stays flat at about 196 MB over repeated runs with the pools.
6. **Thread safety.** The `MLModel`/`MLMultiArray` objc2 types are **not `Send`/`Sync`** (no impls generated).
   - WhisperKit shares one `MLModel` across up to 16 concurrent VAD-chunk tasks. Doing that in Rust needs an `unsafe impl Send + Sync` wrapper, relying on Apple's statement that MLModel predictions are thread-safe [INFERENCE: not stress-tested here].
   - Per-task `DecodingInputs` must never be shared.
   - The spike runs chunks sequentially. Output is identical; wall time is higher.
7. **ANE first-load compile and its cache.**
   - Cost: small 26 s, turbo **184.5 s**. RSS reaches 1.89 GB while turbo compiles.
   - The result goes to **`~/Library/Caches/<bundle-id or executable name>/com.apple.e5rt.e5bundlecache/<OS build, e.g. 25F80>/<hash>`** (here `~/Library/Caches/whisper-coreml/`, 838 MB).
   - A second process with the same executable name and model path loads in 0.2–1.0 s.
   - Measured: copying the model to another path → cold again (17.3 s). Same model, different executable name → cold again (17.6 s). The cache is keyed by **process/bundle identity + model path** (+ OS build).
   - To reuse an existing Ember ANE cache after the OTA, the Rust app must keep Ember's bundle id and the exact model directory. `~/Library/Caches/com.kslff.ember/` exists on this machine but has no e5rt cache (Ember does not use Whisper here). [INFERENCE: whether a code-signature change also invalidates the cache is untested.]
   - The GPU path also pays a one-off Metal compile on the **first prediction** (mel 1.37 s, decoder on GPU 4.1 s, encoder on GPU 1.86 s), cached in `$(getconf DARWIN_USER_CACHE_DIR)/com.apple.metal`.
8. **Compute units.** WhisperKit defaults are mel `.cpuAndGPU`, encoder and decoder `.cpuAndNeuralEngine`, prefill `.cpuOnly`.
9. **Signing and entitlements.** None needed for CoreML or ANE from an unsigned CLI. The only framework linked outside objc2 is `libcompression` (`#[link(name="compression")]`).
10. **Tokenizer decode.** `tokenizers::Tokenizer::decode(ids, false)` matched swift-transformers' `decode(tokens:)` on every segment here (Cyrillic + Latin). WhisperKit decodes per segment slice, so a slice could in principle split a multi-byte character. Both sides would show U+FFFD, but the exact handling has not been compared.

---------------------------------------------------------------------------------------------------------------

## 6. What must be re-implemented in Rust for 1:1 Ember behaviour

All of these exist in `src/whisper.rs` and are proven at T=0 by §4. Items marked ✱ are still missing from the spike.

**Shared (live + final)**
1. Model discovery and load: `<Ember>/models/argmaxinc/whisperkit-coreml/<variant>/{MelSpectrogram,AudioEncoder,TextDecoder[,TextDecoderContextPrefill]}.mlmodelc`; compute units per §3.1; variant detection from `logits` / encoder dims.
   - ✱ lazy load on the first transcribe (Ember semantics)
   - ✱ no network on init: do not mirror WhisperKit's HubApi listing call
2. Tokenizer: reuse `<Ember>/models/openai/<whisper-small|whisper-medium|whisper-large-v3>/tokenizer.json`. ✱ Download there if missing (same layout WhisperKit/swift-transformers uses). Special-token lookup with fallbacks; `allLanguageTokens`.
3. `prepareDecoderInputs` + `prefillDecoderInputs`, including the TextDecoderContextPrefill KV prefill (turbo) and the mask set-up; `DecodingInputs.reset`.
4. `decodeText` loop: forced prompt with the last-prompt-timestamp substitution quirk; strided KV update; mask updates; `isFirstToken` semantics; 223-token cap; `finalize` (EOT with logprob 0); SOT..EOT slice; avgLogProb including prompt zeros; language field.
5. `TimestampRulesFilter` with the f16-rounded timestamp-mass rule. SuppressBlank/SuppressTokens are not needed (Ember leaves them off).
6. `GreedyTokenSampler` (MLTensor semantics): argmax/log-softmax at T=0; top-5 multinomial at T>0 (temperature-scaled logprob).
7. `decodeWithFallback`: f16 temperature schedule; DecodingFallback order; keep the last result. Compression ratio = raw-DEFLATE over Int32-LE tokens via libcompression.
8. `SegmentSeeker.findSeekPointAndSegments` (incl. the no-consecutive-timestamp whole-window skip) and the `TranscribeTask` seek loop with the 1 s `windowClipTime`.
9. ✱ Audio loading for files that are not 16 kHz mono: AVAudioFile + AVAudioConverter resampling, summing channels. Use AVFoundation via objc2 to get identical samples; a Rust resampler would change tokens.

**Final pass only (`strict: true`)**
10. VAD chunking (> 480000 samples): EnergyVAD (1600-sample RMS > 0.02) + VADAudioChunker (longest-silence midpoint in the 2nd half, 16000 padding); per-chunk seek/time offsets; one result per chunk, flattened in order. ✱ Optional concurrency (≤16) for speed.
11. Fallback count 2.

**Live pass only (`strict: false`)**
12. Fallback count 5; no chunking even for >30 s.
13. ✱ Early stop: if Ember's `interruptible` callback asks to abort, break out of the decode loop (WhisperKit only checks after non-prefill steps).

**Not needed** (unreachable with Ember's options): language detection (`detectLanguage` is never true; nil language ⇒ `<|en|>`), word timestamps / alignment heads / DTW, prompt and prefix tokens, translate task, beam search (unimplemented in WhisperKit anyway), clipTimestamps, suppress filters, `noSpeech` logic (always inert).

**Ember post-processing** (in TranscriptionService.swift, outside WhisperKit, but it must come along): `cleanText` (strip `<|…|>`, trim), `hasSpeech`, `isHallucination` marker lists, `collapseRepeats` (TranscriptionService.swift:659-717).

## 7. Risks
- **Stochastic fallbacks.** Any window that falls back to T>0 diverges between runs, in WhisperKit as well. Acceptance tests need T=0 cases, or should compare only the deterministic windows.
- **Numerical edge cases.** The Rust softmax/argmax runs in f32 on the CPU, while WhisperKit uses MLTensor. The timestamp-mass rule depends on BNNS f16 rounding, which is only emulated. These matched on every case here, but a near-tie could flip a timestamp or token.
- **Cold-start cost after OTA.** Turbo needs 3 minutes of ANE compile unless the Rust app keeps Ember's bundle id and model paths so the existing e5rt cache is reused (§5.7). It is a one-off, but users will notice; plan a "preparing model" UI state.
- **Upstream quirks must be kept, not fixed.** `noSpeechProb ≡ 0` (silence check inert), `nil` language ⇒ English, a single-timestamp window drops the rest of the window, audio ≤ 1 s is never decoded, out-of-bounds `kvMask[-1]` write. Fixing any of them changes transcripts versus Ember.
- **Concurrency.** The objc2 types are not Send/Sync. Sharing an MLModel across threads needs an unsafe wrapper, and the thread-safety assumption is unverified here.
- **Audio front-end.** Parity was proven only for 16 kHz mono s16 WAV. Ember's final pass reads recorded files through AVAudioFile; any resampling difference changes tokens (§6.9).
- **Tokenizer files.** swift-transformers also fetched `config.json`/`tokenizer_config.json` from the hub during the parity runs (§3.2). The Rust port should load `tokenizer.json` locally and never depend on network once the files exist.
- **Deprecated `dataPointer`.** It works today; migrate to `getBytesWithHandler`/`getMutableBytesWithHandler`.

## 8. Side effects of this spike (outside the crate dir)
`~/Library/Caches/whisper-coreml` (838 MB), `~/Library/Caches/wc-alt-name` (78 MB, from the cache-key test) and
`~/Library/Caches/parity` (300 MB, real WhisperKit harness) are ANE compile caches created by these runs. They are
safe to delete. The Swift harness build lives in `parity-swift/.build`. `whisperkit-src` was not modified (`git status` clean).
