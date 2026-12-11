//! End-to-end local summary + live pass on a LAB COPY of a model (never the user's cache).
//! Usage: summary_bench <model_dir> <transcript.txt> [lang] [live_model_dir]
//! Prints the summary, status and timings; with a live model dir also runs LiveLLM
//! passes (prefix-cache stats).

use std::path::Path;
use std::time::Instant;

use ember_core::AppLanguage;
use ember_summary::{LiveLLM, SummaryService, live_context};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: summary_bench <model_dir> <transcript.txt> [lang] [live_model_dir]");
        std::process::exit(2);
    }
    let transcript = std::fs::read_to_string(&args[2]).expect("transcript");
    let lang = args.get(3).map(String::as_str).unwrap_or("ru");

    let svc = SummaryService::new();
    let t = Instant::now();
    svc.load_from_dir(Path::new(&args[1]), 40960).expect("load");
    println!("load: {:.2}s", t.elapsed().as_secs_f64());
    let t = Instant::now();
    let md = svc.summarize(&transcript, lang, None);
    println!("summarize: {:.2}s status={:?}", t.elapsed().as_secs_f64(), svc.status());
    println!("----- summary -----\n{md}\n-------------------");
    println!("title: {:?}", ember_core::SummaryMarkdown::title(&md));
    svc.unload();

    if let Some(live_dir) = args.get(4) {
        let llm = LiveLLM::new();
        let repo = Path::new(live_dir).file_name().unwrap().to_string_lossy().to_string();
        let lang = match lang {
            "en" => AppLanguage::En,
            "zh" => AppLanguage::Zh,
            _ => AppLanguage::Ru,
        };
        let t = Instant::now();
        assert!(llm.load_dir(Path::new(live_dir), &repo), "{:?}", llm.last_error());
        let system = live_context::system_local(lang);
        llm.prewarm(system);
        println!("live load+prewarm: {:.2}s stats={:?}", t.elapsed().as_secs_f64(), llm.last_pass_stats());
        let lines: Vec<&str> = transcript.lines().collect();
        for n in [6, 9, lines.len()] {
            let text = lines[..n.min(lines.len())].join("\n");
            let out = llm.generate(system, &text, None, None);
            let parsed = live_context::visible_text(&out).and_then(|v| live_context::parse(&v));
            println!("live pass lines={n}: {:?}\n  parsed={parsed:?}", llm.last_pass_stats());
        }
        llm.unload();
    }
}
