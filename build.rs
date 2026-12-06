fn main() {
    println!("cargo:rerun-if-changed=assets/capture-studio.ico");
    println!("cargo:rerun-if-changed=assets/shortcuts.rc");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set("ProductName", "TSCS")
            .set("FileDescription", "TSCS")
            .set_icon("assets/capture-studio.ico")
            .add_toolkit_include(true)
            .append_rc_content(include_str!("assets/shortcuts.rc"))
            .compile()
            .expect("failed to embed Windows application resources");
    }
}
