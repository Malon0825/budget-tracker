//! `llama-cpp-2` backend for [`TextModel`] (PLAN §9A.2): CPU, greedy (temperature 0),
//! JSON-schema output through a llama.cpp grammar, thinking stripped. Built only with the
//! `llm` feature so tests and host builds don't compile llama.cpp.

use std::num::NonZeroU32;
use std::path::Path;
use std::sync::OnceLock;

use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{LlamaChatMessage, LlamaModel};
use llama_cpp_2::sampling::LlamaSampler;

use std::time::Instant;

use crate::runtime::{GenStats, ModelError, Request, RuntimeInfo, TextModel, VisionModel, VisionRequest};

/// The kernels are built for one instruction set (`GGML_CPU_ARM_ARCH`, scripts/android-env.sh);
/// on a CPU without it llama.cpp would crash the app, so no model loads there.
#[cfg(target_arch = "aarch64")]
fn cpu_ok() -> bool {
    let built = option_env!("GGML_CPU_ARM_ARCH").unwrap_or("");
    (!built.contains("i8mm") || std::arch::is_aarch64_feature_detected!("i8mm"))
        && (!built.contains("dotprod") || std::arch::is_aarch64_feature_detected!("dotprod"))
        && (!built.contains("fp16") || std::arch::is_aarch64_feature_detected!("fp16"))
}

#[cfg(not(target_arch = "aarch64"))]
fn cpu_ok() -> bool {
    true
}

/// llama.cpp's backend can be initialised once per process.
fn backend() -> Result<&'static LlamaBackend, ModelError> {
    if !cpu_ok() {
        return Err(ModelError::Failed("this phone's processor lacks the instructions the model needs".into()));
    }
    static B: OnceLock<Option<LlamaBackend>> = OnceLock::new();
    B.get_or_init(|| {
        let mut b = LlamaBackend::init().ok()?;
        // LLAMA_LOG=1 keeps llama.cpp's own log on stderr (host bake-off debugging).
        if std::env::var_os("LLAMA_LOG").is_none() {
            b.void_logs();
        }
        Some(b)
    })
    .as_ref()
    .ok_or_else(|| ModelError::Failed("llama backend init".into()))
}

pub struct LlamaText {
    model: LlamaModel,
    name: String,
    threads: i32,
    n_ctx: u32,
    stats: Option<GenStats>,
    /// `<think>` / `</think>` when they are single tokens: never sampled, since thinking is off
    /// (LFM3 still wrote reasoning and a stray `</think>` into a coach line in the bake-off).
    banned: Vec<llama_cpp_2::token::LlamaToken>,
}

impl LlamaText {
    /// Loads a GGUF file (memory-mapped). `threads`: the big cores to use (4 on most phones).
    pub fn load(path: &Path, name: &str, threads: i32) -> Result<Self, ModelError> {
        let b = backend()?;
        let model = LlamaModel::load_from_file(b, path, &LlamaModelParams::default()).map_err(|e| ModelError::Failed(e.to_string()))?;
        let banned = ["<think>", "</think>"]
            .iter()
            .filter_map(|t| {
                let v = model.vocab().tokenize(t.as_bytes(), false, true);
                (v.len() == 1).then(|| v[0])
            })
            .collect();
        Ok(LlamaText { model, name: name.to_string(), threads: threads.max(1), n_ctx: 2048, stats: None, banned })
    }

    /// The full prompt as the model sees it (template applied, thinking off).
    pub fn prompt_text(&self, req: &Request<'_>) -> Result<String, ModelError> {
        let f = |e: &dyn std::fmt::Display| ModelError::Failed(e.to_string());
        let msgs = vec![
            LlamaChatMessage::new("system".into(), req.system.into()).map_err(|e| f(&e))?,
            LlamaChatMessage::new("user".into(), req.prompt.into()).map_err(|e| f(&e))?,
        ];
        match self.model.chat_template(None) {
            Ok(t) => {
                let p = self.model.apply_chat_template(&t, &msgs, true).map_err(|e| f(&e))?;
                Ok(format!("{p}{}", no_thinking(t.to_str().unwrap_or(""), &p)))
            }
            // No template in the file: a plain transcript.
            Err(_) => Ok(format!("{}\n\n{}\n", req.system, req.prompt)),
        }
    }
}

const PREFILL_CHUNK: usize = 64;

struct Generated {
    out: String,
    n_out: u32,
    ttft_ms: u64,
    decode_ms: u64,
    timed_out: bool,
}

