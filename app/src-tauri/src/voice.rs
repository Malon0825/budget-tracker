//! Live voice, Rust side (PLAN §9A.5): the Kotlin `VoicePlugin` hears and speaks; this turns
//! each heard sentence into a turn of the same conversation the typed chat uses, and hands the
//! reply back sentence by sentence, each one past the number guard, with amounts in words.
//! No audio and no key passes through here (the key only on its way in, once).

use std::sync::atomic::Ordering;

use budget_db::diag::Event;
use budget_db::voice as store;
use serde::Serialize;
use serde_json::{Value, json};
use tauri::{AppHandle, Emitter, Manager, Runtime, State, plugin::{Builder, TauriPlugin}};

use crate::{AppState, with_db};

#[cfg(target_os = "android")]
pub struct VoiceHandle<R: Runtime>(pub tauri::plugin::PluginHandle<R>);

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("voice")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                let handle = _api.register_android_plugin("dev.budgettracker.app", "VoicePlugin")?;
                _app.manage(VoiceHandle(handle));
            }
            Ok(())
        })
        .build()
}

#[cfg(target_os = "android")]
async fn call(app: &AppHandle, cmd: &str, args: impl Serialize) -> Result<Value, String> {
    let h = app.state::<VoiceHandle<tauri::Wry>>();
    h.0.run_mobile_plugin_async::<Value>(cmd, args).await.map_err(|e| e.to_string())
}

#[cfg(not(target_os = "android"))]
async fn call(_: &AppHandle, _: &str, _: impl Serialize) -> Result<Value, String> {
    Err("Live voice runs only in the Android app.".into())
}

#[cfg(target_os = "android")]
fn speak(app: &AppHandle, turn: i64, text: &str, last: bool) {
    let h = app.state::<VoiceHandle<tauri::Wry>>();
    let _ = h.0.run_mobile_plugin::<Value>("speak", json!({ "turn": turn, "text": text, "last": last }));
}

#[cfg(not(target_os = "android"))]
fn speak(_: &AppHandle, _: i64, _: &str, _: bool) {}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatus {
    has_key: bool,
    /// On-device speech recognition for when Deepgram can't be used.
    offline_speech: bool,
    usage: store::Usage,
}

#[tauri::command]
pub async fn voice_status(app: AppHandle, state: State<'_, AppState>) -> Result<VoiceStatus, String> {
    let usage = with_db(&state, |db| store::usage(db.conn(), crate::now(db)).map_err(|e| e.to_string()))?;
    let s = call(&app, "status", ()).await.unwrap_or_default();
    Ok(VoiceStatus {
        has_key: s["hasKey"].as_bool().unwrap_or(false),
        offline_speech: s["offlineSpeech"].as_bool().unwrap_or(false),
        usage,
    })
}

/// Stores the key encrypted on the phone (Android Keystore). It is never read back.
#[tauri::command]
pub async fn voice_set_key(app: AppHandle, key: String) -> Result<(), String> {
    budget_db::diag::register_secret(&key);
    call(&app, "setKey", json!({ "key": key })).await.map(|_| ())
}

#[tauri::command]
pub async fn voice_clear_key(app: AppHandle) -> Result<(), String> {
    call(&app, "clearKey", ()).await.map(|_| ())
}

#[tauri::command]
pub fn voice_set_cap(state: State<'_, AppState>, text: String) -> Result<(), String> {
    with_db(&state, |db| store::set_cap(db.conn(), &text).map_err(|e| e.to_string()))
}

#[tauri::command]
pub async fn voice_mute(app: AppHandle, muted: bool) -> Result<(), String> {
    call(&app, "mute", json!({ "muted": muted })).await.map(|_| ())
}

#[tauri::command]
pub async fn voice_stop(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    drop_reply(&state);
    call(&app, "stop", ()).await.map(|_| ())
}

