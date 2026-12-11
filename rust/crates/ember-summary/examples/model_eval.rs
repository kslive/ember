//! Model comparison driver (dev tool): runs the production summary pipeline
//! (`run_pipeline` + `summary_parameters` + `summary_chat_input`, exactly what
//! `SummaryService::generate_once` does) on a LAB COPY of a model, with per-call stats.
//!
//! `model_eval <model_dir> <out_dir> <transcript.txt>...`
//! For each transcript writes `<out_dir>/<stem>.md` and prints one line per LLM call
//! (prompt tokens, time to first token, prefill tok/s, generated tokens, decode tok/s) plus
//! totals, MLX peak memory and the number of CJK characters in the summary. `LIVE=1` also
//! runs three LiveLLM passes over the transcript tail (first pass = cold prefill, later
//! passes = growing transcript). The summary language is Russian. `GUARD=0` disables the
//! CJK guard for the summary calls (production always enables it). `AB=n` first runs n
//! interleaved guard-off / guard-on generations (same prompt, seed, 256 tokens) over the
//! first transcript to measure the guard's decode overhead under identical conditions.
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use ember_core::SummarySanitize;
use ember_llm::{ChatMessage, ModelContainer, memory, think_stripper};
use ember_platform::hw::ThermalState;
use ember_summary::service::{run_pipeline, summary_chat_input, summary_parameters};
use ember_summary::{LiveLLM, live_context};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 4 {
        eprintln!("usage: model_eval <model_dir> <out_dir> <transcript.txt>...");
        std::process::exit(2);
    }
    let dir = Path::new(&args[1]);
    let out_dir = Path::new(&args[2]);
    std::fs::create_dir_all(out_dir).expect("out dir");
    memory::reset_peak_memory();
    let t = Instant::now();
    let container = ModelContainer::load(dir).expect("load");
    let load = t.elapsed();
    let weights_mb = memory::active_memory() as f64 / 1048576.0;
    println!("model {} | type {} | load {:.2}s | weights resident {:.0} MB", dir.display(), container.perform(|c| c.model_type()), load.as_secs_f64(), weights_mb);
    let guard = std::env::var("GUARD").as_deref() != Ok("0");
    let t = Instant::now();
    let banned = container.perform(|c| {
        c.cjk_mask().expect("mask");
        c.tokenizer.cjk_token_ids().len()
    });
    println!("CJK guard {}: {banned} banned ids, mask built in {:.0} ms", if guard { "ON" } else { "OFF" }, t.elapsed().as_secs_f64() * 1000.0);

    if let Some(n) = std::env::var("AB").ok().and_then(|v| v.parse::<usize>().ok()) {
        let transcript = std::fs::read_to_string(&args[3]).expect("transcript");
        let user: String = transcript.chars().take(4000).collect();
        let abort = AtomicBool::new(false);
        let mut stats = [(0usize, Duration::ZERO), (0usize, Duration::ZERO)];
        let mut same = true;
        for round in 0..n {
            let mut outs = Vec::new();
            for (k, on) in [false, true].into_iter().enumerate() {
                let mut params = summary_parameters(256);
                params.suppress_cjk = on;
                params.seed = Some(round as u64 + 7);
                let out = container.perform(|ctx| {
                    let (u, extra) = summary_chat_input(ctx.model_type(), &user);
                    ctx.generate_chat(&[ChatMessage::system("Кратко перескажи встречу."), ChatMessage::user(u)], extra.as_ref(), &params, &abort, &mut |_| {})
                        .expect("generate")
                });
                stats[k].0 += out.tokens.len();
                stats[k].1 += out.generate_time;
                println!("  AB round {round} guard={on}: {} tok, {:.1} tok/s, TTFT {:.2}s", out.tokens.len(), out.tokens_per_second(), out.prompt_time.as_secs_f64());
                outs.push(out.tokens);
            }
            same &= outs[0] == outs[1];
        }
        let rate = |s: (usize, Duration)| s.0 as f64 / s.1.as_secs_f64().max(1e-9);
        println!("AB decode: guard off {:.1} tok/s | guard on {:.1} tok/s | identical tokens in every round: {same}", rate(stats[0]), rate(stats[1]));
        // Adversarial probe: an explicit request for Chinese, guard off vs on.
        for on in [false, true] {
            let mut params = summary_parameters(48);
            params.suppress_cjk = on;
            params.seed = Some(1);
            let out = container.perform(|ctx| {
                let (u, extra) = summary_chat_input(ctx.model_type(), "Переведи на китайский язык: «Возможно, существует проблема с трекером».");
                ctx.generate_chat(&[ChatMessage::user(u)], extra.as_ref(), &params, &abort, &mut |_| {}).expect("generate")
            });
            let cjk = out.text.chars().filter(|&c| ember_llm::script_guard::is_cjk(c as u32)).count();
            println!("PROBE guard={on}: CJK chars {cjk} | {:?}", out.text.replace('\n', " "));
        }
    }
    for path in &args[3..] {
        let transcript = std::fs::read_to_string(path).expect("transcript");
        let stem = Path::new(path).file_stem().unwrap().to_string_lossy().to_string();
        memory::reset_peak_memory();
        let abort = AtomicBool::new(false);
        let mut calls = Vec::new();
        let t = Instant::now();
        let raw = run_pipeline(
            &transcript,
            "ru",
            None,
            40960,
            &mut |system, user_prompt, max_tokens| {
                let mut params = summary_parameters(max_tokens);
                params.suppress_cjk = guard;
                container.perform(|ctx| {
                    let (user, extra) = summary_chat_input(ctx.model_type(), user_prompt);
                    let out = ctx
                        .generate_chat(&[ChatMessage::system(system), ChatMessage::user(user)], extra.as_ref(), &params, &abort, &mut |_| {})
                        .expect("generate");
                    println!(
                        "  [{stem}] call max={max_tokens}: prompt {} tok, TTFT {:.2}s ({:.0} tok/s prefill) | gen {} tok in {:.2}s = {:.1} tok/s | {:?}",
                        out.prompt_tokens,
                        out.prompt_time.as_secs_f64(),
                        out.prompt_tokens_per_second(),
                        out.tokens.len(),
                        out.generate_time.as_secs_f64(),
                        out.tokens_per_second(),
                        out.stop_reason
                    );
                    calls.push((out.prompt_tokens, out.prompt_time, out.tokens.len(), out.generate_time));
                    out.text
                })
            },
            &|| false,
            &|| ThermalState::Nominal,
            &|_: Duration| {},
        );
        let total = t.elapsed();
        let md = SummarySanitize::clean(&think_stripper::strip(&raw), &transcript);
        let peak = memory::peak_memory() as f64 / 1048576.0;
        let (pt, ptime, gt, gtime) = calls.iter().fold((0, Duration::ZERO, 0, Duration::ZERO), |a, c| (a.0 + c.0, a.1 + c.1, a.2 + c.2, a.3 + c.3));
        println!(
            "  [{stem}] TOTAL {:.1}s | {} calls | prompt {pt} tok in {:.1}s ({:.0} tok/s) | gen {gt} tok in {:.1}s ({:.1} tok/s) | first-call TTFT {:.2}s | MLX peak {:.0} MB | summary {} chars | CJK chars {}",
            total.as_secs_f64(),
            calls.len(),
            ptime.as_secs_f64(),
            pt as f64 / ptime.as_secs_f64().max(1e-9),
            gtime.as_secs_f64(),
            gt as f64 / gtime.as_secs_f64().max(1e-9),
            calls.first().map(|c| c.1.as_secs_f64()).unwrap_or(0.0),
            peak,
            md.chars().count(),
            md.chars().filter(|&c| ember_llm::script_guard::is_cjk(c as u32)).count()
        );
        std::fs::write(out_dir.join(format!("{stem}.md")), &md).expect("write md");
        memory::clear_cache();
    }
    drop(container);

    if std::env::var("LIVE").is_ok() {
        let transcript = std::fs::read_to_string(&args[3]).expect("transcript");
        let llm = LiveLLM::new();
        let repo = dir.file_name().unwrap().to_string_lossy().to_string();
        assert!(llm.load_dir(dir, &repo), "{:?}", llm.last_error());
        let system = live_context::system_local(ember_core::AppLanguage::Ru);
        let lines: Vec<&str> = transcript.lines().collect();
        let n = lines.len();
        for (i, upto) in [n * 3 / 5, n * 4 / 5, n].into_iter().enumerate() {
            let text = lines[..upto].join("\n");
            let t = Instant::now();
            let out = llm.generate(system, &text, None, None);
            let parsed = live_context::visible_text(&out).and_then(|v| live_context::parse(&v));
            println!(
                "  live pass {} (lines {upto}): {:.2}s {:?}\n    parsed={parsed:?}",
                i + 1,
                t.elapsed().as_secs_f64(),
                llm.last_pass_stats()
            );
        }
        llm.unload();
    }
}
