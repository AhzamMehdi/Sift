fn main() {
    // Release builds always run as administrator (windows/app.manifest): Windows asks when
    // Sift starts, then every folder, task, service and leftover can be read and changed.
    // Development builds keep Tauri's default manifest, because `tauri dev` starts the app
    // directly and Windows refuses to start one that requires administrator rights that way.
    println!("cargo:rerun-if-changed=windows/app.manifest");
    let mut windows = tauri_build::WindowsAttributes::new();
    if std::env::var("PROFILE").as_deref() == Ok("release") {
        windows = windows.app_manifest(include_str!("windows/app.manifest"));
    }
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows)).expect("failed to run tauri-build");
}
