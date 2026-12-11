//! Differential test against the unmodified Swift logic: `gen/oracle/run.sh` compiled
//! AppLogic/Diarization/SummaryGrounding/SummaryTemplates/SummaryExport with swiftc and recorded
//! their outputs for `tests/fixtures/oracle_inputs.json` into `oracle_expected.json`.
//!
//! Token outputs are compared in NFC: the Rust port emits NFC tokens so that set/LCS equality
//! matches Swift's canonical-equivalence `String ==` (PORTING_NOTES.md).

use std::time::{Duration, UNIX_EPOCH};

use ember_core::swift_str::{self as ss, nfc};
use ember_core::*;
use serde_json::Value;

fn load(name: &str) -> Value {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|s| s.as_str().unwrap().to_string()).collect()
}

fn nfc_all(v: &[String]) -> Vec<String> {
    v.iter().map(|s| nfc(s).into_owned()).collect()
}

fn opt(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

struct Report(Vec<String>);

impl Report {
    fn check<T: PartialEq + std::fmt::Debug>(&mut self, what: String, got: T, want: T) {
        if got != want {
            self.0.push(format!("{what}\n   got: {got:?}\n  want: {want:?}"));
        }
    }
}

#[test]
fn rust_port_matches_swift_oracle() {
    let input = load("oracle_inputs.json");
    let want = load("oracle_expected.json");
    let mut r = Report(Vec::new());

    for (i, s) in strs(&input["strings"]).iter().enumerate() {
        let w = &want["strings"][i];
        let ordered = TranscriptMerge::tokenize_ordered(s);
        r.check(format!("tokenize_ordered({s:?})"), ordered.clone(), nfc_all(&strs(&w["tokenize_ordered"])));
        r.check(format!("content_tokens({s:?})"), TranscriptMerge::content_tokens(&ordered), nfc_all(&strs(&w["content_tokens"])));
        r.check(format!("lowercased({s:?})"), ss::lowercased(s), w["lowercased"].as_str().unwrap().to_string());
        r.check(
            format!("normalize_bullet({s:?})"),
            SummarySanitize::normalize_bullet(&format!("- {s}")),
            nfc(w["normalize_bullet"].as_str().unwrap()).into_owned(),
        );
        r.check(format!("strip_speaker({s:?})"), SummarySanitize::strip_speaker(s), w["strip_speaker"].as_str().unwrap());
        r.check(format!("trim_ws({s:?})"), ss::trim_ws(s), w["trim_ws"].as_str().unwrap());
        r.check(format!("trim_wsnl({s:?})"), ss::trim_wsnl(s), w["trim_wsnl"].as_str().unwrap());
        r.check(format!("count({s:?})"), ss::count(s) as u64, w["count"].as_u64().unwrap());
        r.check(format!("slug({s:?})"), SummaryTemplates::slug(s), w["slug"].as_str().unwrap().to_string());
        r.check(format!("extract_title(# {s:?})"), SummaryMarkdown::extract_title(&format!("# {s}")), opt(&w["extract_title"]));
    }

    let transcripts = strs(&input["transcripts"]);
    for (i, md) in strs(&input["markdown"]).iter().enumerate() {
        let w = &want["markdown"][i];
        r.check(format!("extract_title({md:?})"), SummaryMarkdown::extract_title(md), opt(&w["extract_title"]));
        r.check(format!("tldr_title({md:?})"), SummaryMarkdown::tldr_title(md), opt(&w["tldr_title"]));
        r.check(format!("title({md:?})"), SummaryMarkdown::title(md), opt(&w["title"]));
        r.check(
            format!("dedupe_sections({md:?})"),
            SummarySanitize::dedupe_sections(md),
            w["dedupe_sections"].as_str().unwrap().to_string(),
        );
        for (j, t) in transcripts.iter().enumerate() {
            r.check(
                format!("clean({md:?}, tx#{j})"),
                SummarySanitize::clean(md, t),
                w["clean"][j].as_str().unwrap().to_string(),
            );
        }
    }

    for (i, t) in transcripts.iter().enumerate() {
        let w = &want["transcripts"][i];
        r.check(format!("roster(tx#{i})"), SummaryGrounding::roster(t), strs(&w["roster"]));
        r.check(format!("key_numbers(tx#{i})"), SummaryGrounding::key_numbers_default(t), strs(&w["key_numbers"]));
        r.check(format!("key_numbers(tx#{i}, 3)"), SummaryGrounding::key_numbers(t, 3), strs(&w["key_numbers_cap3"]));
    }

    for (i, f) in strs(&input["facts"]).iter().enumerate() {
        for (j, t) in transcripts.iter().enumerate() {
            r.check(
                format!("verified_facts(facts#{i}, tx#{j})"),
                SummaryGrounding::verified_facts(f, t),
                want["facts"][i][j].as_str().unwrap().to_string(),
            );
        }
    }

    for (i, c) in input["merge"].as_array().unwrap().iter().enumerate() {
        let segs = |k: &str, src: TranscriptSource| -> Vec<TranscriptSegment> {
            c[k].as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    TranscriptSegment::new(
                        "m",
                        row[0].as_str().unwrap(),
                        row[1].as_f64().unwrap(),
                        row[2].as_f64().unwrap(),
                        src,
                    )
                })
                .collect()
        };
        let got: Vec<Vec<String>> = TranscriptMerge::merge(&segs("mic", TranscriptSource::Mic), &segs("sys", TranscriptSource::System))
            .into_iter()
            .map(|s| vec![s.text, s.source.raw_value().to_string()])
            .collect();
        let exp: Vec<Vec<String>> = want["merge"][i].as_array().unwrap().iter().map(strs).collect();
        r.check(format!("merge#{i}"), got, exp);
    }

    let fixed = UNIX_EPOCH + Duration::from_secs(1_780_000_000);
    for (i, t) in strs(&input["titles"]).iter().enumerate() {
        r.check(format!("file_name({t:?})"), SummaryExport::file_name(t, fixed), want["titles"][i].as_str().unwrap().to_string());
    }

    for (i, c) in strs(&input["templates"]).iter().enumerate() {
        let w = &want["templates"][i];
        let p = SummaryTemplates::parse(c, "fb");
        r.check(format!("parse({c:?})"), vec![p.name, p.description, p.body], strs(&w["parse"]));
        r.check(
            format!("strip_front_matter({c:?})"),
            SummaryExport::strip_front_matter(c),
            w["strip_front_matter"].as_str().unwrap().to_string(),
        );
    }

    for (i, s) in strs(&input["slugs"]).iter().enumerate() {
        r.check(format!("slug({s:?})"), SummaryTemplates::slug(s), want["slugs"][i].as_str().unwrap().to_string());
    }
    for (i, s) in strs(&input["language_codes"]).iter().enumerate() {
        r.check(format!("language_name({s:?})"), SummaryTemplates::language_name(s), want["language_codes"][i].as_str().unwrap());
    }

    assert!(r.0.is_empty(), "{} mismatch(es) vs Swift:\n{}", r.0.len(), r.0.join("\n"));
}
