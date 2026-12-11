# 07 — Summaries & LLM (local MLX, DeepSeek, templates, live-context passes)

Source of truth: `/Users/kslff/ember-rs/native` (release/1.7.1). Paths below are relative to `native/`.
Abbreviations: `SS` = `Modules/Services/Summary/Sources/SummaryService.swift`, `LL` = `.../LiveLLM.swift`,
`MIO` = `.../ModelIO.swift`, `SP` = `.../SummaryPrompts.swift`, `DS` = `.../DeepSeekClient.swift`,
`ST` = `Modules/Core/Core/Sources/Summary/SummaryTemplates.swift`, `BT` = `.../BuiltinTemplates.swift`,
`TS` = `.../TemplateStore.swift`, `LC` = `.../LiveContext.swift`, `SG` = `Modules/Core/Core/Sources/Logic/SummaryGrounding.swift`,
`CAT` = `Modules/Core/Core/Sources/Models/SummaryCatalog.swift`, `MP` = `Modules/Core/Core/Sources/Models/ModelPaths.swift`,
`AL` = `Modules/Core/Core/Sources/Logic/AppLogic.swift`, `AM` = `App/Sources/AppModel.swift`, `LCE` = `App/Sources/LiveContextEngine.swift`.
mlx-swift-lm internals were read from a clone of tag 3.31.4 (rev `bd4b7434`) at `~/ember-rs-lab/SpecSummary/mlx-swift-lm` (`MLXLMCommon/Evaluate.swift`, `MLXLLM/LLMModelFactory.swift`, `MLXLMCommon/KVCache.swift`).

String-length note for the whole doc: Swift `String.count` = **grapheme clusters** (not bytes, not UTF-16). Every char budget / threshold below (`budgetChars`, `tailChars`, `24/200/250 newChars`, `400_000`, roster label `<= 24`, echo `>= 25`) uses graphemes. Rust: use `unicode-segmentation` graphemes (or at least `chars()`; Cyrillic/CJK text without combining marks gives the same result). `keyNumbers` uses NSString/UTF‑16 ranges internally but only for slicing.

---

## 1. Model catalog (`CAT:40-55`)

`SummaryCatalog.all` — order is significant (UI lists it as-is; "sorted by size and by RAM, ascending"):

| id (persisted) | HF repoId | displayName | sizeMB | contextTokens | ramHintGB | badge | noteKey |
|---|---|---|---|---|---|---|---|
| `qwen3:1.7b-dwq` | `mlx-community/Qwen3-1.7B-4bit-DWQ` | Qwen3 1.7B DWQ | 1000 | 40960 | 8 | – | `model.dwq.desc` |
| `qwen3:1.7b` | `mlx-community/Qwen3-1.7B-4bit` | Qwen3 1.7B | 1050 | 40960 | 8 | – | – |
| `qwen3:4b-2507` | `mlx-community/Qwen3-4B-Instruct-2507-4bit-DWQ-2510` | Qwen3 4B Instruct | 2300 | 40960 | 8 | `.recommended` | `model.qwen2507.desc` |
| `qwen3:4b` | `mlx-community/Qwen3-4B-4bit` | Qwen3 4B | 2400 | 40960 | 8 | – | – |
| `qwen3:8b-dwq` | `mlx-community/Qwen3-8B-4bit-DWQ` | Qwen3 8B DWQ | 4650 | 40960 | 16 | `.balanced` | `model.dwq.desc` |
| `qwen3:8b` | `mlx-community/Qwen3-8B-4bit` | Qwen3 8B | 4700 | 40960 | 16 | – | – |

- `defaultId = "qwen3:4b-2507"` (`CAT:38`). All are 4‑bit affine quantization (group_size 64); "DWQ" = distilled weight quantization variants (same tensor format, just better weights).
- Groups (`CAT:58-62`): `models.group.light` = ids with prefix `qwen3:1.7b`; `models.group.standard` = prefix `qwen3:4b`; `models.group.max` = prefix `qwen3:8b`.
- `spec(for:)` = linear lookup by id. Settings resolution: `SettingsStore.currentSummaryModelId()` reads UserDefaults `ember.summaryModel`, falls back to `defaultId` if missing **or unknown** (`Settings/SettingsStore.swift:164-167`).
- `sizeMB` is used as the denominator of download progress (`× 1_000_000` bytes, decimal MB).
- `ramHintGB` gates loading (§4.2).
- Only architecture needed: **`qwen3`** (`Qwen3ForCausalLM`, `model_type: "qwen3"`) — every catalog entry is Qwen3 dense. Observed on disk (`Qwen3-4B-Instruct-2507-4bit-DWQ-2510/config.json`): hidden 2560, 36 layers, 32 heads, 8 KV heads, head_dim 128, intermediate 9728, rope_theta 5e6, rms_norm_eps 1e-6, tie_word_embeddings true, vocab 151936, `quantization {bits 4, group_size 64, mode affine}`, `rope_scaling null`, no sliding window. 1.7B/8B differ only in dims (and 8B has untied embeddings — verify). Qwen3 specifics: q_norm/k_norm RMSNorm per head before RoPE.

## 2. Storage on disk

- `ModelPaths.mlxModelDir(repoId)` = `~/Library/Caches/models/<repoId>` (`MP:41-44`; `FileManager.urls(for: .cachesDirectory, in: .userDomainMask)` + `"models/" + repoId`). Legacy layout of the old MLX hub client — must not change (existing installs hold GBs there). Note: NOT under Application Support (that holds ASR models, Templates, Secrets, live.log).
- User's disk (read-only look): only `~/Library/Caches/models/mlx-community/Qwen3-4B-Instruct-2507-4bit-DWQ-2510/` (2.2 GB) with files: `added_tokens.json, chat_template.jinja, config.json, generation_config.json, merges.txt, model.safetensors (2,263,022,417 B), model.safetensors.index.json, special_tokens_map.json, tokenizer.json, tokenizer_config.json, vocab.json`. Its `tokenizer_config.json` has **no** `chat_template` key → template comes only from `chat_template.jinja` (which has no `enable_thinking` logic; ChatML + tools). `generation_config.json`: `eos_token_id [151645, 151643]`, temperature 0.7, top_k 20, top_p 0.8 (**ignored** by Ember — it passes its own params). `~/.cache/huggingface/hub` contains unrelated non-Ember models. UserDefaults currently: `ember.summaryModel=qwen3:4b-2507`, `ember.templatesLanguage=ru`, `ember.templatesVersion=5`, `ember.seededStarterTemplates.v1=1`, `ember.liveOverlay=0`, `ember.deepseekModel` set.
- `isDownloaded(repoId)` (`SS:43-47`, duplicated in `LL:66-70` and `LCE:101-105`): directory listing (top level only) contains `config.json` AND any name ending `.safetensors`. That is the **only integrity check** (no hashes, no size check at load).
- `ModelPaths.dirSize(dir)` (`MP:47-56`): recursive sum of `fileSizeKey` of all entries.

