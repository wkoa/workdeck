//! Build script for the Workdeck Tauri 2 desktop application.

fn main() {
    if let Ok(target) = std::env::var("TARGET") {
        println!("cargo:rustc-env=WORKDECK_TARGET_TRIPLE={target}");
    }
    tauri_build::build();
}
