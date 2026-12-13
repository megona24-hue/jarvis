// Tell the linker where the bundled Windows import libraries (libvosk.lib,
// etc.) live. Emitting this from jarvis-core means every binary that links
// it (jarvis-app, jarvis-cli, ...) finds them, not only jarvis-app.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let lib_path = std::path::Path::new(&manifest_dir)
        .join("..")
        .join("..")
        .join("lib")
        .join("windows")
        .join("amd64");

    println!("cargo:rustc-link-search=native={}", lib_path.display());
}
