#[path = "../shared/pdfium.rs"]
mod pdfium;

fn main() {
    pdfium::stage("dylib");
}
