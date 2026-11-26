fn main() {
    // intel_tex_2 (used for DDS BC compression) bundles C++ objects that
    // need the C++ runtime; it does not link it itself.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-lib=stdc++");
    }
}
