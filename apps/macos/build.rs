#[path = "../shared/pdfium.rs"]
mod pdfium;

use std::{env, path::PathBuf, process::Command};

fn main() {
    // Cargo runs this script on the host, even when building for another OS.
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }

    pdfium::stage("dylib");
    let source = "src/platform/canvas.metal";
    println!("cargo:rerun-if-changed={source}");
    for key in [
        "DEVELOPER_DIR",
        "SDKROOT",
        "MACOSX_DEPLOYMENT_TARGET",
        "CHEAP_NOTE_METAL_SOURCE",
    ] {
        println!("cargo:rerun-if-env-changed={key}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let library = out.join("canvas.metallib");
    // Command Line Tools alone may lack the Metal compiler.
    if env::var_os("CHEAP_NOTE_METAL_SOURCE").is_some()
        || !["metal", "metallib"].iter().all(|tool| {
            Command::new("xcrun")
                .args(["--sdk", "macosx", "--find", tool])
                .output()
                .is_ok_and(|r| r.status.success())
        })
    {
        std::fs::write(library, []).expect("write source shader marker");
        return;
    }
    let air = out.join("canvas.air");
    let mut compiler = Command::new("xcrun");
    compiler
        .args(["--sdk", "macosx", "metal", "-c", source, "-o"])
        .arg(&air);
    if let Ok(version) = env::var("MACOSX_DEPLOYMENT_TARGET") {
        compiler.arg(format!("-mmacosx-version-min={version}"));
    }
    assert!(
        compiler.status().expect("launch metal").success(),
        "Metal shader compilation failed"
    );
    let status = Command::new("xcrun")
        .args(["--sdk", "macosx", "metallib"])
        .arg(air)
        .arg("-o")
        .arg(library)
        .status()
        .expect("launch metallib");
    assert!(status.success(), "Metal library creation failed");
}
