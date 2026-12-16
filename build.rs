//! Builds the Go WhatsApp bridge, and on macOS the Swift helpers, so `cargo run` works with
//! no extra step.
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=bridge");
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join(if cfg!(windows) { "keely-bridge.exe" } else { "keely-bridge" });
    let status = Command::new("go")
        .args(["build", "-trimpath", "-ldflags=-s -w", "-o"])
        .arg(&out)
        .arg(".")
        .current_dir("bridge")
        .env("CGO_ENABLED", "0")
        .status()
        .expect("`go` is needed to build the WhatsApp bridge (https://go.dev/dl)");
    assert!(status.success(), "building the WhatsApp bridge failed");
    println!("cargo:rustc-env=KEELY_BRIDGE_BUILT={}", out.display());

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        for (dir, name, var) in [("call", "keely-call", "KEELY_CALL_BUILT"), ("preview", "keely-preview", "KEELY_PREVIEW_BUILT")] {
            println!("cargo:rerun-if-changed={dir}");
            let out = out.with_file_name(name);
            let status = Command::new("swiftc")
                .args(["-O", "-o"])
                .arg(&out)
                .arg(format!("{dir}/main.swift"))
                .status()
                .expect("`swiftc` is needed to build the macOS helpers (xcode-select --install)");
            assert!(status.success(), "building {name} failed");
            println!("cargo:rustc-env={var}={}", out.display());
        }
    }
}
