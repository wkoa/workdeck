//! Native desktop executable entrypoint for Workdeck (Tauri 2).

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    workdeck_desktop_lib::run();
}
