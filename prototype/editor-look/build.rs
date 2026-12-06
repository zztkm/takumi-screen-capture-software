fn main() {
    println!("cargo:rerun-if-changed=native.manifest");
    println!("cargo:rerun-if-changed=design/capture-studio.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("design/capture-studio.ico")
            .compile()
            .expect("failed to embed the Capture Studio icon");
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        let path = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
            .join("native.manifest");
        println!("cargo:rustc-link-arg-bin=capture-editor-native=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bin=capture-editor-native=/MANIFESTINPUT:{}",
            path.display()
        );
    }
}
