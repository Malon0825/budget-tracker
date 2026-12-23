//! Bridge to the Kotlin `SecurePlugin` (Keystore-wrapped DB key, biometric app lock).
//! On desktop (dev only) a key file in the app data folder stands in for the Keystore.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, Runtime, plugin::{Builder, TauriPlugin}};

#[cfg(target_os = "android")]
pub struct SecureHandle<R: Runtime>(pub tauri::plugin::PluginHandle<R>);

#[cfg(target_os = "android")]
#[derive(Debug, Deserialize)]
struct KeyResponse {
    key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockStatus {
    pub biometric: bool,
    pub device_credential: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnlockResult {
    pub ok: bool,
    #[serde(default)]
    pub method: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

pub fn init<R: Runtime>() -> TauriPlugin<R> {
    Builder::new("secure")
        .setup(|_app, _api| {
            #[cfg(target_os = "android")]
            {
                let handle = _api.register_android_plugin("dev.budgettracker.app", "SecurePlugin")?;
                _app.manage(SecureHandle(handle));
            }
            Ok(())
        })
        .build()
}

/// The 64-hex-character database key.
pub async fn db_key_hex<R: Runtime>(app: &AppHandle<R>) -> Result<String, String> {
    #[cfg(target_os = "android")]
    {
        let h = app.state::<SecureHandle<R>>();
        let r: KeyResponse = h.0.run_mobile_plugin_async("dbKey", ()).await.map_err(|e| e.to_string())?;
        Ok(r.key)
    }
    #[cfg(not(target_os = "android"))]
    {
        desktop_dev_key(app)
    }
}

#[cfg(not(target_os = "android"))]
fn desktop_dev_key<R: Runtime>(app: &AppHandle<R>) -> Result<String, String> {
    // Desktop runs are for UI work only; the app ships on Android.
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join("dev-db.key");
    if let Ok(k) = std::fs::read_to_string(&path) {
        return Ok(k.trim().to_string());
    }
    let mut bytes = [0u8; 32];
    getrandom_fill(&mut bytes)?;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    std::fs::write(&path, &hex).map_err(|e| e.to_string())?;
    Ok(hex)
}

#[cfg(not(target_os = "android"))]
fn getrandom_fill(buf: &mut [u8]) -> Result<(), String> {
    // Good enough for a desktop dev key: mixes time and address entropy through std's SipHash.
    use std::hash::{BuildHasher, Hasher};
    for chunk in buf.chunks_mut(8) {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?.as_nanos());
        let v = h.finish().to_le_bytes();
        chunk.copy_from_slice(&v[..chunk.len()]);
    }
    Ok(())
}

pub async fn lock_status<R: Runtime>(app: &AppHandle<R>) -> Result<LockStatus, String> {
    #[cfg(target_os = "android")]
    {
        let h = app.state::<SecureHandle<R>>();
        h.0.run_mobile_plugin_async("lockStatus", ()).await.map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Ok(LockStatus { biometric: false, device_credential: false })
    }
}

pub async fn authenticate<R: Runtime>(app: &AppHandle<R>) -> Result<UnlockResult, String> {
    #[cfg(target_os = "android")]
    {
        let h = app.state::<SecureHandle<R>>();
        h.0.run_mobile_plugin_async("authenticate", ()).await.map_err(|e| e.to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = app;
        Ok(UnlockResult { ok: true, method: Some("none".into()), error: None })
    }
}
