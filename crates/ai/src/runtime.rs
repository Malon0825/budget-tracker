//! The model runtime behind a trait (PLAN §9A.2): `llama-cpp-2` on the CPU first, swappable
//! for an NPU or LiteRT-LM backend later. Callers never depend on a backend, and every
//! feature works with [`NoModel`] (§12.1 rule 3: every AI feature has a non-AI fallback).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

static STOP: AtomicBool = AtomicBool::new(false);

/// Ends the generation running now (the user talked over the reply, §9A.5). The next one
/// starts normally.
pub fn stop_generation() {
    STOP.store(true, Ordering::Relaxed);
}

/// For runtimes: called when a generation starts.
pub fn begin_generation() {
    STOP.store(false, Ordering::Relaxed);
}

/// For runtimes: checked between tokens.
pub fn stopped() -> bool {
    STOP.load(Ordering::Relaxed)
}

/// One generation request. Always temperature 0 with thinking off (§9A.1 rule 3).
#[derive(Debug, Clone)]
pub struct Request<'a> {
    pub system: &'a str,
    pub prompt: &'a str,
    /// A JSON schema the output must follow (grammar-constrained), or free text when `None`.
    pub json_schema: Option<&'a str>,
    pub max_tokens: u32,
    /// Time limit for the whole call in ms (0 = none). Past it the runtime stops and returns
    /// [`ModelError::Timeout`], so the caller falls back to its rules or template instead of
    /// leaving the screen waiting (a 2B model under the emulator's ARM translation ran for
    /// minutes on one chat reply).
    pub max_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    /// No model downloaded (or it was released under memory pressure and failed to reload).
    Unavailable,
    Failed(String),
    /// Ran past [`Request::max_ms`].
    Timeout,
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ModelError::Unavailable => write!(f, "no model loaded"),
            ModelError::Failed(e) => write!(f, "model failed: {e}"),
            ModelError::Timeout => write!(f, "model took too long"),
        }
    }
}

/// Timings of the last generation, for the diagnostics log (PLAN §9C).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct GenStats {
    pub prompt_tokens: u32,
    pub output_tokens: u32,
    /// Prompt processing (prefill) time.
    pub prefill_ms: u64,
    /// From the start of the call to the first output token.
    pub ttft_ms: u64,
    pub decode_ms: u64,
    pub total_ms: u64,
}

impl GenStats {
    pub fn prefill_tps(&self) -> Option<f64> {
        (self.prefill_ms > 0).then(|| self.prompt_tokens as f64 * 1000.0 / self.prefill_ms as f64)
    }
    pub fn decode_tps(&self) -> Option<f64> {
        (self.decode_ms > 0 && self.output_tokens > 0).then(|| self.output_tokens as f64 * 1000.0 / self.decode_ms as f64)
    }
}

/// How a model runs (logged with its load and every generation).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RuntimeInfo {
    /// e.g. "llama.cpp (llama-cpp-2 0.1.161)".
    pub engine: String,
    /// cpu, gpu, npu.
    pub backend: String,
    pub threads: i32,
    pub n_ctx: u32,
}

pub trait TextModel: Send {
    /// Model name as stored with every extraction (`ai_extractions.model_name`).
    fn name(&self) -> &str;
    /// Generates text, passing each new piece to `on_token` as it arrives (streamed replies),
    /// and returns the whole output.
    fn complete(&mut self, req: &Request<'_>, on_token: &mut dyn FnMut(&str)) -> Result<String, ModelError>;
    fn available(&self) -> bool {
        true
    }
    /// Timings of the last `complete` call, when the runtime measures them.
    fn last_stats(&self) -> Option<GenStats> {
        None
    }
    fn runtime(&self) -> Option<RuntimeInfo> {
        None
    }
}

/// No model downloaded: every call fails, so callers use their rules and templates.
#[derive(Debug, Default)]
pub struct NoModel;

impl TextModel for NoModel {
    fn name(&self) -> &str {
        "none"
    }
    fn complete(&mut self, _: &Request<'_>, _: &mut dyn FnMut(&str)) -> Result<String, ModelError> {
        Err(ModelError::Unavailable)
    }
    fn available(&self) -> bool {
        false
    }
}

/// Replays canned outputs in order: for tests and for replaying a bake-off run.
#[derive(Debug, Default)]
pub struct Scripted {
    pub outputs: VecDeque<String>,
    /// The prompts it was given, for assertions.
    pub seen: Vec<String>,
    pub stats: Option<GenStats>,
}

impl Scripted {
    pub fn new<I: IntoIterator<Item = S>, S: Into<String>>(outputs: I) -> Self {
        Scripted { outputs: outputs.into_iter().map(Into::into).collect(), seen: Vec::new(), stats: None }
    }
}

impl TextModel for Scripted {
    fn name(&self) -> &str {
        "scripted"
    }
    fn complete(&mut self, req: &Request<'_>, on_token: &mut dyn FnMut(&str)) -> Result<String, ModelError> {
        self.seen.push(req.prompt.to_string());
        let out = self.outputs.pop_front().ok_or(ModelError::Unavailable)?;
        // Stream word by word, like a real model.
        let mut n = 0;
        for piece in out.split_inclusive(' ') {
            on_token(piece);
            n += 1;
        }
        // Word counts stand in for tokens, so the diagnostics path is exercised in tests.
        self.stats = Some(GenStats { prompt_tokens: req.prompt.split_whitespace().count() as u32, output_tokens: n, ..Default::default() });
        Ok(out)
    }
    fn last_stats(&self) -> Option<GenStats> {
        self.stats
    }
}

/// One image reading (PLAN §9A.3): the receipt photo plus a text prompt (ML Kit's rows as a
/// hint). Always temperature 0, JSON-schema output.
#[derive(Debug, Clone)]
pub struct VisionRequest<'a> {
    pub system: &'a str,
    pub prompt: &'a str,
    /// The image file's bytes (JPEG or PNG).
    pub image: &'a [u8],
    pub json_schema: &'a str,
    pub max_tokens: u32,
    pub max_ms: u64,
}

/// A vision-language model (LFM3-VL-2B, or Qwen3.5-2B with its vision encoder). Loaded only
/// for a scan and released after it.
pub trait VisionModel: Send {
    fn name(&self) -> &str;
    fn read(&mut self, req: &VisionRequest<'_>) -> Result<String, ModelError>;
    fn last_stats(&self) -> Option<GenStats> {
        None
    }
}

impl VisionModel for Scripted {
    fn name(&self) -> &str {
        "scripted"
    }
    fn read(&mut self, req: &VisionRequest<'_>) -> Result<String, ModelError> {
        self.seen.push(req.prompt.to_string());
        let out = self.outputs.pop_front().ok_or(ModelError::Unavailable)?;
        self.stats = Some(GenStats { prompt_tokens: req.prompt.split_whitespace().count() as u32, output_tokens: out.split_whitespace().count() as u32, ..Default::default() });
        if out == "TIMEOUT" {
            return Err(ModelError::Timeout);
        }
        Ok(out)
    }
    fn last_stats(&self) -> Option<GenStats> {
        self.stats
    }
}
