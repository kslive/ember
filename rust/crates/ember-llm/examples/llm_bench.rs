//! Parity / benchmark driver (dev tool).
//!
//! `llm_bench <model_dir> <max_tokens> [user prompt]`
//! env: TEMP (default 0 = greedy), TOPP, TOPK, MINP, SEED, KVBITS (+ KVSTART, default 256),
//!      REP (repetition penalty, context REPCTX default 128), PROMPT_REPEAT, PREFILL (default 1024),
//!      SUMMARY=1 (no additional context, like SummaryService), LIVE_TRIM=1 (exercise the live
//!      prefix cache: generate, trim back to the prompt, generate again from a 1-token delta).
//! Prints PROMPT_IDS=[..], GEN_IDS=[..], the text, and timing/peak-memory stats.
use ember_llm::{ChatMessage, GenerateParameters, ModelContainer, memory, trim_prompt_cache};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

fn env<T: std::str::FromStr>(k: &str) -> Option<T> {
    std::env::var(k).ok().and_then(|v| v.parse().ok())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dir = std::path::PathBuf::from(&args[1]);
    let max_tokens: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(128);
    let user = args.get(3).cloned().unwrap_or_else(|| "Кратко перескажи: Добрый день, коллеги. Сегодня мы обсуждаем бюджет на третий квартал и сроки запуска нового продукта. Пожалуйста, подготовьте отчёт до пятницы.".into());
    let repeat: usize = env("PROMPT_REPEAT").unwrap_or(1);

    memory::set_cache_limit(memory::EMBER_CACHE_LIMIT);
    let t0 = Instant::now();
    let container = ModelContainer::load(&dir).expect("load");
    let t_load = t0.elapsed();

    let params = GenerateParameters {
        max_tokens: Some(max_tokens),
        temperature: env("TEMP").unwrap_or(0.0),
        top_p: env("TOPP").unwrap_or(1.0),
        top_k: env("TOPK").unwrap_or(0),
        min_p: env("MINP").unwrap_or(0.0),
        seed: env("SEED"),
        kv_bits: env("KVBITS"),
        quantized_kv_start: env("KVSTART").unwrap_or(256),
        repetition_penalty: env("REP"),
        repetition_context_size: env("REPCTX").unwrap_or(128),
        prefill_step_size: env("PREFILL").unwrap_or(1024),
        ..Default::default()
    };
    let messages = [
        ChatMessage::system("You are a helpful meeting assistant. Answer in Russian."),
        ChatMessage::user(format!("{}\n\n/no_think", user.repeat(repeat))),
    ];
    let mut ctx_map = serde_json::Map::new();
    ctx_map.insert("enable_thinking".into(), false.into());
    let extra = if std::env::var("SUMMARY").is_ok() { None } else { Some(&ctx_map) };
    let abort = AtomicBool::new(false);
    memory::reset_peak_memory();
    container.perform(|ctx| {
        let ids = ctx.apply_chat_template(&messages, extra).expect("template");
        println!("PROMPT_IDS={:?}", ids);
        let mut cache = ctx.new_cache(&params);
        let out = ctx.generate(&ids, Some(&mut cache), &params, &abort, &mut |_| {}).expect("generate");
        println!("GEN_IDS={:?}", out.tokens);
        println!("---\n{}\n---", out.text);
        println!(
            "load {:.2}s | prompt {} tok, TTFT {:.3}s ({:.0} tok/s prefill) | gen {} tok in {:.2}s = {:.1} tok/s | stop {:?} | mlx peak {:.0} MB",
            t_load.as_secs_f64(),
            out.prompt_tokens,
            out.prompt_time.as_secs_f64(),
            out.prompt_tokens_per_second(),
            out.tokens.len(),
            out.generate_time.as_secs_f64(),
            out.tokens_per_second(),
            out.stop_reason,
            memory::peak_memory() as f64 / 1048576.0
        );
        if std::env::var("LIVE_TRIM").is_ok() {
            // LiveLLM.runPass on an unchanged prompt: prefix = n-1, trim the excess, feed 1 token.
            let prefix = ids.len() - 1;
            let excess = cache.offset() - prefix;
            let trimmed = trim_prompt_cache(&mut cache, excess);
            assert_eq!(trimmed, excess);
            let again = ctx.generate(&ids[prefix..], Some(&mut cache), &params, &abort, &mut |_| {}).expect("generate");
            println!("TRIM_GEN_IDS={:?}", again.tokens);
            println!("trimmed {excess} → cache offset {} | P={prefix} delta=1tok", cache.offset());
        }
    });
}
