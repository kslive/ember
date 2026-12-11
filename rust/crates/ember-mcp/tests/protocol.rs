//! JSON-RPC / MCP conformance of the real `ember-mcp` binary over stdio, and tool behaviour
//! on the synthetic fixture (deterministic) and on a copy of a real Ember database.

mod common;

use common::*;
use serde_json::{Value, json};

const TOOLS: [&str; 5] = ["list_meetings", "search_meetings", "get_meeting", "get_transcript", "meeting_stats"];

#[test]
fn legacy_handshake_lists_tools() {
    let dir = lab("legacy");
    let db = fixture(&dir);
    let access = Access::new("legacy");
    let mut c = Client::spawn(&db, &access);
    let init = c.initialize();
    let r = &init["result"];
    assert_eq!(r["protocolVersion"], "2025-06-18");
    assert_eq!(r["serverInfo"]["name"], "ember");
    assert!(r["capabilities"]["tools"].is_object());
    assert!(r["instructions"].as_str().unwrap().contains("[Я]"));
    assert!(r.get("resultType").is_none(), "legacy results carry no 2026 fields");
    // The notification got no response: the next line answers the ping.
    let ping = c.request("ping", json!({}));
    assert_eq!(ping["result"], json!({}));
    let list = c.request("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, TOOLS);
    for t in tools {
        assert_eq!(t["inputSchema"]["type"], "object");
        assert_eq!(t["inputSchema"]["additionalProperties"], false);
        assert_eq!(t["annotations"]["readOnlyHint"], true);
        assert_eq!(t["annotations"]["openWorldHint"], false);
        assert!(!t["description"].as_str().unwrap().is_empty());
    }
    assert!(list["result"].get("ttlMs").is_none());
    assert!(c.close().success(), "clean exit on EOF");
}

#[test]
fn initialize_negotiates_supported_legacy_version() {
    let dir = lab("negotiate");
    let db = fixture(&dir);
    let access = Access::new("negotiate");
    let mut c = Client::spawn(&db, &access);
    let r = c.request("initialize", json!({"protocolVersion": "2099-01-01", "capabilities": {}, "clientInfo": {"name": "x", "version": "1"}}));
    assert_eq!(r["result"]["protocolVersion"], "2025-11-25");
    for v in ["2025-11-25", "2025-03-26", "2024-11-05"] {
        let mut c = Client::spawn(&db, &access);
        let r = c.request("initialize", json!({"protocolVersion": v, "capabilities": {}, "clientInfo": {"name": "x", "version": "1"}}));
        assert_eq!(r["result"]["protocolVersion"], v);
    }
}

fn meta() -> Value {
    json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientInfo": {"name": "t", "version": "1"}})
}

#[test]
fn modern_stateless_requests() {
    let dir = lab("modern");
    let db = fixture(&dir);
    let access = Access::new("modern");
    access.set(true);
    let mut c = Client::spawn(&db, &access);
    // No initialize: every request is self-describing.
    let d = c.request("server/discover", json!({"_meta": meta()}));
    let r = &d["result"];
    assert_eq!(r["resultType"], "complete");
    assert!(r["supportedVersions"].as_array().unwrap().contains(&json!("2026-07-28")));
    assert!(r["capabilities"]["tools"].is_object());
    assert_eq!(r["_meta"]["io.modelcontextprotocol/serverInfo"]["name"], "ember");
    assert!(r["ttlMs"].as_u64().is_some());
    assert_eq!(r["cacheScope"], "private");

    let l = c.request("tools/list", json!({"_meta": meta()}));
    assert_eq!(l["result"]["resultType"], "complete");
    assert_eq!(l["result"]["cacheScope"], "private");
    assert_eq!(l["result"]["tools"].as_array().unwrap().len(), TOOLS.len());

    let call = c.request("tools/call", json!({"_meta": meta(), "name": "list_meetings", "arguments": {"limit": 1}}));
    assert_eq!(call["result"]["resultType"], "complete");
    assert_eq!(call["result"]["isError"], false);

    let bad = c.request("tools/list", json!({"_meta": {"io.modelcontextprotocol/protocolVersion": "1900-01-01"}}));
    assert_eq!(bad["error"]["code"], -32022);
    assert_eq!(bad["error"]["data"]["requested"], "1900-01-01");
    assert!(bad["error"]["data"]["supported"].as_array().unwrap().contains(&json!("2026-07-28")));
}

#[test]
fn json_rpc_errors() {
    let dir = lab("errors");
    let db = fixture(&dir);
    let access = Access::new("errors");
    access.set(true);
    let mut c = Client::spawn(&db, &access);
    c.initialize();

    let r = c.raw("{not json");
    assert_eq!(r["error"]["code"], -32700);
    assert_eq!(r["id"], Value::Null);
    let r = c.raw(r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#);
    assert_eq!(r["error"]["code"], -32600);
    let r = c.raw(r#"{"id":7,"method":"ping"}"#);
    assert_eq!((r["error"]["code"].clone(), r["id"].clone()), (json!(-32600), json!(7)));
    let r = c.raw(r#"{"jsonrpc":"2.0","id":8,"method":"tools/list","params":[1]}"#);
    assert_eq!(r["error"]["code"], -32602);

    assert_eq!(c.request("resources/list", json!({}))["error"]["code"], -32601);
    assert_eq!(c.request("nope/nope", json!({}))["error"]["code"], -32601);
    assert_eq!(c.request("tools/call", json!({"name": "drop_tables", "arguments": {}}))["error"]["code"], -32602);
    assert_eq!(c.request("tools/call", json!({"arguments": {}}))["error"]["code"], -32602);
    assert_eq!(c.request("tools/call", json!({"name": "list_meetings", "arguments": "x"}))["error"]["code"], -32602);

    // Argument problems are tool-execution errors the model can read and fix.
    for (tool, args, needle) in [
        ("list_meetings", json!({"from": "11.12.2026"}), "cannot parse date"),
        ("list_meetings", json!({"limit": -3}), "non-negative integer"),
        ("list_meetings", json!({"color": "red"}), "unknown argument `color`"),
        ("search_meetings", json!({}), "`query` is required"),
        ("search_meetings", json!({"query": "x", "speaker": "bob"}), "`speaker`"),
        ("get_meeting", json!({"id": "nope"}), "no meeting with id"),
        ("get_transcript", json!({"id": ID1, "from": "ten"}), "`from`"),
    ] {
        let r = c.call(tool, args.clone());
        assert_eq!(r["isError"], true, "{tool} {args}");
        let t = r["content"][0]["text"].as_str().unwrap();
        assert!(t.contains(needle), "{tool} {args}: {t}");
    }
    // Client responses and notifications are ignored; the stream stays in sync.
    c.send_line(r#"{"jsonrpc":"2.0","id":99,"result":{}}"#);
    c.send_line(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":3}}"#);
    assert_eq!(c.request("ping", json!({}))["result"], json!({}));
}

#[test]
fn access_switch_is_checked_on_every_call() {
    let dir = lab("access");
    let db = fixture(&dir);
    let access = Access::new("access");
    let mut c = Client::spawn(&db, &access);
    c.initialize();
    // Default (never set) = off; tools/list still works so agents can see what exists.
    assert_eq!(c.request("tools/list", json!({}))["result"]["tools"].as_array().unwrap().len(), 5);
    for tool in TOOLS {
        let r = c.call(tool, json!({"id": ID1, "query": "x"}));
        assert_eq!(r["isError"], true);
        let t = r["content"][0]["text"].as_str().unwrap();
        assert!(t.contains("turned off") && t.contains("Доступ агентов к встречам"), "{t}");
        assert!(r.get("structuredContent").is_none());
    }
    access.set(true);
    assert_eq!(c.call("list_meetings", json!({}))["isError"], false, "enabled without restarting the server");
    access.set(false);
    assert_eq!(c.call("list_meetings", json!({}))["isError"], true, "disabled again immediately");
}

#[test]
fn tools_on_fixture() {
    let dir = lab("fixture");
    let db = fixture(&dir);
    let access = Access::new("fixture");
    access.set(true);
    let mut c = Client::spawn(&db, &access);
    c.initialize();

    // list_meetings: newest first, local times, gist from the summary callout.
    let l = c.json("list_meetings", json!({}));
    assert_eq!(l["total"], 3);
    assert_eq!(l["timezone"], "+03:00");
    let ms = l["meetings"].as_array().unwrap();
    assert_eq!(ms.iter().map(|m| m["id"].as_str().unwrap()).collect::<Vec<_>>(), [ID3, ID2, ID1]);
    assert_eq!(ms[2]["start"], "Tue 2026-11-03 10:00");
    assert_eq!(ms[2]["duration"], "30:00");
    assert_eq!(ms[2]["summary"], true);
    assert_eq!(ms[2]["gist"], "Урезали маркетинг до полутора миллионов и наняли двух инженеров.");
    assert_eq!(ms[0]["duration"], "1:00:00");
    assert_eq!(ms[0]["segments"], 1200);
    // Ranges: a month, a day, an instant, last N days (relative to now → everything is older).
    assert_eq!(c.json("list_meetings", json!({"from": "2026-11", "to": "2026-11"}))["total"], 2);
    assert_eq!(c.json("list_meetings", json!({"from": "2026-11-20", "to": "2026-11-20"}))["total"], 1);
    assert_eq!(c.json("list_meetings", json!({"from": "2026-11-20 15:31"}))["total"], 1);
    assert_eq!(c.json("list_meetings", json!({"title": "БЮДЖЕТА"}))["total"], 1);
    let p = c.json("list_meetings", json!({"limit": 2}));
    assert_eq!((p["meetings"].as_array().unwrap().len(), p["next_offset"].clone()), (2, json!(2)));
    let p = c.json("list_meetings", json!({"limit": "2", "offset": 2}));
    assert_eq!(p["meetings"][0]["id"], ID1);
    assert!(p.get("next_offset").is_none());

    // search: ё = е, stems, all-words per segment, phrases, speaker filter, summary sections.
    let s = c.json("search_meetings", json!({"query": "елка"}));
    assert_eq!(s["total_hits"], 1);
    let h = &s["hits"][0];
    assert_eq!((h["where"].as_str(), h["speaker"].as_str(), h["at"].as_str(), h["time"].as_str()), (Some("transcript"), Some("С"), Some("01:05"), Some("10:01")));
    assert_eq!(h["meeting_id"], ID1);
    let s = c.json("search_meetings", json!({"query": "бюджет"}));
    let wheres: Vec<&str> = s["hits"].as_array().unwrap().iter().map(|h| h["where"].as_str().unwrap()).collect();
    assert!(wheres.contains(&"title") && wheres.contains(&"summary") && wheres.contains(&"transcript"), "{wheres:?}");
    assert_eq!(s["meetings_matched"], 1, "English 'budget' is not 'бюджет'");
    let sec = s["hits"].as_array().unwrap().iter().find(|h| h["where"] == "summary" && h["section"] == "Решения");
    assert!(sec.is_some(), "{s}");
    // All words must share one segment/line: no transcript segment has both, one summary line does.
    assert_eq!(c.json("search_meetings", json!({"query": "бюджет миллиона", "in": "transcript"}))["total_hits"], 0);
    assert_eq!(c.json("search_meetings", json!({"query": "бюджет миллиона", "in": "summary"}))["total_hits"], 1);
    assert_eq!(c.json("search_meetings", json!({"query": "бюджет миллиона", "match": "any", "in": "transcript"}))["total_hits"], 3);
    assert_eq!(c.json("search_meetings", json!({"query": "\"двух инженеров\"", "in": "transcript"}))["total_hits"], 1);
    assert_eq!(c.json("search_meetings", json!({"query": "бюджет", "speaker": "me"}))["total_hits"], 2);
    assert_eq!(c.json("search_meetings", json!({"query": "budget", "in": "transcript", "meeting_id": "aaaaaaaa-2222"}))["total_hits"], 1);
    let none = c.json("search_meetings", json!({"query": "квантовый"}));
    assert_eq!(none["total_hits"], 0);
    assert!(none["hint"].is_string());
    let many = c.json("search_meetings", json!({"query": "реплика", "limit": 5}));
    assert_eq!((many["total_hits"].clone(), many["next_offset"].clone()), (json!(1200), json!(5)));
    assert_eq!(many["meetings"][0]["hits"], 1200);

    // get_meeting: prefix id, talk time per side, summary markdown.
    let g = c.json("get_meeting", json!({"id": "aaaaaaaa-1111"}));
    assert_eq!(g["id"], ID1);
    assert_eq!(g["end"], "Tue 2026-11-03 10:30");
    assert_eq!(g["speakers"]["Я"]["segments"], 3);
    assert_eq!(g["speakers"]["С"]["talk_time"], "00:08");
    assert!(g["summary"]["markdown"].as_str().unwrap().starts_with("# Бюджет на квартал"));
    assert_eq!(g["summary"]["edited_by_user"], false);
    assert_eq!(c.json("get_meeting", json!({"id": ID2}))["summary"], Value::Null);
    let amb = c.call("get_meeting", json!({"id": "AAAAAAAA"}));
    assert!(amb["content"][0]["text"].as_str().unwrap().contains("ambiguous"));

    // get_transcript: lines, speaker tags, window, speaker filter, pagination.
    let t = c.text("get_transcript", json!({"id": ID1}));
    assert!(t.starts_with("# Планирование бюджета\n"), "{t}");
    assert!(t.contains("Tue 2026-11-03 10:00 → 10:30 (30:00)"));
    assert!(t.contains("[00:05] [Я] Привет, начнём с бюджета на квартал.\n"));
    assert!(t.contains("[01:05] [С] Маркетинг просит два миллиона"));
    assert!(!t.contains("next_offset"));
    let w = c.text("get_transcript", json!({"id": ID1, "from": "1:00", "to": "3:00"}));
    assert_eq!(w.lines().filter(|l| l.starts_with('[')).count(), 2, "{w}");
    let me = c.text("get_transcript", json!({"id": ID1, "speaker": "me"}));
    assert!(me.lines().filter(|l| l.starts_with('[')).all(|l| l.contains("] [Я] ")));
    let p1 = c.text("get_transcript", json!({"id": ID3, "limit": 100}));
    assert!(p1.contains("segments 1–100 of 1200") && p1.trim_end().ends_with("next_offset: 100"), "{}", &p1[..300]);
    let p2 = c.text("get_transcript", json!({"id": ID3, "offset": 1150}));
    assert!(p2.contains("segments 1151–1200 of 1200") && !p2.contains("next_offset"));
    let full = c.text("get_transcript", json!({"id": ID3, "limit": 5000}));
    assert!(full.chars().count() < 41_000 && full.contains("next_offset:"), "page capped by characters");
    let empty = c.text("get_transcript", json!({"id": ID1, "from": 5000}));
    assert!(empty.contains("no segments match"));

    // stats
    let st = c.json("meeting_stats", json!({}));
    assert_eq!(st["meetings"], 3);
    assert_eq!(st["recorded"], "1:40:00");
    assert_eq!(st["with_summary"], 1);
    assert_eq!(st["by_month"][0], json!({"month": "2026-12", "meetings": 1, "hours": 1.0}));
    assert_eq!(st["by_weekday"][1], json!({"day": "Tue", "meetings": 2}));
    assert_eq!(c.json("meeting_stats", json!({"from": "2026-12-01"}))["meetings"], 1);
}

#[test]
fn tools_on_real_database_copy() {
    let dir = lab("real");
    let (db, real) = real_or_fixture(&dir);
    if !real {
        eprintln!("no real database available (EMBER_MCP_TEST_DB); ran on the fixture");
    }
    let access = Access::new("real");
    access.set(true);
    let mut c = Client::spawn(&db, &access);
    c.initialize();
    let l = c.json("list_meetings", json!({"limit": 200}));
    let total = l["total"].as_u64().unwrap();
    assert!(total >= 3);
    let ms = l["meetings"].as_array().unwrap();
    // Every meeting opens, and its transcript pages add up to its segment count.
    for m in ms.iter().take(40) {
        let id = m["id"].as_str().unwrap();
        let g = c.json("get_meeting", json!({"id": id}));
        assert_eq!(g["title"], m["title"]);
        let n = m["segments"].as_u64().unwrap() as usize;
        let mut seen = 0;
        let mut offset = 0;
        loop {
            let t = c.text("get_transcript", json!({"id": id, "offset": offset, "limit": 400}));
            seen += t.lines().filter(|l| l.starts_with('[') && l.contains("] [")).count();
            match t.lines().last().and_then(|l| l.strip_prefix("next_offset: ")) {
                Some(next) => offset = next.parse().unwrap(),
                None => break,
            }
        }
        // Multi-line segment texts could add lines; never fewer than segments.
        assert!(seen >= n, "{id}: {seen} lines < {n} segments");
    }
    let s = c.json("search_meetings", json!({"query": "MCP"}));
    assert!(s["total_hits"].as_u64().is_some());
    let st = c.json("meeting_stats", json!({}));
    assert_eq!(st["meetings"].as_u64().unwrap(), total);
}