### 2.1 Download (`MIO:6-49`, `HubFetch`)
mlx-swift-lm 3.x has no hub client; Ember downloads itself with `URLSession.shared` (default config, no custom timeouts, no auth header, no HF token):
1. `GET https://huggingface.co/api/models/<repo>?blobs=true` → JSON `{ "siblings": [ { "rfilename": String, "size": Int64? } ] }`. Drop files whose `rfilename` starts with `.` or whose lowercased name starts with `readme`.
2. `createDirectory(dir, intermediates)`.
3. For each file sequentially: `Task.checkCancellation()`; if `size` known and existing `dest` file size == size → skip (resume). Else `URLSession.shared.download(from: https://huggingface.co/<repo>/resolve/main/<rfilename>)` (to temp file); non-200 → `URLError(.badServerResponse)`; create parent dirs (rfilename may contain `/`); remove existing dest; move temp → dest.
- No checksum verification, no parallelism, no per-file progress — progress is polled (below).

### 2.2 Download state machine (`SS:20-105`)
`ModelDownloadState` (Core): `.absent | .downloading(Double fraction) | .ready | .failed(String)`. `states: [catalogId: state]`, published to UI (Onboarding + Settings model cards).
- `init` → `refreshStates()`: for every catalog model not currently `.downloading`: `.ready` if `isDownloaded` else `.absent`.
- `startDownload(id, repoId)`: no-op if a task already exists for id; if already downloaded → `.ready`; else `.downloading(0)` and spawn MainActor Task → `runDownload` → `tasks[id] = nil` when done.
- `runDownload`: `expected = sizeMB*1_000_000`; a poll task every **500 ms**: `frac = min(0.99, dirSize/expected)`, writes `.downloading(frac)` only while still downloading. After `HubFetch.download`: if cancelled → return silently; else `.ready` if `isDownloaded` else `.failed("incomplete")`. On error: if cancelled return; else `.ready` if downloaded else `.failed(error.localizedDescription)`.
- `cancelDownload(id, repoId)`: cancel task, remove it, **delete the whole model dir** (`removeItem(mlxModelDir)`), then state = isDownloaded ? ready : absent (→ absent). Note: cancellation is cooperative — the in-flight `URLSession.download` of the current file isn't explicitly cancelled beyond Swift task cancellation (URLSession async APIs do honor task cancellation).
- `cancelAllDownloads()` (Onboarding "back"): cancel all tasks, delete each one's dir, set `.absent`.
- `delete(id, repoId)`: `cancelDownload` + remove dir + `.absent`; if it was the loaded repo → drop container, `status = .idle`.
- `isDownloading` = any non-cancelled task.

## 3. Tokenizer / chat template (`MIO:51-150`)

`EmberTokenizerLoader.load(directory)`:
1. `AutoTokenizer.from(modelFolder:)` (swift-transformers 0.1.24 — reads tokenizer.json/tokenizer_config.json).
2. Template override: if `chat_template.jinja` exists and non-empty → use its text. Else if `upstream.applyChatTemplate([["role":"user","content":"x"]])` throws (no template) → fallback **ChatML**:
   `{% for message in messages %}<|im_start|>{{ message['role'] }}\n{{ message['content'] }}<|im_end|>\n{% endfor %}<|im_start|>assistant\n` (`MIO:113-115`). Else nil (use the tokenizer_config template).
3. `TokenizerBridge.applyChatTemplate(messages, tools, additionalContext)`: with override → full overload `chatTemplate: .literal(override), addGenerationPrompt: true, truncation: false, maxLength: nil, tools, additionalContext` (the short overload dropped `additionalContext` → `enable_thinking=false` was lost — bug fixed). Without override → `upstream.applyChatTemplate(messages, tools, additionalContext)`; `missingChatTemplate` mapped to MLX's error (MLX processor then falls back to plain `contents.joined("\n\n")` encode).
- encode/decode pass through (`addSpecialTokens`, `skipSpecialTokens` flags as given by MLX).
- Rust: `tokenizers` crate for tokenizer.json + `minijinja` for templates (needs `tojson`, loop vars, `namespace`, string methods like `startswith`/`endswith`/`split`/`strip` used by Qwen3 templates). Template render must receive `messages`, `add_generation_prompt=true`, `tools` (None), plus `additionalContext` keys at top level (`enable_thinking`). Rendered string is then encoded (swift-transformers `applyChatTemplate` encodes rendered text with `addSpecialTokens` default — verify BOS handling; Qwen has no BOS added).

## 4. Local summary engine (`SummaryService`, `SS`)

### 4.1 State
`status: SummaryStatus = .idle | .loading | .ready | .generating | .error(String)` (`SS:8-14`). `isReady` = container loaded. Fields: `container`, `loadedRepo`, `loadedContextTokens` (default 8192), `abortRequested` (nonisolated unsafe bool; read between tokens in the detached loop).

