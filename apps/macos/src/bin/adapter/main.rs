#[cfg(target_os = "macos")]
mod native;

#[cfg(target_os = "macos")]
fn main() {
    native::main();
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!("{} requires macOS", env!("CARGO_BIN_NAME"));
    std::process::ExitCode::from(2)
}
