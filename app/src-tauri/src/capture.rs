//! Bridge to the Kotlin `CapturePlugin`: drains queued payment notifications, SMS and
//! shared texts so Rust can parse and log them (PLAN §9B.1). Desktop: nothing queued.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Runtime, plugin::{Builder, TauriPlugin}};
#[cfg(target_os = "android")]
use tauri::Manager;

#[cfg(target_os = "android")]
pub struct CaptureHandle<R: Runtime>(pub tauri::plugin::PluginHandle<R>);

#[derive(Debug, Clone, Deserialize)]
pub struct Queued {
    pub source: String,
    pub sender: String,
    pub text: String,
}

#[derive(Debug, Deserialize)]
struct Drained {
    items: Vec<Queued>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CaptureStatus {
    pub notifications: bool,
    #[serde(default)]
    pub sms: bool,
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("capture")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                let handle = _api.register_android_plugin("dev.budgettracker.app", "CapturePlugin")?;
                _app.manage(CaptureHandle(handle));
            }
            Ok(())
        })
        .build()
}

pub async fn drain<R: Runtime>(app: &AppHandle<R>) -> Result<Vec<Queued>, String> {
    #[cfg(target_os = "android")]
    {
        let h = app.state::<CaptureHandle<R>>();
        let d: Drained = h.0.run_mobile_plugin_async("drain", ()).await.map_err(|e| e.to_string())?;
        Ok(d.items)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, Drained { items: Vec::new() });
        Ok(Vec::new())
    }
}

pub async fn status<R: Runtime>(app: &AppHandle<R>) -> Result<CaptureStatus, String> {
    #[cfg(target_os = "android")]
    {
        let h = app.state::<CaptureHandle<R>>();
        h.0.run_mobile_plugin_async("status", ()).await.map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Ok(CaptureStatus::default())
    }
}

pub async fn request_sms<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let h = app.state::<CaptureHandle<R>>();
        let _: serde_json::Value = h.0.run_mobile_plugin_async("requestSms", ()).await.map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
    }
    Ok(())
}

pub async fn open_settings<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let h = app.state::<CaptureHandle<R>>();
        let _: serde_json::Value = h.0.run_mobile_plugin_async("openSettings", ()).await.map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
    }
    Ok(())
}