/// Greedy decoding after the prompt is in `ctx` (its last position `pos - 1` has logits):
/// grammar when there is a schema, think tokens banned, time limit checked every step.
#[allow(clippy::too_many_arguments)]
fn generate(
    model: &LlamaModel,
    banned: &[llama_cpp_2::token::LlamaToken],
    ctx: &mut llama_cpp_2::context::LlamaContext<'_>,
    mut pos: i32,
    json_schema: Option<&str>,
    max_tokens: u32,
    max_ms: u64,
    t0: Instant,
    on_token: &mut dyn FnMut(&str),
) -> Result<Generated, ModelError> {
    let fail = |e: &dyn std::fmt::Display| ModelError::Failed(e.to_string());
    let vocab = model.vocab();
    let bias: Vec<_> = banned.iter().map(|t| llama_cpp_2::token::logit_bias::LlamaLogitBias::new(*t, f32::NEG_INFINITY)).collect();
    let mut chain = Vec::new();
    if !bias.is_empty() {
        chain.push(LlamaSampler::logit_bias(model.n_vocab(), &bias));
    }
    if let Some(schema) = json_schema {
        let gbnf = llama_cpp_2::json_schema_to_grammar(schema).map_err(|e| fail(&e))?;
        chain.push(LlamaSampler::grammar(model, &gbnf, "root").map_err(|e| fail(&e))?);
    }
    chain.push(LlamaSampler::greedy());
    let mut sampler = LlamaSampler::chain_simple(chain);
    let mut batch = LlamaBatch::new(8, 1);
    let mut out = String::new();
    let mut pending: Vec<u8> = Vec::new();
    let t_dec = Instant::now();
    let (mut ttft_ms, mut n_out, mut timed_out) = (0, 0u32, false);
    let late = |t0: Instant| crate::runtime::stopped() || max_ms > 0 && t0.elapsed().as_millis() as u64 > max_ms;
    for _ in 0..max_tokens {
        if late(t0) {
            timed_out = true;
            break;
        }
        // -1: the last position that has logits (the prompt's last token, then each new one).
        let tok = sampler.sample(ctx, -1);
        if vocab.is_eog(tok) {
            break;
        }
        if n_out == 0 {
            ttft_ms = t0.elapsed().as_millis() as u64;
        }
        n_out += 1;
        // A token may end mid-character: hold bytes until they form valid UTF-8.
        pending.extend(vocab.token_to_piece(tok, false, None));
        match std::str::from_utf8(&pending) {
            Ok(s) => {
                on_token(s);
                out.push_str(s);
                pending.clear();
            }
            Err(e) if e.error_len().is_some() => pending.clear(),
            Err(_) => {}
        }
        batch.clear();
        batch.add(tok, pos, &[0], true).map_err(|e| fail(&e))?;
        pos += 1;
        ctx.decode(&mut batch).map_err(|e| fail(&e))?;
    }
    Ok(Generated { out, n_out, ttft_ms, decode_ms: t_dec.elapsed().as_millis() as u64, timed_out })
}

/// A vision-language model (PLAN §9A.3): the GGUF weights plus its mmproj image encoder,
/// through llama.cpp's mtmd. Loaded for a scan and dropped after it.
pub struct LlamaVision {
    model: LlamaModel,
    mtmd: llama_cpp_2::mtmd::MtmdContext,
    name: String,
    threads: i32,
    stats: Option<GenStats>,
    banned: Vec<llama_cpp_2::token::LlamaToken>,
}

impl LlamaVision {
    pub fn load(model: &Path, mmproj: &Path, name: &str, threads: i32) -> Result<Self, ModelError> {
        let f = |e: &dyn std::fmt::Display| ModelError::Failed(e.to_string());
        let b = backend()?;
        let m = LlamaModel::load_from_file(b, model, &LlamaModelParams::default()).map_err(|e| f(&e))?;
        let params = llama_cpp_2::mtmd::MtmdContextParams {
            use_gpu: false,
            print_timings: false,
            n_threads: threads.max(1),
            media_marker: std::ffi::CString::new(llama_cpp_2::mtmd::mtmd_default_marker()).map_err(|e| f(&e))?,
            image_min_tokens: -1,
            image_max_tokens: -1,
        };
        let mtmd = llama_cpp_2::mtmd::MtmdContext::init_from_file(&mmproj.to_string_lossy(), &m, &params).map_err(|e| f(&e))?;
        if !mtmd.support_vision() {
            return Err(ModelError::Failed("mmproj has no vision encoder".into()));
        }
        let banned = ["<think>", "</think>"]
            .iter()
            .filter_map(|t| {
                let v = m.vocab().tokenize(t.as_bytes(), false, true);
                (v.len() == 1).then(|| v[0])
            })
            .collect();
        Ok(LlamaVision { model: m, mtmd, name: name.to_string(), threads: threads.max(1), stats: None, banned })
    }
}

