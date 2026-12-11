//! Summaries: facts-verified pipeline, DeepSeek client, live-context LLM engine.
//!
//! Ports `Services/Summary/{SummaryService,SummaryPrompts,DeepSeekClient,LiveLLM}.swift`,
//! `Core/Summary/LiveContext.swift` and the UI-free part of `App/LiveContextEngine.swift`.
//! See `API.md` and `PORTING_NOTES.md`.

pub mod deepseek;
pub mod live_context;
pub mod live_engine;
pub mod live_llm;
pub mod prompts;
#[rustfmt::skip]
mod prompts_gen;
pub mod service;
mod qos;
mod text;

pub use deepseek::{ClientError, DeepSeekClient, StreamEvent};
pub use live_context::LiveContext;
pub use live_engine::{LiveContextEngine, LiveContextEntry, LiveEvent, LiveSettings, Phase, live_log};
pub use live_llm::LiveLLM;
pub use service::{SummaryEvent, SummaryService, SummaryStatus};
/// `ThinkStripper` (SS:358-367) lives in ember-llm; re-exported for callers.
pub use ember_llm::think_stripper;
