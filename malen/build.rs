fn main() {
    // intel_tex_2 (used for DDS BC compression) bundles C++ objects that
    // need the C++ runtime; it does not link it itself.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-lib=stdc++");
    }
    println!("cargo:rerun-if-changed=assets/icon/icon.ico");
    // The .exe's icon and version details in Explorer.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/icon/icon.ico")
            .set("ProductName", "Malen.org")
            .set("FileDescription", "Malen.org")
            .compile()
            .expect("the Windows icon didn't compile");
    }
}
