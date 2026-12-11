//! MCP over stdio: newline-delimited JSON-RPC 2.0, dual-era (MCP spec "Versioning: Backward
//! Compatibility"):
//!
//! * modern `2026-07-28` — stateless; every request carries
//!   `_meta["io.modelcontextprotocol/protocolVersion"]`; `server/discover`; results carry
//!   `resultType` and `_meta["io.modelcontextprotocol/serverInfo"]`; list results carry
//!   `ttlMs` / `cacheScope`; an unknown version gets `UnsupportedProtocolVersionError` (-32022);
//! * legacy `2025-11-25` / `2025-06-18` / `2025-03-26` / `2024-11-05` — `initialize` handshake,
//!   then plain results.
//!
//! The server is synchronous: one request at a time, in order (all tools are fast local reads).

use std::io::{BufRead, Write};

use serde_json::{Map, Value, json};

use crate::db::Db;
use crate::tools;

pub const MODERN_VERSIONS: &[&str] = &["2026-07-28"];
pub const LEGACY_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

const META_VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const META_SERVER_INFO: &str = "io.modelcontextprotocol/serverInfo";

pub const PARSE_ERROR: i64 = -32700;
pub const INVALID_REQUEST: i64 = -32600;
pub const METHOD_NOT_FOUND: i64 = -32601;
pub const INVALID_PARAMS: i64 = -32602;
pub const UNSUPPORTED_PROTOCOL_VERSION: i64 = -32022;

const INSTRUCTIONS: &str = "Ember: the user's recorded meetings (local, read-only). Transcripts tag speakers [Я] = the user (microphone) and [С] = other participants (system audio); times are local, `at` / [mm:ss] are offsets from the meeting start. Typical flow: list_meetings or search_meetings → get_meeting (summary) → get_transcript (details, paged). Quote meeting titles, dates and times when you answer.";

/// Whether the user allowed agents to read meetings (re-checked on every tool call).
pub type AccessCheck = Box<dyn Fn() -> bool>;

pub struct Server {
    db: Db,
    access: AccessCheck,
    /// Version agreed by a legacy `initialize`, if the client used one.
    legacy: Option<String>,
}

fn all_versions() -> Vec<&'static str> {
    MODERN_VERSIONS.iter().chain(LEGACY_VERSIONS).copied().collect()
}

fn server_info() -> Value {
    json!({"name": "ember", "title": "Ember meetings", "version": env!("CARGO_PKG_VERSION")})
}

fn error(id: Value, code: i64, message: &str, data: Option<Value>) -> Value {
    let mut e = json!({"code": code, "message": message});
    if let Some(d) = data {
        e["data"] = d;
    }
    json!({"jsonrpc": "2.0", "id": id, "error": e})
}

/// The message shown to the model when access is off.
pub const ACCESS_OFF: &str = "Agent access to Ember meetings is turned off, so nothing was read. Ask the user to enable it in Ember → Settings → Integrations → “Agent access to meetings” (in Russian UI: Настройки → Интеграции → «Доступ агентов к встречам»), then retry.";

enum Era {
    Modern,
    Legacy,
}

impl Server {
    pub fn new(db: Db, access: AccessCheck) -> Server {
        Server { db, access, legacy: None }
    }

    /// Serves `input` until EOF, writing one response line per request to `output`.
    pub fn run(&mut self, input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
        for line in input.split(b'\n') {
            let line = line?;
            let text = String::from_utf8_lossy(&line);
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            if let Some(resp) = self.handle_line(text) {
                let mut s = resp.to_string();
                s.push('\n');
                output.write_all(s.as_bytes())?;
                output.flush()?;
            }
        }
        Ok(())
    }

