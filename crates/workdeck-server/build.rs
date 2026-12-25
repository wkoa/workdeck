//! Build script staging first-party static Web assets into `OUT_DIR/web/` so
//! `workdeck-server` works both as a single-binary workspace build and as a
//! self-contained `crates.io` package.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const WEB_FILES: &[(&str, &str)] = &[
    (
        "index.html",
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Workdeck</title></head><body><main><h1>Workdeck Server</h1><p>Start with <code>--web-dir ./web</code> or use a full Workdeck release binary.</p></main><script nonce=\"{{CSP_NONCE}}\"></script></body></html>\n",
    ),
    ("personal.js", "export function createPersonalDesk() {return {open(){},reset(){},pause(){},translate(){}}}"),
    ("personal.css", "/* Optional personal layout */"),
    (
        "settings.js",
        "export function createSettingsCenter() { return { open() {}, reset() {}, translate() {}, checkFirstRun() {}, refresh() {} }; }\n",
    ),
    (
        "agent_thread.js",
        "export function createAgentThreadWorkbench() { return { render() {}, syncSettings() {}, translate() {} }; }\n",
    ),
    ("styles.css", "body{font-family:system-ui,sans-serif;margin:2rem}\n"),
    ("app.js", "// Workdeck minimal fallback console.\n"),
    ("sw.js", "// Workdeck minimal service worker fallback.\n"),
    (
        "manifest.webmanifest",
        "{\"name\":\"Workdeck\",\"short_name\":\"Workdeck\",\"start_url\":\"/\",\"display\":\"standalone\"}\n",
    ),
    (
        "icon.svg",
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 64 64\"><rect width=\"64\" height=\"64\" rx=\"14\" fill=\"#1d4ed8\"/></svg>\n",
    ),
];

fn main() {
    let manifest_dir = match env::var("CARGO_MANIFEST_DIR") {
        Ok(v) => PathBuf::from(v),
        Err(_) => return,
    };
    let out_dir = match env::var("OUT_DIR") {
        Ok(v) => PathBuf::from(v),
        Err(_) => return,
    };
    let dest_dir = out_dir.join("web");
    if fs::create_dir_all(&dest_dir).is_err() {
        return;
    }

    let staged_dir = manifest_dir.join("assets").join("web");
    let workspace_web_dir = manifest_dir.join("..").join("..").join("web");

    println!("cargo:rerun-if-changed=assets/web");
    println!("cargo:rerun-if-changed=../../web");

    for (name, fallback) in WEB_FILES {
        let src = pick_source(&staged_dir, &workspace_web_dir, name);
        let dst = dest_dir.join(name);
        if let Some(src_path) = src {
            println!("cargo:rerun-if-changed={}", src_path.display());
            if fs::copy(&src_path, &dst).is_ok() {
                continue;
            }
        }
        let _ = fs::write(&dst, fallback.as_bytes());
    }
}

fn pick_source(staged: &Path, workspace: &Path, name: &str) -> Option<PathBuf> {
    let a = staged.join(name);
    if a.is_file() {
        return Some(a);
    }
    let b = workspace.join(name);
    if b.is_file() {
        return Some(b);
    }
    None
}
