fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new()
            .file("src/mac_locations.m")
            .flag("-fobjc-arc")
            .compile("mac_locations");
        println!("cargo:rustc-link-lib=sqlite3");
        println!("cargo:rustc-link-lib=framework=CoreServices");
        println!("cargo:rustc-link-lib=framework=SystemConfiguration");
        println!("cargo:rerun-if-changed=src/mac_locations.m");
    }
    tauri_build::build()
}