impl VisionModel for LlamaVision {
    fn name(&self) -> &str {
        &self.name
    }

    fn last_stats(&self) -> Option<GenStats> {
        self.stats
    }

    fn read(&mut self, req: &VisionRequest<'_>) -> Result<String, ModelError> {
        use llama_cpp_2::mtmd::{MtmdBitmap, MtmdInputText, mtmd_default_marker};
        let t0 = Instant::now();
        self.stats = None;
        let f = |e: &dyn std::fmt::Display| ModelError::Failed(e.to_string());
        let b = backend()?;
        let user = format!("{}\n{}", mtmd_default_marker(), req.prompt);
        let msgs = vec![
            LlamaChatMessage::new("system".into(), req.system.into()).map_err(|e| f(&e))?,
            LlamaChatMessage::new("user".into(), user).map_err(|e| f(&e))?,
        ];
        let t = self.model.chat_template(None).map_err(|e| f(&e))?;
        let p = self.model.apply_chat_template(&t, &msgs, true).map_err(|e| f(&e))?;
        let prompt = format!("{p}{}", no_thinking(t.to_str().unwrap_or(""), &p));
        let bitmap = MtmdBitmap::from_buffer(&self.mtmd, req.image, false).map_err(|e| f(&e))?;
        let chunks = self.mtmd.tokenize(MtmdInputText { text: prompt, add_special: true, parse_special: true }, &[&bitmap]).map_err(|e| f(&e))?;
        let n_prompt = chunks.total_tokens();
        let n_ctx = (n_prompt as u32 + req.max_tokens + 16).next_multiple_of(256);
        let params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(n_ctx))
            .with_n_batch(512)
            .with_n_ubatch(512)
            .with_n_threads(self.threads)
            .with_n_threads_batch(self.threads);
        let mut ctx = self.model.new_context(b, params).map_err(|e| f(&e))?;
        // The image is encoded in one call (no time check inside it); the limit applies after.
        let n_past = chunks.eval_chunks(&mut self.mtmd, &mut ctx, 0, 0, 512, true).map_err(|e| f(&e))?;
        let prefill_ms = t0.elapsed().as_millis() as u64;
        if req.max_ms > 0 && prefill_ms > req.max_ms {
            self.stats = Some(GenStats { prompt_tokens: n_prompt as u32, prefill_ms, total_ms: prefill_ms, ..Default::default() });
            return Err(ModelError::Timeout);
        }
        let g = generate(&self.model, &self.banned, &mut ctx, n_past, Some(req.json_schema), req.max_tokens, req.max_ms, t0, &mut |_| {})?;
        self.stats = Some(GenStats { prompt_tokens: n_prompt as u32, output_tokens: g.n_out, prefill_ms, ttft_ms: g.ttft_ms, decode_ms: g.decode_ms, total_ms: t0.elapsed().as_millis() as u64 });
        if g.timed_out {
            return Err(ModelError::Timeout);
        }
        Ok(strip_thinking(&g.out))
    }
}

/// Past the request's time limit (0 = none).
fn over(req: &Request<'_>, t0: Instant) -> bool {
    crate::runtime::stopped() || req.max_ms > 0 && t0.elapsed().as_millis() as u64 > req.max_ms
}

/// llama.cpp fills the built-in template without the Jinja `enable_thinking` switch, so a
/// model whose template thinks by default (LFM3) would spend the reply's tokens thinking.
/// This appends the empty think block the model's own template writes when thinking is off.
fn no_thinking(template: &str, prompt: &str) -> &'static str {
    if !template.contains("</think>") || prompt.trim_end().ends_with("</think>") {
        ""
    } else if template.contains("<think></think>") {
        "<think></think>"
    } else {
        "<think>\n\n</think>\n\n"
    }
}

/// Drops a `<think>…</think>` block some models emit even when asked not to.
pub fn strip_thinking(s: &str) -> String {
    match (s.find("<think>"), s.find("</think>")) {
        (Some(a), Some(b)) if b > a => format!("{}{}", &s[..a], &s[b + "</think>".len()..]).trim().to_string(),
        _ => s.trim().to_string(),
    }
}

