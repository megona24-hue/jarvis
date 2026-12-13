fn main() {
    // link to Vosk lib
    // println!("cargo:rustc-link-lib=libvosk.dll");

    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let lib_path = std::path::Path::new(&manifest_dir)
        .join("..\\..\\lib\\windows\\amd64");
    
    println!("cargo:rustc-link-search=native={}", lib_path.display());

    // Windows: embed an application manifest that asks for Common Controls v6
    // (plus DPI awareness). The tray menu (muda) imports TaskDialogIndirect,
    // which comctl32 v5 doesn't have, so without this the loader refuses to
    // start jarvis-app.exe ("entry point TaskDialogIndirect not found").
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        embed_manifest::embed_manifest(embed_manifest::new_manifest("Jarvis.App"))
            .expect("unable to embed the Windows manifest");
    }
    println!("cargo:rerun-if-changed=build.rs");
}