    /// One incoming line → the response line (None for notifications and client responses).
    pub fn handle_line(&mut self, line: &str) -> Option<Value> {
        let msg: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(e) => return Some(error(Value::Null, PARSE_ERROR, &format!("Parse error: {e}"), None)),
        };
        let Value::Object(obj) = msg else {
            return Some(error(Value::Null, INVALID_REQUEST, "Invalid Request: expected one JSON-RPC object per line", None));
        };
        let id = obj.get("id").cloned();
        if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(error(id.unwrap_or(Value::Null), INVALID_REQUEST, "Invalid Request: jsonrpc must be \"2.0\"", None));
        }
        let Some(method) = obj.get("method").and_then(Value::as_str) else {
            // A response from the client (we never send requests) — nothing to do.
            return if obj.contains_key("result") || obj.contains_key("error") {
                None
            } else {
                Some(error(id.unwrap_or(Value::Null), INVALID_REQUEST, "Invalid Request: missing method", None))
            };
        };
        let Some(id) = id else {
            return None; // notification: notifications/initialized, notifications/cancelled, …
        };
        if !(id.is_string() || id.is_i64() || id.is_u64()) {
            return Some(error(Value::Null, INVALID_REQUEST, "Invalid Request: id must be a string or an integer", None));
        }
        let params = match obj.get("params") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(p)) => p.clone(),
            Some(_) => return Some(error(id, INVALID_PARAMS, "Invalid params: params must be an object", None)),
        };
        Some(match self.dispatch(method, &params) {
            Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
            Err((code, message, data)) => error(id, code, &message, data),
        })
    }

    /// The era of one request: explicit `_meta` version → modern (validated); otherwise legacy
    /// once `initialize` ran, else modern-latest (lenient for hand-typed requests).
    fn era(&self, params: &Map<String, Value>) -> Result<Era, (i64, String, Option<Value>)> {
        let requested = params.get("_meta").and_then(|m| m.get(META_VERSION)).and_then(Value::as_str);
        match requested {
            Some(v) if MODERN_VERSIONS.contains(&v) => Ok(Era::Modern),
            Some(v) => Err((
                UNSUPPORTED_PROTOCOL_VERSION,
                "Unsupported protocol version".into(),
                Some(json!({"supported": all_versions(), "requested": v})),
            )),
            None if self.legacy.is_some() => Ok(Era::Legacy),
            None => Ok(Era::Modern),
        }
    }

    fn finish(era: &Era, mut result: Value, cacheable: bool) -> Value {
        if let Era::Modern = era {
            result["resultType"] = json!("complete");
            result["_meta"] = json!({META_SERVER_INFO: server_info()});
            if cacheable {
                // Tool catalog is fixed per binary; results contain private data → private.
                result["ttlMs"] = json!(3_600_000);
                result["cacheScope"] = json!("private");
            }
        }
        result
    }

    fn dispatch(&mut self, method: &str, params: &Map<String, Value>) -> Result<Value, (i64, String, Option<Value>)> {
        match method {
            "initialize" => {
                let requested = params.get("protocolVersion").and_then(Value::as_str).unwrap_or("");
                let version = if LEGACY_VERSIONS.contains(&requested) { requested } else { LEGACY_VERSIONS[0] };
                self.legacy = Some(version.to_string());
                Ok(json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": server_info(),
                    "instructions": INSTRUCTIONS,
                }))
            }
            "server/discover" => {
                let era = self.era(params)?;
                Ok(Self::finish(
                    &era,
                    json!({
                        "supportedVersions": all_versions(),
                        "capabilities": {"tools": {"listChanged": false}},
                        "instructions": INSTRUCTIONS,
                    }),
                    true,
                ))
            }
            "ping" => Ok(json!({})),
            "tools/list" => {
                let era = self.era(params)?;
                Ok(Self::finish(&era, json!({"tools": tools::definitions()}), true))
            }
            "tools/call" => {
                let era = self.era(params)?;
                let Some(name) = params.get("name").and_then(Value::as_str) else {
                    return Err((INVALID_PARAMS, "Invalid params: `name` is required".into(), None));
                };
                let empty = Map::new();
                let args = match params.get("arguments") {
                    None | Some(Value::Null) => &empty,
                    Some(Value::Object(a)) => a,
                    Some(_) => return Err((INVALID_PARAMS, "Invalid params: `arguments` must be an object".into(), None)),
                };
                if !tools::definitions().iter().any(|t| t["name"] == name) {
                    return Err((INVALID_PARAMS, format!("Unknown tool: {name}"), None));
                }
                let result = if !(self.access)() {
                    json!({"content": [{"type": "text", "text": ACCESS_OFF}], "isError": true})
                } else {
                    match tools::call(&self.db, name, args).expect("known tool") {
                        Ok(out) => {
                            let mut r = json!({"content": [{"type": "text", "text": out.text}], "isError": false});
                            if let Some(s) = out.structured {
                                r["structuredContent"] = s;
                            }
                            r
                        }
                        Err(tools::ToolError(msg)) => json!({"content": [{"type": "text", "text": msg}], "isError": true}),
                    }
                };
                Ok(Self::finish(&era, result, false))
            }
            _ => Err((METHOD_NOT_FOUND, format!("Method not found: {method}"), None)),
        }
    }
}