impl TextModel for LlamaText {
    fn name(&self) -> &str {
        &self.name
    }

    fn last_stats(&self) -> Option<GenStats> {
        self.stats
    }

    fn runtime(&self) -> Option<RuntimeInfo> {
        Some(RuntimeInfo { engine: "llama.cpp (llama-cpp-2 0.1.162, git fb453e2)".into(), backend: "cpu".into(), threads: self.threads, n_ctx: self.n_ctx })
    }

    fn complete(&mut self, req: &Request<'_>, on_token: &mut dyn FnMut(&str)) -> Result<String, ModelError> {
        crate::runtime::begin_generation();
        let t0 = Instant::now();
        self.stats = None;
        let fail = |e: &dyn std::fmt::Display| ModelError::Failed(e.to_string());
        let b = backend()?;
        let prompt = self.prompt_text(req)?;
        let vocab = self.model.vocab();
        // add_special: BOS when the model wants one (LFM3 does, Qwen doesn't).
        let tokens = vocab.tokenize(prompt.as_bytes(), true, true);
        if tokens.is_empty() || tokens.len() as u32 + req.max_tokens > self.n_ctx {
            return Err(ModelError::Failed("prompt too long".into()));
        }
        let params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(self.n_ctx))
            .with_n_batch(512)
            .with_n_threads(self.threads)
            .with_n_threads_batch(self.threads);
        let mut ctx = self.model.new_context(b, params).map_err(|e| fail(&e))?;

        let mut batch = LlamaBatch::new(512, 1);
        // Feed the prompt in small chunks, logits only for the last token: the time limit is
        // checked between chunks (one 512-token chunk ran for minutes under the emulator's ARM
        // translation before any check could run). 64 tokens is about a second on a phone CPU.
        let last = tokens.len() - 1;
        for (start, chunk) in tokens.chunks(PREFILL_CHUNK).enumerate().map(|(i, c)| (i * PREFILL_CHUNK, c)) {
            batch.clear();
            for (j, t) in chunk.iter().enumerate() {
                let pos = start + j;
                batch.add(*t, pos as i32, &[0], pos == last).map_err(|e| fail(&e))?;
            }
            ctx.decode(&mut batch).map_err(|e| fail(&e))?;
            if over(req, t0) {
                self.stats = Some(GenStats { prompt_tokens: tokens.len() as u32, prefill_ms: t0.elapsed().as_millis() as u64, total_ms: t0.elapsed().as_millis() as u64, ..Default::default() });
                return Err(ModelError::Timeout);
            }
        }
        let prefill_ms = t0.elapsed().as_millis() as u64;

        let g = generate(&self.model, &self.banned, &mut ctx, tokens.len() as i32, req.json_schema, req.max_tokens, req.max_ms, t0, on_token)?;
        self.stats = Some(GenStats { prompt_tokens: tokens.len() as u32, output_tokens: g.n_out, prefill_ms, ttft_ms: g.ttft_ms, decode_ms: g.decode_ms, total_ms: t0.elapsed().as_millis() as u64 });
        let (out, timed_out) = (g.out, g.timed_out);
        if timed_out {
            return Err(ModelError::Timeout);
        }
        Ok(strip_thinking(&out))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn strips_thinking() {
        assert_eq!(super::strip_thinking("<think>\n</think>\n\nHi."), "Hi.");
        assert_eq!(super::strip_thinking("Hi."), "Hi.");
    }

    #[test]
    fn thinking_off_in_the_models_own_form() {
        let lfm3 = r#"{{- "<|im_start|>assistant\n" -}}{%- if enable_thinking -%}{{- "<think>" -}}{%- else -%}{{- "<think></think>" -}}{%- endif -%}"#;
        let qwen = r#"{{- '<|im_start|>assistant\n' }}{%- if enable_thinking %}{{- '<think>\n' }}{%- else %}{{- '<think>\n\n</think>\n\n' }}{%- endif %}"#;
        let p = "<|im_start|>assistant\n";
        assert_eq!(super::no_thinking(lfm3, p), "<think></think>");
        assert_eq!(super::no_thinking(qwen, p), "<think>\n\n</think>\n\n");
        assert_eq!(super::no_thinking(qwen, "<|im_start|>assistant\n<think>\n\n</think>\n\n"), "");
        assert_eq!(super::no_thinking("{{ chatml }}", p), "");
    }
}
