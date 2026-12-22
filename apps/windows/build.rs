#[path = "../shared/pdfium.rs"]
mod pdfium;

fn main() {
    #[cfg(windows)]
    embed_the_icon();
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        pdfium::stage("dll");
    }
}

/// Puts the application's icon in the executable, from `assets/app.rc`.
///
/// The icon is not a source file, so Cargo has to be told when it changes: the `.rc` names the
/// `.ico`, so both are watched — a new drawing, or a new id, re-runs this.
///
/// A resource compiler that cannot be found is the failure worth surviving. An executable without
/// an icon is a worse-looking program rather than a broken one, and the warning is what keeps the
/// absence from being mistaken for an icon that is being embedded.
#[cfg(windows)]
fn embed_the_icon() {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
    let resource = assets.join("app.rc");

    println!("cargo:rerun-if-changed={}", resource.display());
    println!(
        "cargo:rerun-if-changed={}",
        assets.join("app.ico").display()
    );

    if let Err(error) = embed_resource::compile(&resource, embed_resource::NONE).manifest_optional()
    {
        println!(
            "cargo:warning={} was not embedded: {error}",
            resource.display()
        );
    }
}
