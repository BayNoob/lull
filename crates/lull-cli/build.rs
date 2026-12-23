//! Embeds `assets/lull-icon.ico` as the Windows executable icon when a resource
//! compiler (`rc.exe` or `windres`) is available. On other platforms, or when no
//! resource compiler is installed, the build simply continues without an icon.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap_or_default());
    let icon = manifest_dir.join("..").join("..").join("assets").join("lull-icon.ico");
    if !icon.is_file() {
        return;
    }
    println!("cargo:rerun-if-changed={}", icon.display());

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap_or_default());
    let rc_path = out_dir.join("lull-icon.rc");
    let res_path = out_dir.join("lull-icon.res");
    let icon_str = icon.to_string_lossy().replace('\\', "\\\\");
    if std::fs::write(&rc_path, format!("1 ICON \"{}\"\n", icon_str)).is_err() {
        return;
    }

    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let tools: &[&str] = if target_env == "gnu" {
        &["windres", "rc"]
    } else {
        &["rc", "windres"]
    };

    for tool in tools {
        let status = if *tool == "windres" {
            Command::new("windres")
                .arg(&rc_path)
                .arg("-O")
                .arg("coff")
                .arg("-o")
                .arg(&res_path)
                .status()
        } else {
            Command::new("rc")
                .arg("/nologo")
                .arg("/fo")
                .arg(&res_path)
                .arg(&rc_path)
                .status()
        };
        if matches!(status, Ok(s) if s.success()) && is_non_empty(&res_path) {
            println!("cargo:rustc-link-arg={}", res_path.display());
            return;
        }
    }
}

fn is_non_empty(path: &Path) -> bool {
    std::fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false)
}
