# ember-summary — porting notes

## Sources
SummaryService.swift, SummaryPrompts.swift, DeepSeekClient.swift, LiveLLM.swift (Services/Summary),
Core/Summary/LiveContext.swift, App/LiveContextEngine.swift (engine + LiveLog, no SwiftUI).
Prompt texts: `gen/gen_prompts.py` → `src/prompts_gen.rs` (re-run after any Swift prompt change).

## Quirks kept as-is
- Template override replaces only the write/reduce system prompt; facts/chunk passes keep code prompts.
- Long path: facts per chunk verified against the CHUNK; reduce pass puts notes under the "Meeting transcript:" heading.
- Cloud path: no facts pass, no `/no_think`, transcript `suffix(400_000)` (keeps the END), sanitizer over the FULL transcript.
- `ensure_loaded` RAM default 4 GB for unknown repos, LiveLLM default 8 GB (both as Swift).
- `summarize` status after abort: Ready if a container is loaded else Idle; empty → Error("empty") unless already Error.
- Live: cloud never retried within a content pass; background 1-token probe every 30 s (8 s request timeout raced against 10 s).
- `live_sampling` keys on `repoId.contains("1.7B")`; prefix cache uses NO kv quantization.
- Non-2xx stream body: lines concatenated without separators until > 300 chars (as Swift).
- Non-ru/zh languages get English user-prompt headings.

## Deviations (unavoidable / structural)
- Swift `async` + MainActor → blocking methods on worker threads + event callbacks (ARCHITECTURE §4.1).
- `DeepSeekClient` is a value with a base URL (Swift: static enum) — only so tests can hit a local mock server. `Default` == production.
- `LiveContextEngine` settings readers are injectable (`LiveSettings`); `Default` reads SettingsStore + SecretStore exactly like Swift.
- Swift task cancellation of the cloud stream → `CancelToken` cancelled by the watchdog.
- `LiveContextEntry.id` is a u64 counter instead of a UUID (identity only).
- `languageName` fallback (`Locale("en").localizedString(forLanguageCode:)`) → ISO-639-1 table; unreachable with the 3 app languages.
- `ThinkStripper` is ember-llm's `think_stripper` (re-exported).
- `localModelId`/`allowedLocalIds` live in ember-core (`live_context_ids`) because SettingsStore needs them; re-exported here.
- `load_from_dir` / `LiveLLM::load_dir`: lab/bench entry points to load a COPY of a model (not in Swift).
- Grapheme counts via unicode-segmentation; `CharacterSet.alphanumerics` = `char::is_alphanumeric || combining mark`.

## Threading / cancellation model (structural deviations, same observable behavior)
- Generation runs on the calling worker thread inside `ModelContainer::perform`, wrapped in `ember_llm::memory::with_utility_qos` (QOS_CLASS_UTILITY, prior QoS restored) (Swift: `Task.detached(priority: .utility)`).
- Swift task cancellation → explicit `CancelToken` on `list_models`/`chat`/`resolve_model`/`summarize_cloud`/`ensure_loaded` (HTTP via `send_cancellable`; `complete_summary` checks it before the 65 536 retry; the token reaches the hub download).
- Live watchdog (`deadlined`): on timeout cancels the stream + `LiveLLM::request_abort`, then WAITS for the pass thread like Swift's task group — `in_flight` stays held and the cloud error text written by the cancelled pass is visible before the first-failure toast/log.
- `upsert` re-checks `pass == pass_id` under the state lock (Swift: MainActor serialization).
- LiveLLM's prompt-cache state is taken out of its mutex for the pass and written back only if no reset/unload happened (epoch), so `unload()`/`stop()` never wait on generation.
- Download progress check+write is one locked step (Swift: one MainActor hop).
- Transport errors show the system description only; JSON decode failures show Swift's "The data couldn’t be read because it isn’t in the correct format."

## Tests ported
DeepSeekClientTests (decode/retry/stream/pickModel; SecretStore round-trip + keychain migration belong to ember-store),
LiveContextTests (all 22), SummaryLogicTests splitChunks/budget/RAM parts, plus pipeline tests with a fake generator
and DeepSeek mock-server tests (`tests/deepseek_mock.rs`).
