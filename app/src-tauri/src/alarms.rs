//! Bridge to the Kotlin `AlarmPlugin` (local reminders, re-armed after a reboot).
//! Desktop dev builds have no alarms: scheduling is a no-op there.

use budget_db::reminders::Reminder;
use serde::Serialize;
use tauri::{AppHandle, Runtime, plugin::{Builder, TauriPlugin}};
#[cfg(target_os = "android")]
use tauri::Manager;

#[cfg(target_os = "android")]
pub struct AlarmHandle<R: Runtime>(pub tauri::plugin::PluginHandle<R>);

#[derive(Serialize)]
struct ScheduleArgs<'a> {
    reminders: &'a [Reminder],
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("alarms")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                let handle = _api.register_android_plugin("dev.budgettracker.app", "AlarmPlugin")?;
                _app.manage(AlarmHandle(handle));
            }
            Ok(())
        })
        .build()
}

/// Replaces every scheduled reminder with `list`.
pub async fn schedule<R: Runtime>(app: &AppHandle<R>, list: &[Reminder]) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let h = app.state::<AlarmHandle<R>>();
        let _: serde_json::Value = h.0.run_mobile_plugin_async("schedule", ScheduleArgs { reminders: list }).await.map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, ScheduleArgs { reminders: list });
    }
    Ok(())
}

/// Asks for the notification permission (Android 13+), once the user turned reminders on.
pub async fn request_permission<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    #[cfg(target_os = "android")]
    {
        let h = app.state::<AlarmHandle<R>>();
        let _: serde_json::Value = h.0.run_mobile_plugin_async("requestPermission", ()).await.map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
    }
    Ok(())
}

#[derive(serde::Serialize)]
struct StatusArgs<'a> {
    status: &'a str,
    icon: &'a str,
    word: &'a str,
    line: &'a str,
}

/// Today's status for the home-screen widget. A word and an icon only: a home screen is
/// visible to anyone, so no amount ever leaves the encrypted database this way.
pub async fn widget_status<R: Runtime>(app: &AppHandle<R>, status: &str, icon: &str, word: &str, line: &str) -> Result<(), String> {
    let args = StatusArgs { status, icon, word, line };
    #[cfg(target_os = "android")]
    {
        let h = app.state::<AlarmHandle<R>>();
        let _: serde_json::Value = h.0.run_mobile_plugin_async("status", args).await.map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, args.status, args.icon, args.word, args.line);
    }
    Ok(())
}

/// What the tile, the widget or a notification asked to open, once.
pub async fn take_open<R: Runtime>(app: &AppHandle<R>) -> Result<Option<String>, String> {
    #[cfg(target_os = "android")]
    {
        let h = app.state::<AlarmHandle<R>>();
        let v: serde_json::Value = h.0.run_mobile_plugin_async("takeOpen", ()).await.map_err(|e| e.to_string())?;
        Ok(v["open"].as_str().map(str::to_string))
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Ok(None)
    }
}
