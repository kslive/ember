# ember-llm / ember-mlx — porting notes (T14)

Source: mlx-swift-lm 3.31.4 (`bd4b743`), mlx-swift 0.31.6 (MLX `ce45c52`, mlx-c `0726ca9`), Ember `Services/Summary/ModelIO.swift`.

## Quirks kept as-is
- Prefill = mlx-swift-lm 3.31.4 `LLMModel.prepare`: chunks of `prefill_step_size` with `asyncEval(cache)`, one `eval`, then **all remaining tokens** in one step (no `clearCache` between chunks — the research doc's "clearCache" was from an older version).
- Logits are computed for every position and the last row is sliced (Swift `logits[0..., -1, 0...]`), not "slice before norm".
- `TokenIterator.next` computes step N+1 before returning token N; the cache therefore also contains the stop token / one extra step (matters for the live prefix cache).
- Repetition ring is seeded with the *input* tokens of that call (for live: only the delta).
- `quantizedScaledDotProductAttention` masks with `Float.leastNormalMagnitude` (tiny positive, not -inf), softmax `precise: false`; scalars promote bf16 → f32 exactly like mlx-swift 0-d arrays.
- `maybeQuantizeKVCache`: if any simple cache has `offset > quantizedKVStart`, all are converted (Swift slices to offset before quantizing).
- `NaiveStreamingDetokenizer`: grapheme-based; `"\r\n"` does not reset the segment (Swift `hasSuffix` is Character-based). Negative suffix (Swift trap) saturates to 0.
- `ToolCallProcessor(.json)` ported (Qwen3 infers `.json`): `<tool_call>…</tool_call>` and bare leading JSON tool objects are diverted; a chunk ending in a partial `<tool…` tag drops the text before `<` (Swift returns nil with the local leading token).
- Chat template: swift Jinja and minijinja both drop the template's final `\n` (ChatML fallback ends in `assistant`). Template context = messages, add_generation_prompt, additionalContext, then tokenizer_config special tokens (which override). Known divergence `".\r\n"` tokenization (research §2.6).
- EOS = config.json ids **replaced** by generation_config.json ids, + tokenizer eos; unknown token stops too.
- HubFetch: no status check on the listing, exact 200 for files, equal-size skip, no checksums. Errors carry Swift's localizedDescription only (`BadServerResponse` → "The operation couldn’t be completed. (NSURLErrorDomain error -1011.)").

## Deviations (unavoidable / deliberate)
- Process-wide MLX lock (`ember_mlx::exclusive`) in `load`/`perform`: MLX crashes on concurrent use from two threads (observed SIGSEGV in parallel tests). Swift only relied on never doing it.
- Not ported (Ember never uses them): RotatingKVCache/`maxKVSize`, presence/frequency penalties, `kvScheme`, scaled RoPE variants (`rope_scaling` non-null → Config error), speculative decoding.
- Abort is checked at the top of each loop iteration (Swift: Task cancellation after Ember breaks its `for await`).
- Unseeded RNG seed = `clock_gettime_nsec_np(CLOCK_UPTIME_RAW)` (= `DispatchTime.now().uptimeNanoseconds`).

## Build
`rust/scripts/build-mlx.sh` (pinned tarballs + sha256, 4 patches in `rust/vendor/mlx-patches/`, metallib checked against `resources/mlx/SHA256SUMS`, stamp-based idempotence). ember-mlx also links `libclang_rt.osx.a` (`___isPlatformVersionAtLeast`).