/// Opens a conversation: asks for the microphone if needed, then listens until `voice_stop`,
/// the app leaves the screen, or the engines fail.
#[tauri::command]
pub async fn voice_start(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let (terms, over) = with_db(&state, |db| {
        let c = db.conn();
        Ok((store::keyterms(c).map_err(|e| e.to_string())?, store::usage(c, crate::now(db)).map_err(|e| e.to_string())?.over_cap))
    })?;
    // The plugin counts turns from zero for each conversation.
    state.voice_turn.store(0, Ordering::SeqCst);
    let handle = app.clone();
    let channel: tauri::ipc::Channel<Value> = tauri::ipc::Channel::new(move |body| {
        if let tauri::ipc::InvokeResponseBody::Json(s) = body {
            if let Ok(v) = serde_json::from_str::<Value>(&s) {
                on_event(&handle, v);
            }
        }
        Ok(())
    });
    let r = call(&app, "start", json!({ "channel": channel, "keyterms": terms, "online": !over })).await;
    crate::diag::emit(match &r {
        Ok(_) => Event::new("voice", "start", "ok").data(json!({ "over_cap": over, "keyterms": terms.len() })),
        Err(e) => Event::new("voice", "start", "error").error("start", e.clone()),
    });
    r.map(|_| ())
}

/// Nothing more of the current reply is spoken, and the model stops writing it.
fn drop_reply(state: &State<'_, AppState>) {
    state.voice_turn.store(-1, Ordering::SeqCst);
    budget_ai::runtime::stop_generation();
}

fn on_event(app: &AppHandle, v: Value) {
    let state = app.state::<AppState>();
    let log = |stage: &str, status: &str, v: &Value| {
        let mut d = v.clone();
        if let Some(o) = d.as_object_mut() {
            o.remove("type");
        }
        crate::diag::emit(Event::new("voice", stage, status).data(d));
    };
    match v["type"].as_str().unwrap_or("") {
        "heard" => {
            let turn = v["turn"].as_i64().unwrap_or(0);
            let text = v["text"].as_str().unwrap_or("").to_string();
            state.voice_turn.store(turn, Ordering::SeqCst);
            budget_ai::runtime::stop_generation();
            crate::diag::emit(Event::new("voice", "heard", "ok").data(json!({ "turn": turn, "how": v["how"] })).text(json!({ "transcript": text })));
            let app = app.clone();
            // The model can take seconds: never on the plugin's thread.
            std::thread::spawn(move || answer(&app, turn, &text));
            return;
        }
        "interrupted" => {
            drop_reply(&state);
            log("barge_in", "ok", &v);
        }
        "usage" => {
            let (ms, chars) = (v["stt_ms"].as_i64().unwrap_or(0), v["tts_chars"].as_i64().unwrap_or(0));
            let _ = with_db(&state, |db| store::add_usage(db.conn(), crate::now(db), ms, chars).map_err(|e| e.to_string()));
            return;
        }
        "timing" => log("timing", "ok", &v),
        "engine" => log("engine", "ok", &v),
        "engine_down" => log("engine", "fallback", &v),
        "mic" => log("mic", "ok", &v),
        "error" => log("error", "error", &v),
        "ended" => {
            drop_reply(&state);
            log("ended", "ok", &v);
        }
        _ => {}
    }
    let _ = app.emit("voice", v);
}

fn answer(app: &AppHandle, turn: i64, heard: &str) {
    let state = app.state::<AppState>();
    let text = budget_ai::voice::clean(heard);
    let _ = app.emit("voice", json!({ "type": "me", "turn": turn, "text": text }));
    let current = || state.voice_turn.load(Ordering::SeqCst) == turn;
    let r = crate::converse(app, &text, "voice", &mut |s| {
        if current() {
            let _ = app.emit("voice", json!({ "type": "sentence", "turn": turn, "text": s }));
            speak(app, turn, &budget_core::speech::speakable(s), false);
        }
    });
    let reply = match r {
        Ok(r) => json!({ "type": "reply", "turn": turn, "reply": r, "cut": !current() }),
        Err(e) => {
            crate::diag::emit(Event::new("voice", "answer", "error").error("turn", e));
            let t = "Sorry, something went wrong with that one.";
            if current() {
                speak(app, turn, t, false);
            }
            json!({ "type": "reply", "turn": turn, "reply": { "text": t, "draft": null, "items": [], "answered": null, "logged": false }, "cut": false })
        }
    };
    let _ = app.emit("voice", reply);
    if current() {
        speak(app, turn, "", true);
    }
}
