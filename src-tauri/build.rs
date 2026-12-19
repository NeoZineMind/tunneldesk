fn main() {
    #[cfg(feature = "tauri-ui")]
    build_tauri();

    #[cfg(all(feature = "cpui-ui", not(feature = "tauri-ui")))]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=icons/icon.ico");
        println!("cargo:rerun-if-changed=windows-app-manifest.xml");
        let mut resources = tauri_winres::WindowsResource::new();
        resources
            .set_icon("icons/icon.ico")
            .set("ProductName", "TunnelDesk")
            .set("FileDescription", "TunnelDesk");
        if std::env::var("PROFILE").as_deref() == Ok("release") {
            resources.set_manifest(include_str!("windows-app-manifest.xml"));
        }
        resources
            .compile()
            .expect("Windows resource compilation failed");
    }
}

#[cfg(feature = "tauri-ui")]
fn build_tauri() {
    println!("cargo:rerun-if-changed=windows-app-manifest.xml");
    let mut attributes = tauri_build::Attributes::new();
    // Packaged Windows executables request UAC before any startup work. Keep
    // development builds runnable from a normal terminal and test runner.
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        attributes = attributes.windows_attributes(
            tauri_build::WindowsAttributes::new()
                .app_manifest(include_str!("windows-app-manifest.xml")),
        );
    }
    tauri_build::try_build(attributes).expect("failed to run TunnelDesk build script");
}
