//! On-device AI (PLAN §9A). The model never computes or invents numbers: Rust computes the
//! facts, the model only words them, and every reply passes the number guard (§9A.5)
//! before it is shown, with a template as the fallback.

pub mod capture;
pub mod coach;
pub mod eval;
pub mod guard;
pub mod intent;
#[cfg(feature = "llm")]
pub mod llama;
pub mod models;
pub mod quickadd;
pub mod receipt;
pub mod reply;
pub mod runtime;
pub mod toolcall;
pub mod voice;