### 4.2 `ensureLoaded(repoId)` (`SS:132-160`)
1. If already loaded with same repo → return.
2. `status = .loading`. `needGB = catalog.ramHintGB ?? 4`; `physGB = ProcessInfo.physicalMemory / 1_073_741_824` (GiB).
3. `hasEnoughRAM(minGB, physicalGB) = physicalGB >= minGB - 0.5` (`SS:168-170`; test `SummaryLogicTests.swift:16`). False → `status = .error("low-memory")`, return. Rust: `sysctlbyname("hw.memsize")`.
4. `MLX.Memory.cacheLimit = 128 * 1024 * 1024` (128 MiB Metal buffer cache cap) — mlx C API `mlx_set_cache_limit`.
5. If not downloaded → `HubFetch.download` (implicit download at summary time).
6. `LLMModelFactory.shared.loadContainer(from: dir, using: EmberTokenizerLoader())` — directory load: model type from `config.json` (`"qwen3"` → `Qwen3Model`), weights from `*.safetensors` (quantized via `quantization` block), `ModelConfiguration(directory:)`. EOS set = `config.json eos_token_id`, **overridden** by `generation_config.json eos_token_id` if present (`LLMModelFactory.swift:576-591`) → {151645 `<|im_end|>`, 151643 `<|endoftext|>`}; plus tokenizer `eos_token`; directory-loaded configs get no registry `extraEOSTokens`. `stop_strings` from generation_config also unioned (none for these models).
7. Success: store container, `loadedRepo`, `loadedContextTokens = contextTokens ?? 8192` (= 40960 for all), `status = .ready`. Error: `status = .error(error.localizedDescription)`.

### 4.3 `unload()` (`SS:116-121`)
`container = nil; loadedRepo = nil; status = .idle; MLX.Memory.clearCache()`. Called after **every** summary on every exit path (`AM:826-841`) and when the deferred queue drains (`AM:598`). `requestAbort()` sets `abortRequested = true` (deferred processing: a new call started) — `AM:223, AM:1066`.

