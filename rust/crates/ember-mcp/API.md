# ember-mcp — MCP server over the user's meetings (owner: EmberMCP)

Binary `ember-mcp`, shipped as `<Ember.app>/Contents/MacOS/ember-mcp` (`scripts/build-app.sh`,
same signature, universal with `--universal`). MCP over **stdio**, newline-delimited JSON-RPC 2.0.
Read-only, local, no network. Depends on `ember-platform` (flavor, paths, defaults), `ember-core`
(models, `settings::keys::AGENT_ACCESS`), `ember-store` (`MeetingStore::{meeting,segment,summary}_row`).

```
ember-mcp [--db PATH]     # default: <Application Support>/<Ember|Ember RS>/ember.sqlite
ember-mcp --version | --help
```

## Flavor, data, privacy
- Flavor = the enclosing bundle's id (`com.kslff.ember` → Ember, `com.kslff.ember.rs` → Ember RS);
  outside a bundle the compile-time flavor (`--features prod`).
- `ember.agentAccess` (Bool, default false; Settings → Integrations → «Доступ агентов к встречам»)
  is read from the app's defaults domain (`EMBER_DEFAULTS_SUITE` in tests) on **every** `tools/call`.
  Off → `isError: true` result telling the user where to enable it. `tools/list` always works.
- Database access (`db.rs`): never a lock on Ember's rollback-journal DB (Ember = GRDB defaults,
  busy timeout 0: any reader SHARED lock would make the app's COMMIT fail silently). Reads open
  `file:…?immutable=1` + `SQLITE_OPEN_READ_ONLY` + `query_only`, bracketed by the header change
  counter and the live-`-journal` check; a read that overlapped a commit is discarded and retried
  (≤ 5 s, then "busy, retry"). WAL databases: `mode=ro` (WAL readers never block writers).

## Protocol (dual-era)
- Modern `2026-07-28`: stateless; `_meta["io.modelcontextprotocol/protocolVersion"]` per request,
  `server/discover`, results carry `resultType: "complete"` and `_meta[…/serverInfo]`;
  `tools/list` / `server/discover` carry `ttlMs: 3600000`, `cacheScope: "private"`. Unknown version →
  `-32022` with `data.supported` / `data.requested`.
- Legacy `2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`: `initialize` (unknown version →
  `2025-11-25`), `notifications/initialized`, `ping`. Requests without `_meta` version before
  `initialize` are served as modern (handy for hand-typed probes).
- Errors: `-32700` parse, `-32600` invalid request (non-object/batch, bad `jsonrpc`, bad id),
  `-32601` unknown method (no resources/prompts/logging), `-32602` unknown tool / bad `params` /
  non-object `arguments`. Bad argument *values* → tool result `isError: true` (model can retry).

## Tools (fixed order; all `readOnlyHint`, `openWorldHint: false`)
Times are local (`Fri 2026-12-11 14:31`); `at` / `[mm:ss]` = offset from the meeting start;
speakers `[Я]` = the user (microphone), `[С]` = other participants (system audio), `[?]` = unknown.
Date args: `YYYY-MM-DD`, `YYYY-MM`, `YYYY-MM-DD HH:MM[:SS]` (optional `Z`/`±HH:MM`), `today`,
`yesterday`; a day/month in `to` is inclusive. Meeting ids: full UUID or a unique ≥6-char prefix.

| tool | args | result |
|---|---|---|
| `list_meetings` | `from`, `to`, `days`, `title`, `limit` (20, ≤200), `offset` | JSON `{total, offset, timezone, meetings:[{id,title,start,duration,segments,summary,gist}], next_offset?}` newest first; `gist` = the summary's `> [!tip]` paragraph |
| `search_meetings` | `query` (words / `"phrases"`), `match` (`all`\|`any`), `in` (`all`\|`transcript`\|`summary`\|`title`), `speaker` (`me`\|`them` → transcript only), `meeting_id`, `from`, `to`, `days`, `limit` (20, ≤100), `offset` | JSON `{query,total_hits,meetings_matched,hits:[{meeting_id,title,meeting_start,where,at?,time?,speaker?,section?,text}],next_offset?,meetings?,hint?}`; case-insensitive, ё=е, substring (stems) |
| `get_meeting` | `id` | JSON `{id,title,start,end,duration,segments,transcript_chars,speakers:{Я:{segments,talk_time},С:…},speaker_legend,template?,summary:{markdown,edited_by_user,tldr?,decisions?}\|null}` |
| `get_transcript` | `id`, `from`/`to` (s, `mm:ss`, `h:mm:ss`), `speaker`, `limit` (500, ≤5000), `offset` | text: header + `[mm:ss] [Я] text` lines; ≤40 000 chars per page; trailing `next_offset: N` |
| `meeting_stats` | `from`, `to`, `days` | JSON `{meetings,with_summary,recorded,recorded_hours,average,first,last,talk_share_percent,by_month,by_weekday}` |

JSON results are sent both as a text block and as `structuredContent` (identical).

## Tests
`cargo test -p ember-mcp`: unit (dates, query/snippets, URI), `tests/protocol.rs` (conformance of the
spawned binary, both eras, errors, access switch live, tool behaviour on a synthetic DB written by
`MeetingStore`, and on a copy of a real DB: `EMBER_MCP_TEST_DB` or the lab backup), `tests/readonly.rs`
(DB byte-for-byte + mtime + no side files; a plain reader lock DOES break app writes; app writes at
~150 commits/s through `MeetingStore` while the server reads: 0 lost writes, 0 torn reads; WAL).
