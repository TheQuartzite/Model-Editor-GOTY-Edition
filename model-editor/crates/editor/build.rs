fn main() {
    println!("cargo:rerun-if-changed=assets/icon/icon.ico");
    // The .exe's icon and version details in Explorer.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/icon/icon.ico")
            .set("ProductName", "Modular Creation Engine")
            .set("FileDescription", "Modular Creation Engine")
            .compile()
            .expect("the Windows icon didn't compile");
    }
}
