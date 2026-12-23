//! The model with a deadline (PLAN §9A.5): a conversation never waits on a slow or busy
//! model. The work runs on its own thread; when its first words or the next ones take too
//! long, the caller gets a timeout and goes on with its rules and templates, and the late
//! run is told to stop.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use budget_ai::runtime::{GenStats, ModelError, Request, TextModel, stop_generation};
use tauri::{AppHandle, Manager};

use crate::{AppState, diag};

/// How long a caller waits.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// For another piece of work to let go of the model.
    pub busy: Duration,
    /// Until the first words.
    pub first: Duration,
    /// Between words.
    pub gap: Duration,
}

/// Someone is on the line, waiting to hear something.
pub const SPOKEN: Limits = Limits { busy: Duration::from_millis(500), first: Duration::from_secs(8), gap: Duration::from_secs(4) };
/// Typed: a little more room, on top of each call's own time limit.
pub const TYPED: Limits = Limits { busy: Duration::from_secs(3), first: Duration::from_secs(25), gap: Duration::from_secs(10) };

pub struct Patient {
    app: AppHandle,
    feature: &'static str,
    limits: Limits,
    name: String,
    ready: bool,
    stats: Option<GenStats>,
}

enum Msg {
    Piece(String),
    Done(Result<String, ModelError>, Option<GenStats>),
}

impl Patient {
    pub fn new(app: &AppHandle, feature: &'static str, limits: Limits) -> Self {
        let state = app.state::<AppState>();
        let until = Instant::now() + limits.busy;
        let (name, ready) = loop {
            if let Ok(m) = state.model.try_lock() {
                break (m.name().to_string(), m.available());
            }
            if Instant::now() >= until {
                break ("busy".into(), false);
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        Patient { app: app.clone(), feature, limits, name, ready, stats: None }
    }
}

impl TextModel for Patient {
    fn name(&self) -> &str {
        &self.name
    }

    fn available(&self) -> bool {
        self.ready
    }

    fn last_stats(&self) -> Option<GenStats> {
        self.stats
    }

    fn complete(&mut self, req: &Request<'_>, on_token: &mut dyn FnMut(&str)) -> Result<String, ModelError> {
        self.stats = None;
        if !self.ready {
            return Err(ModelError::Unavailable);
        }
        let (tx, rx) = channel();
        let given_up = Arc::new(AtomicBool::new(false));
        let (app, feature, late) = (self.app.clone(), self.feature, given_up.clone());
        let (system, prompt, schema) = (req.system.to_string(), req.prompt.to_string(), req.json_schema.map(str::to_string));
        let (max_tokens, max_ms) = (req.max_tokens, req.max_ms);
        std::thread::spawn(move || {
            let _scope = diag::scope(feature);
            let state = app.state::<AppState>();
            let Ok(mut m) = state.model.lock() else { return };
            if late.load(Ordering::SeqCst) {
                return;
            }
            let req = Request { system: &system, prompt: &prompt, json_schema: schema.as_deref(), max_tokens, max_ms };
            let out = m.complete(&req, &mut |t| {
                let _ = tx.send(Msg::Piece(t.to_string()));
            });
            let _ = tx.send(Msg::Done(out, m.last_stats()));
        });
        let mut wait = self.limits.first;
        loop {
            match rx.recv_timeout(wait) {
                Ok(Msg::Piece(t)) => {
                    on_token(&t);
                    wait = self.limits.gap;
                }
                Ok(Msg::Done(out, stats)) => {
                    self.stats = stats;
                    return out;
                }
                Err(RecvTimeoutError::Timeout) => {
                    given_up.store(true, Ordering::SeqCst);
                    stop_generation();
                    // The rest of this turn doesn't try again.
                    self.ready = false;
                    return Err(ModelError::Timeout);
                }
                Err(RecvTimeoutError::Disconnected) => return Err(ModelError::Unavailable),
            }
        }
    }
}
