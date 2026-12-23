// Prevents an extra console window on Windows in release. The app ships on Android only,
// but the desktop target is kept buildable for `cargo check` and quick UI runs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    budget_tracker_lib::run()
}