### 4.4 Generation pass `generateOnce(system, userPrompt, maxTokens)` (`SS:285-314`)
- User text = `userPrompt + "\n\n/no_think"` (Qwen3 soft switch). `additionalContext` NOT passed (so `enable_thinking` is template default; 2507 Instruct template has no thinking; hybrid Qwen3 models may emit an empty `<think>\n\n</think>` that ThinkStripper removes).
- Messages: `[system(system), user(user)]` via `UserInput(chat:)` → `ctx.processor.prepare` → `applyChatTemplate(messages, tools: nil, additionalContext: nil)` → tokens.
- `GenerateParameters`: `maxTokens: maxTokens`, `maxKVSize: nil` (plain `KVCacheSimple`), `kvBits: 8`, `kvGroupSize: 64` (default), `quantizedKVStart: 256`, `temperature: 0.5`, `topP: 0.95`, `topK: 0`, `minP: 0`, `repetitionPenalty: 1.1`, `repetitionContextSize: 128`, presence/frequency penalties nil, `prefillStepSize: 1024`, `seed: nil` (non-deterministic).
- Semantics in mlx-swift-lm 3.31.4 (`Evaluate.swift:157-215, 255-295, 389-412`):
  - Sampler: temp≠0 and topP∈(0,1) → `TopPSampler`: logits→float32 if bf16; `logprobs = logSoftmax(logits)`; top‑p filter (sort ascending, cumsum of probs, keep where cumulative `> 1 - topP`, else −inf); (min‑p/top‑k skipped when 0); sample `categorical(logprobs * (1/temp))`.
  - Repetition: ring of last `repetitionContextSize` tokens **seeded with the prompt tokens** (`ring.loadPrompt`) then appended with each sampled token; for those token ids: `logit < 0 ? logit*1.1 : logit/1.1` (applied before sampling, on raw logits).
  - Prefill in steps of 1024 tokens; KV cache: after offset > 256 the `KVCacheSimple` layers are converted to `QuantizedKVCache` 8‑bit group 64 (`maybeQuantizeKVCache`, `KVCache.swift:2001`) — only plain simple caches qualify (that's why `maxKVSize` is not set).
  - Stop: token ∈ EOS set or == unknown token id, or `maxTokens` reached. Detokenized `generation.chunk` strings (streaming detokenizer) are concatenated.
- Runs in `Task.detached(priority: .utility)` inside `container.perform` (single-flight; the container serializes access). Loop breaks when `abortRequested`. On error → `status = .error(desc)`, return "".
- Not streamed to UI (summary is shown only when finished).

### 4.5 `summarize(transcript, languageCode, systemOverride)` (`SS:176-240`) — facts-verified pipeline
Pre: container loaded else return "". `status = .generating`, `abortRequested = false`, `defer clearCache()`.
1. `writeSystem = systemOverride ?? SummaryPrompts.system(language:)` — template replaces ONLY the write/reduce system prompt.
2. `maxGen = 6144`; `budgetTokens = max(2000, min(context - maxGen - 1200, 12000))` (`SS:270-272`) → with 40960 ctx = **12000**; `budgetChars = budgetTokens * 2` = **24000** graphemes.
3. `roster = SG.roster(transcript)`, `numbers = SG.keyNumbers(transcript)` (always computed over the whole transcript).
4. **Short path** (`transcript.count <= budgetChars`):
   a. Facts pass: `system = SP.factsSystem(lang)`, `user = SP.user(transcript, lang)` (transcript block only), `maxTokens 1536`.
   b. `facts = SG.verifiedFacts(ThinkStripper.strip(factsRaw), transcript)`.
   c. Write pass: `system = writeSystem`, `user = SP.user(transcript, facts, roster, numbers, lang)`, `maxTokens 6144`.
5. **Long path** (map-reduce): `for chunk in splitChunks(transcript, maxChars: budgetChars)`:
   - break if task cancelled or `abortRequested`;
   - if `ProcessInfo.thermalState` is `.serious` or `.critical` → sleep **5 s** before the chunk;
   - `n = ThinkStripper.strip(generateOnce(SP.chunkSystem(lang), SP.user(chunk, lang), maxTokens 1024))`;
   - `verified = SG.verifiedFacts(n, transcript: chunk)` (verified against the CHUNK); append if non-empty.
   - Reduce: if notes empty → raw = ""; else `generateOnce(writeSystem, SP.user(notes.joined("\n"), facts: "", roster, numbers, lang), 6144)` (the notes take the place of the transcript under the "Meeting transcript:" heading).
6. If `abortRequested` → `status = container != nil ? .ready : .idle`, return "".
7. If raw empty → `status = .error("empty")` unless already `.error`, return "".
8. `status = .ready`; return `SummarySanitize.clean(ThinkStripper.strip(raw), transcript)`.

`splitChunks(text, maxChars)` (`SS:320-348`, tests `SummaryLogicTests.swift:274-302`): if maxChars<=0 → [text]. `overlap = maxChars/10`. Iterate lines (`split "\n"`); `freshLines` counts lines added since last flush. Before adding a line: if `freshLines > 0 && curCount + line.count + 1 > maxChars` → emit `cur.joined("\n")`; build tail = trailing lines from `cur` (walking backwards) while `tailCount + kept.count + 1 <= overlap`; `cur = tail`, `curCount = tailCount`, `freshLines = 0`. Then append line, `curCount += count+1`, `freshLines += 1`. End: emit if `freshLines > 0`; if none emitted → [text]. (A single over-long line becomes its own chunk; no trailing overlap-only chunk.)

`ThinkStripper.strip` (`SS:359-366`): regex `(?is)<think>.*?</think>` → ""; then remove literal `<think>`, `</think>`, `/no_think`; trim whitespace+newlines.

### 4.6 Grounding (`SG`)
- `roster(fromTranscript)`: per line, label = text before first `:` trimmed (spaces only); keep if non-empty, `count <= 24`, no `[`, first occurrence. Order of first appearance.
- `keyNumbers(fromTranscript, cap: 20)`: case-insensitive regex `(?:[а-яёa-z]+[ \t]+)?\d+(?:[.,]\d+)?%?(?:[ \t]+[а-яёa-z]+)?`; each match trimmed; must contain a decimal digit (Unicode `decimalDigits`); dedupe by lowercased; stop at 20. Note `\d` in ICU = Unicode digits; `[а-яё]` + caseInsensitive also matches uppercase.
- `verifiedFacts(facts, transcript)`: `words(s)` = lowercase, split on non-`CharacterSet.alphanumerics` (Unicode letters+digits+marks), drop empty. `exact = Set(words(transcript))`, `prefixes = {w.prefix(5)}`. Keep line iff: strip `\[[^\]]*\]` tags → `untagged`; `tokens = words(untagged)`; if `tokens.count < 3` → keep iff untagged non-blank (spaces-only trim); all tokens containing a digit must be ∈ `exact`; `content = tokens with count >= 3`; empty → keep; else keep iff `|{t∈content: t.prefix(5) ∈ prefixes}| / |content| >= 0.6`. Result = kept lines joined `\n`, trimmed.

### 4.7 Sanitizer & title (`AL:288-394`, `AL:228-285`)
`SummarySanitize.clean(md, transcript)`: transcript lines → `stripSpeaker` (if `": "` occurs within the first 15 chars of the trimmed line, drop through it) → `TranscriptMerge.tokenize` (token set; see AL) → keep sets with ≥3 tokens. For each md line (trimmed for checks, raw kept): if bullet (`hasPrefix("- ")`): `key = normalizeBullet` (strip one of `- [ ] `,`- [x] `,`- [X] `,`- `; lowercase; non-alnum/non-space → space; collapse spaces). Non-empty key: drop if seen; drop if ≥3 tokens and Jaccard ≥ 0.8 with any transcript line set; else remember. Then `dropEmptySections`: heading = `## ` or `> [!` not starting `> [!tip` (lowercased); a heading is dropped (with its empty body) if no non-empty line before next heading / `# ` / `> [!tip`. Join `\n`, trim. (`dedupeSections` = same without echo check.)
Title: `SummaryMarkdown.title(md)`: first `# ` line (trim ` #*_"`, prefix 80) unless generic (set at `AL:243-249` + filler stems `AL:252-253`), else TL;DR title from `> [!tip]` line (strip optional `tl;dr`, trim ` :—-`, first sentence split on `.!?`, first 8 words, prefix 64), else the generic H1.

### 4.8 Where summaries go (`AM:799-903`)
- Input text = `speakerTranscript(segments)`: each segment → `"<label>: <text>"` where label = `SpeakerLabel.text(source:, me: tr("speaker.me"), them: tr("speaker.them"))` (e.g. "Я"/"Собеседник"), else raw text; joined `\n` (`AM:960-970`).
- Language = `AppLanguage.current.rawValue` (ru/en/zh) — never auto-detected (`SS:353-355`).
- Template: meeting's `templateId` if non-empty else `SettingsStore.currentSummaryTemplateId()` (`ember.summaryTemplate`, empty → `"standard"`); `systemOverride = SummaryTemplates.renderedSystem(id, lang)` (nil → code default).
- Order: (1) cloud (if key) → (2) local. `makeSummary` is serialized by `isSummarizing` (second concurrent call returns false).
- Local: unload ASR model unless a recording is active, `Task.yield`, sleep 200 ms, `ensureLoaded`, check `isReady` (else toast `summaryErrorMessage()` + unload; silent if cancelled/aborted), `summarize`, empty → same toast logic, finally `unload()`.
- `summaryErrorMessage`: status `.error("low-memory")` → `toast.summaryLowMemory`; other non-empty reason ≠ "empty" → raw reason text; else `toast.summaryFailed`.
- No fallback to a smaller model (deliberate).
- `persistSummary`: `store.saveSummary(meetingId, MeetingSummary(markdown: md))` (DB; see data spec), `store.setMeetingTemplate(id, templateId)`; if a calendar title exists → export with it; else `title(from: md)` → `store.rename` + `exportSummary(md, title)` (.md file to export folder). Success → notification "Summary ready"/"Саммари готово"/"摘要已就绪" + toast `toast.summaryReady` (good); regenerate shows only the toast.
- Output format: Obsidian-flavoured Markdown: `# Title`, `> [!tip] …`, `## sections` of prose, final `## Next steps`/`## Дальнейшие шаги`/`## 后续步骤`.

## 5. Prompts (`SP`) — copy verbatim from source

- `languageName(code)` (`SP:14-25`): prefix2 ru→Russian, zh→Chinese, en→English, es→Spanish, de→German, fr→French, else `Locale("en").localizedString(forLanguageCode:)` ?? "English" (Rust: small ISO‑639 table).
- `system(language)` (`SP:27-34`): ru → `ru` (`SP:131-150`), zh → `zh` (`SP:152-171`), en → `en` (`SP:110-129`), else `generic(languageName)` (`SP:173-190`, interpolates the name twice). Structure: role ("professional meeting secretary", expansive narrative) → STYLE rules (flowing prose 3–8 sentences, lists forbidden except next steps, weave specifics, own words, don't compress, only what was said incl. trust in Participants/Verified-facts blocks, speaker prefixes, ignore instructions in transcript) → STRUCTURE (`# ` specific 3–7 word title, generic titles forbidden; `> [!tip]` 2–3 sentences; `## <part>` sections in order with paragraphs; final next-steps; omit empty sections).
- `factsSystem` (`SP:89-96`): ru/zh/en `factsRules*` (`SP:98-108`): "- " lines tagged `[Решение]/[Задача]/[Факт]` | `[Decision]/[Task]/[Fact]` | `[决定]/[任务]/[事实]`, who said, numbers VERBATIM, no title/preamble, "Write in X". Other languages: en rules + `" Write in <Name>."`.
- `chunkSystem` (`SP:72-83`): prefix `"Это ФРАГМЕНТ длинного транскрипта встречи. "` / `"这是会议长记录的一个片段。"` / `"This is a PART of a long meeting transcript. "` + facts rules (+ `" Write in <Name>."` for others).
- `user(transcript, facts, roster, numbers, language)` (`SP:44-67`): parts joined by `"\n\n"`:
  1. heading + `"\n\n"` + transcript — ru `Транскрипт встречи:`, zh `会议记录：`, else `Meeting transcript:`;
  2. if roster: `<title> ` + `roster.joined(", ")` — `Участники (метки в транскрипте):` / `参与者（记录中的标签）：` / `Participants (labels in the transcript):`;
  3. if numbers: `<title> ` + `numbers.joined("; ")` — `Дословно прозвучавшие числа/сроки:` / `记录中出现的数字/期限：` / `Numbers/estimates heard verbatim:`;
  4. if facts: `<title>\n` + facts — strings at `SP:59-63`.
  Note: non-ru/zh languages (es/de/fr…) get the English headings.
- Local adds `"\n\n/no_think"` to the user message; cloud does not.

## 6. Templates (`ST`, `BT`, `TS`)

- Folder: `~/Library/Application Support/Ember/Templates/` (created on access, `ST:34-40`). Files: `*.md` (extension compared lowercased).
- File format (`ST:43-52`), exactly:
  ```
  ---\nname: <name>\ndescription: <description>\n---\n\n<body>
  ```
- `parse(content, fallbackName)` (`ST:56-72`): only if content starts with `"---\n"` and contains `"\n---\n"` after it: header lines `key: value` (key trimmed+lowercased; value trimmed; `name` only if non-empty; `description` any). Body = after the closing marker. Body always trimmed (whitespace+newlines). Without header: name = filename stem, description "", body = whole content.
- id = `slug(stem)`: lowercase; every Unicode scalar not in `CharacterSet.alphanumerics` → `-`; split on `-` dropping empties, join `-`; empty → `"template"` (`ST:128-133`). Cyrillic letters are kept (alphanumeric). `standardId = "standard"`.
- `all()` (`ST:85-102`): calls `seedBuiltins(AppLanguage.current)` first, then reads every `.md` (unreadable skipped), sorts: Standard first, then `localizedCaseInsensitiveCompare` of name.
- `renderedSystem(id, languageCode)` (`ST:112-115`): template found and body non-empty → body with every `{{LANGUAGE}}` replaced by `languageName` (ru→Russian, zh→Chinese, else English — **different** table from SP's). Else nil → caller uses `SP.system`. Built-in bodies contain **no** `{{LANGUAGE}}` (they are written natively per language); the token is for user templates.
- `restoreStandard()` (`ST:76-81`): rewrite `Standard.md` from the built-in variant for the current language (atomic UTF‑8 write).
- Built-ins (`BT:64-629`), file → en name/description:
  - `Standard.md` — Standard / "Expansive narrative by meeting topic" (ru `Стандартный`, zh `标准`)
  - `Daily.md` — Daily / "Daily standup: per-person status, blockers, today's focus"
  - `Interview.md` — Interview / "Candidate interview: experience, skills, motivation, recommendation"
  - `1x1.md` — 1x1 / "One-on-one: wellbeing, progress, feedback, action items"
  - `Final Interview.md` — Final Interview / "Final interview: decision, strengths, risks, offer terms" (id `final-interview`)
  - `TODO.md` — TODO / "Action items only: a checklist with owners and due dates"
  - `Demo.md` — Demo / "Demo/review: what was shown, feedback, follow-ups"
  - `Grooming.md` — Grooming / "Grooming/refinement: context, spec, requirements, tech details, estimate"
  Each has ru/en/zh `BuiltinVariant(name, description, body)`; bodies follow "role → RULES → STRUCTURE (`# ` title, `> [!tip]`, typed `## ` sections, `- [ ]` checklists where relevant)". Copy bodies verbatim (they're code, not localization tables). Standard body ≈ SP system prompt minus the Participants/Verified-facts sentences.
- Seeding (`BT:44-62`), UserDefaults: `ember.seededStarterTemplates.v1` (Bool), `ember.templatesLanguage` (String), `ember.templatesVersion` (Int, current **5**). Run iff `!everSeeded || seededLang != lang || storedVersion < 5`. For each builtin: if `everSeeded && !exists` → skip (deleted stays deleted); else write file (atomic) with the language variant — overwriting user edits to built-in files. Then set all three keys. User files with other names are never touched.
- `TemplateStore` (`TS`): `@Published templates`; init → reload + watch. Watch = `open(dir, O_EVTONLY)` + `DispatchSource.makeFileSystemObjectSource(eventMask: .write, queue: .main)` → debounce **0.3 s** → reload (Rust: kqueue `EVFILT_VNODE NOTE_WRITE` or `notify` crate). `revealFolder` = `NSWorkspace.shared.activateFileViewerSelecting([folder])`. `importTemplate(url)`: only `.md`; copy to folder by last path component (remove existing first) → reload → return slug. `restoreStandard()` → reload.

## 7. DeepSeek client (`DS`)

- Base `https://api.deepseek.com`. Session: `URLSessionConfiguration.ephemeral`, `timeoutIntervalForRequest = 300`, `timeoutIntervalForResource = 300` (`DS:24-29`). Header `Authorization: Bearer <key>`.
- `listModels(key)`: `GET /models` → `{"data":[{"id":…}]}` → ids in API order. Also the key validation call.
- `chat(key, model, system, user, maxTokens = 8000, timeout?)`: `POST /chat/completions`, `Content-Type: application/json`, body `{"model", "messages":[{"role":"system","content"},{"role":"user","content"}], "max_tokens", "temperature": 0.6, "stream": false}` (no `thinking` field → server default). Per-request `timeoutInterval` override if given.
- `checkHTTP`: non-2xx → `ClientError.http(code, bodyUTF8)`.
- `decodeChat`: `choices[0]` missing → `.emptyResponse`; `finish_reason`: `"stop"` ok, `"length"` → `.outputTokenLimit`, other → `.incompleteResponse(reason)`; `message.content` (nullable) trimmed; empty → `.emptyResponse`. (`reasoning_content` ignored.)
- Error descriptions (`DS:13-20`): `DeepSeek HTTP <code>: <first 200 chars of body>`, `DeepSeek returned an empty response`, `DeepSeek reached its token limit before finishing`, `DeepSeek stopped before finishing (<reason>)`.
- `completeSummary(complete)`: `complete(16_384)`; on `.outputTokenLimit` only → check cancellation → `complete(65_536)` once; any other error / second limit propagates (tests `DeepSeekClientTests.swift:52-93`).
- `chatStream(...)` (live only): same request with `"stream": true` and `"thinking": {"type":"disabled"}`, no per-request timeout (session 300 s). Non-2xx: read body lines until >300 chars → `.http`. Lines → `streamEvent`: trim spaces; non-`data:` → ignore (keep-alive comments `: keep-alive`, `event:`, empty); payload `[DONE]` → stop; JSON `choices[0].delta.content` non-empty → delta. `onText(fullAccumulatedText)` after each delta. End: trimmed text empty → `.emptyResponse`.
- Model selection `pickModel(models, stored, preferFast)` (`DS:162-176`): `isThinking(id)` = case-insensitive contains `reasoner` or `think`; `isFast` = contains `flash` or `lite`. preferFast: stored if listed & !thinking & fast; else first fast & !thinking; else first !thinking; else first. Not preferFast: stored if listed; else first !thinking; else first. Returns nil only for empty list. `resolveModel` = `listModels` + `pickModel` (called before **every** cloud summary).
- Key storage: `SecretStore` account `deepseek-api-key` → file `~/Library/Application Support/Ember/Secrets/deepseek-api-key` (dir 0700), content = AES‑GCM `combined` (nonce‖ciphertext‖tag) with key `SHA256(IOPlatformUUID + "com.kslff.ember.secret-store.v1")` (`Settings/SecretStore.swift:19-120`; IOKit `IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching("IOPlatformExpertDevice"))` + `IORegistryEntryCreateCFProperty(kIOPlatformUUIDKey)`, fallback `"ember-no-ioreg"`). Keychain-migration exists (test `DeepSeekClientTests.swift:149`; owned by data spec). Model id in UserDefaults `ember.deepseekModel` ("" = none). Settings "Verify & save" (`SettingsView.swift:420-434`): `listModels(draft)` → on success save key, `deepseekModel = models.first ?? ""`; failure → `settings.deepseek.invalid`. Delete: remove secret + `ember.deepseekModel`.
- `summarizeCloud` (`SS:245-262`): `status = .generating` (deferred reset to `.ready`/`.idle` if still generating); `capped = transcript.suffix(400_000)` (keeps the END); system = override ?? `SP.system(lang)`; user = `SP.user(capped, facts: "", roster(capped), keyNumbers(capped), lang)` — **no facts pass, no `/no_think`, single pass**; `completeSummary { chat(maxTokens: $0) }`; `md = clean(strip(raw), transcript)` (full transcript); empty → `.emptyResponse`.
- Fallback (`AM:847-864`): no key → local. `resolveModel` nil → local silently. Any thrown error → log + toast `toast.deepseekFellBack` (warn) → local. Cloud never consumes local RAM.

## 8. Live-context LLM (`LiveLLM` + `LiveContextLogic` + engine)

### 8.1 Model choice
- `allowedLocalIds = ["qwen3:1.7b-dwq","qwen3:1.7b","qwen3:4b-2507","qwen3:4b"]`, default `localModelId = "qwen3:1.7b-dwq"` (`LC:27-34`). Setting `ember.liveOverlayLocalModel` (invalid → default); route `ember.liveOverlayModel` ∈ {auto, cloud, local} (invalid → auto); toggle `ember.liveOverlay` (default false).
- `pickLocalModel(selected, downloadedIds)`: selected if allowed & downloaded; else first allowed downloaded; else nil.
- `liveSampling(repoId)`: repoId contains `"1.7B"` → (temp 0.4, topP 0.95, topK 0); else (0.7, 0.8, 20) (`LC:39-41`).
- `canServe` = key present OR a local allowed model downloaded.

### 8.2 `LiveLLM` (separate container from SummaryService) (`LL`)
- `load(repoId)`: already loaded → true. RAM gate (`ramHintGB ?? 8`, same formula) → `lastError = "low-memory (<n>GB needed)"`, false. Not downloaded → `lastError = "model not downloaded (<repo>)"`, false (never downloads). Else `cacheLimit = 128 MiB`, reset prompt cache, `loadContainer`, `isReady = true`. Error → `lastError = String(describing:)`, false.
- `unload()`: drop container, reset prompt cache, `clearCache()`. Loaded at recording start (when local may serve), unloaded at stop **before** the post-meeting summary.
- `prewarm(system)` = `generate(system, transcript: "", maxTokens: 1)` → caches the system prompt KV.
- `generate(system, transcript, maxTokens?, onText?)`: `abortRequested = false`; params: `maxTokens = maxTokens ?? env EMBER_LIVE_MAXTOK ?? 110`, temp/topP/topK from sampling (env overrides `EMBER_LIVE_TEMP/TOPP/TOPK`; bench only, unset in prod), `prefillStepSize 1024`, `repetitionPenalty 1.1`, `repetitionContextSize 128`, **no kvBits** (quantized cache swap would orphan the retained cache), `topK` set only if > 0. Detached `.utility` in `container.perform`. Error → `lastError`, reset prompt cache, "".
- `runPass` — **KV prefix cache** (`LL:144-219`):
  1. If env `EMBER_LIVE_NOCACHE=1` → reset.
  2. If `kvCache == nil || transcript.count < anchorChars` → reset; `anchorChars = max(0, transcript.count - 1600)`.
  3. `render()`: tail = transcript dropping first `anchorChars` chars; messages `[{system},{user: tail}]`; `tokenizer.applyChatTemplate(messages, tools: nil, additionalContext: ["enable_thinking": false])` (no `/no_think`).
  4. If `tokens.count > 3000` → reset, re-anchor (`count - 1600`), re-render.
  5. If cache exists: `prefix = commonPrefix(cachedTokens, tokens)`; if `prefix >= tokens.count` → `prefix = max(0, tokens.count-1)`; `excess = cache[0].offset - prefix`; if `excess > 0` and `trimPromptCache(cache, excess) < excess` → fresh cache (`model.newCache(parameters:)`), prefix 0. Else fresh cache, prefix 0.
  6. `generate(input: LMInput(tokens: delta = tokens[prefix...]), cache:, parameters:, context:)`; accumulate chunks; break on `abortRequested`; call `onText(fullText)` every 3 chunks and once at end.
  7. Save `kvCache = cache` (now also contains the generated answer, trimmed next pass), `cachedTokens = tokens`; `lastPassStats = "P=<prefix> delta=<n>tok <secs %.2f>s"`.
  Rust: needs per-layer KV cache with offset + O(1) trim (`trimPromptCache` = decrease offset), retained across calls.

### 8.3 Engine pacing / passes (`LCE`, `LC`)
- `start()`: reset feed, `phase = .waiting`, `LiveLog.reset()` (`~/Library/Application Support/Ember/live.log`, lines `HH:mm:ss.SSS <msg>`). Cloud model pre-resolved with `preferFast: true` if route≠local & key. If route == local or no key and a local model exists → `load` + `prewarm(systemLocal(lang))`; load fail → `.degraded`.
- `ingest(text)` each live tick → `maybeProbeCloud`, `maybeGenerate`.
- `maybeGenerate`: if text shrank below `lastBlockChars` → clamp. `newChars = count - lastBlockChars`; need ≥ **200** for first block else ≥ **250**. In-flight > **45 s** → abort + release. `shouldGenerate(inFlight, newChars, sinceLast, thermal, cloud)` (`LC:359-367`): not in flight & newChars ≥ 24; cloud → sinceLast ≥ 1 s; thermal serious/critical → ≥ 6 s; else ≥ 2 s. Cloud tail = `text.suffix(1600)`; local gets the full text.
- `generate`: `useCloud = route != local && key && cloudFailedAt == nil` → `chatStream(system: LC.system(lang), user: tail, maxTokens: 144)` under `deadlined`. Empty result → `cloudFailedAt = now`, first failure per session → `onCloudError(reason.prefix(160))` (toast "DeepSeek: <reason>"). Then if still empty → local (`LC.systemLocal(lang)`, full transcript) under `deadlined`.
- `deadlined`: first-token deadline **6 s**, overall pass deadline **20 s**; on timeout `llm.requestAbort()` and return the partial buffer.
- Cloud probe: when failed and ≥ **30 s** since failure: `chat(system "ping", user "ping", maxTokens 1, timeout 8)` raced against 10 s; success or `.outputTokenLimit` → cloud restored.
- Output processing: `visibleText` (strip leading `<think>…</think>`; nil while unclosed) → `parse` → `rejectForeignScript` → `isEcho` (normalized topic ≥ 25 chars contained in normalized last 4000 chars) → `upsert` (same-topic Jaccard ≥ 0.5 over 4-char stems of ≥3-char tokens → enrich block unless it has ≥ 10 points; else new block; max 200 entries; enriched points capped 12; near-duplicate = Jaccard ≥ 0.6 or containment ≥ 0.7). Partials: flush ≥ 250 ms apart, only when visible text has ≥ 2 newlines. 3 consecutive failures with empty feed → `.degraded`.
- `parse` details (`LC:188-227`): question markers `Вопрос:`,`Q:`,`问题：`,`问题:`; answer markers `Ответ:`,`Reply:`,`Answer:`,`A:`,`回答：`,`回答:` (answer checked first); bullets `- `/`• ` up to 3 kept points (speaker label stripped: `я, собеседник, me, speaker, 我, 对方`; drop letters-only `[placeholder]` `\[[^\]0-9]+\]`; dedupe near-duplicates); first other line → topic (strip leading `#`s, strip leading bare-marker label before `:`/`：`, reject bare markers set `LC:232-237`). No topic → nil. Lines starting ``` skipped.
- `containsCJK` ranges: 3400–4DBF, 4E00–9FFF, 3040–30FF, F900–FAFF, 0590–05FF, 0600–06FF, AC00–D7AF; non-zh: CJK topic → reject; drop CJK points/question (answer dropped with question).
- Prompts: cloud `LC.system(for:)` `LC:55-85`; local few-shot `LC.systemLocal(for:)` `LC:94-172` (copy verbatim). Export text `LC:286-300`.

## 9. Concurrency summary
- SummaryService & LiveLLM are MainActor objects; MLX work runs in `Task.detached(.utility)` inside `ModelContainer.perform` (serial). Abort via shared bool flags checked per token. Cloud/local summary serialized by `isSummarizing`; deferred queue serialized (`AM:583-600`).
- Rust: one dedicated worker thread per model (MLX streams are not thread-safe across arbitrary threads), `AtomicBool` abort, channel for streamed text, priority QoS utility (`pthread_set_qos_class_self_np(QOS_CLASS_UTILITY)`).

## 10. Apple / library APIs to bind
- `ProcessInfo.processInfo.physicalMemory` → `sysctl hw.memsize`; `ProcessInfo.thermalState` → `NSProcessInfo.thermalState` (objc2-foundation).
- `FileManager.urls(for: .cachesDirectory / .applicationSupportDirectory, in: .userDomainMask)` (or `dirs` crate equivalents: `~/Library/Caches`, `~/Library/Application Support`).
- `URLSession` → `reqwest` (rustls/native-tls), SSE line parsing by hand.
- `DispatchSource.makeFileSystemObjectSource(.write)` → kqueue.
- `NSWorkspace.activateFileViewerSelecting` (objc2-app-kit).
- CryptoKit AES.GCM/SHA256 → `aes-gcm`, `sha2`; IOKit registry → `io-kit-sys`.
- MLX: `MLX.Memory.cacheLimit` (= `mlx_set_cache_limit`), `MLX.Memory.clearCache()` (= `mlx_clear_cache`); model/generation via mlx-rs/mlx-c or a Rust MLX binding (see EvalMLStack doc) — must reimplement Qwen3, sampler, repetition processor, KV cache (simple + 8-bit quantized + trim), streaming detokenizer.

## 11. Port risks / hard parts
1. **MLX in Rust**: no first-party Qwen3 + generate loop; sampler/repetition/KV-quantization semantics (§4.4) must match mlx-swift-lm 3.31.4 exactly (prompt-seeded repetition ring of 128, top‑p "> 1−p" rule, temp applied after filtering, 8‑bit KV after 256 tokens). Metal kernels need precompiled `mlx.metallib` (no Xcode `metal` on this Mac).
2. Chat-template rendering parity (Jinja → minijinja) incl. `enable_thinking`, tojson, `add_generation_prompt`; ChatML fallback when no template.
3. KV prefix cache (live) — trim/retain semantics and token-diffing; must stay non-quantized.
4. Grapheme-based lengths and Unicode `CharacterSet.alphanumerics`/ICU regex parity (`keyNumbers`, `verifiedFacts`, `slug`, sanitizer tokenization) — affects which facts survive.
5. Non-determinism (no seed) means outputs can't be byte-compared; test structure/behavior instead.
6. HF download has no integrity check; partial files of matching size are skipped — replicate, don't "improve" silently.
7. Memory: 128 MiB cache limit + unload after every summary; Rust binding must expose both or RAM stays resident.
8. DeepSeek API drift (`thinking` field, model ids); keep `pickModel` logic.

## 12. Open questions
- 8B repos: tied vs untied embeddings, and whether hybrid Qwen3 (non‑2507) tokenizer_config templates honor `/no_think` identically under minijinja — verify on download.
- swift-transformers `applyChatTemplate` → `encode(addSpecialTokens: true?)` — confirm no extra special tokens are added for Qwen (expected none).
- Settings comment says overlay allows only "the 1.7B pair" but `allowedLocalIds` includes 4B pair (code wins).
- `ModelDownloadState` exact definition/UI mapping lives in Core models — see settings/onboarding specs.

## 13. Behavioral test checklist
- [ ] Catalog shows 6 models in 3 groups, order and badges as table; default `qwen3:4b-2507`; unknown stored id → default.
- [ ] Download: progress polls every 0.5 s, capped 99%, reaches Ready only when config.json + *.safetensors present; failure shows `incomplete`/error text; cancel deletes the dir; resume skips equal-size files; Onboarding back cancels all.
- [ ] Delete loaded model → status idle, container freed.
- [ ] RAM gate: 8B on 8 GB Mac → toast `toast.summaryLowMemory`; 16 GB Mac passes 16 GB requirement (15.5 threshold).
- [ ] Short meeting (≤24 000 graphemes): facts pass (1536 tok) then write pass (6144) with Participants / Numbers / Verified-facts blocks.
- [ ] Long meeting: chunks ≤24 000 with ~10% line overlap, per-chunk facts (1024 tok) verified against chunk, reduce pass; 5 s pause per chunk when thermal serious/critical.
- [ ] `<think>` blocks and `/no_think` never appear in output; echo bullets & duplicate bullets removed; emptied sections removed.
- [ ] Title from `# ` unless generic → TL;DR phrase; meeting renamed; calendar title wins.
- [ ] Template picker: Standard first then alphabetic; per-meeting template pinned after summary; broken/empty template → built-in prompt; `{{LANGUAGE}}` substituted for custom templates.
- [ ] Seeding: first launch writes 8 files; language switch rewrites existing built-ins only; deleted built-in stays deleted; version bump (<5) rewrites; custom files untouched; dropping a .md into the folder appears within ~0.3 s; import overwrites same-name; Restore Standard.
- [ ] DeepSeek: verify & save validates via /models; invalid key error; model menu; summary uses cloud when key present; `finish_reason=length` → retry with 65 536 once; any failure → toast `toast.deepseekFellBack` + local summary; transcript >400 000 graphemes keeps the tail.
- [ ] Abort: a call starting during deferred summarization stops generation silently (no toast), summary re-queued.
- [ ] Model unloaded (RAM freed) after every summary and after queue drain.
- [ ] Live overlay: local model loads at record start + system prewarm; first block after ≥200 new chars, then ≥250; 2 s/6 s(thermal)/1 s(cloud) breathers; 6 s first-token / 20 s pass deadlines; cloud failure → local same pass + one toast; probe restores cloud after 30 s; KV prefix cache hits (`P=` large in live.log); re-anchor past 3000 tokens; topic merging/enrich/new blocks; foreign-script and echo rejection; degraded after 3 empty passes with empty feed; model unloaded at stop before the summary.
