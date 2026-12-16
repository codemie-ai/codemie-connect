fn main() {
    // macOS: cpal links CoreAudio's process-tap calls, which exist from macOS 14.2 only. Linked
    // strong, dyld refuses to start Connect on 10.15–14.1 even with recording off; weak, they are
    // null there and the tap code (capture/tap_macos.rs) looks them up before any call.
    // tests/bundle_resources.rs (core_audio_is_weak_linked) and build-installer.sh check it.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-link-arg=-Wl,-weak_framework,CoreAudio");
    }
    // Windows (MSVC): the Common Controls v6 manifest goes into every executable the linker makes,
    // test binaries included. tauri-build would put it into the app's resources only, and a test
    // binary without it can't start (`STATUS_ENTRYPOINT_NOT_FOUND`: comctl32 v5 has no
    // `TaskDialogIndirect`). The manifest is tauri-build's own default.
    let windows_msvc = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if !windows_msvc {
        tauri_build::build();
        return;
    }
    let manifest =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("windows-app-manifest.xml");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", manifest.display());
    let attributes = tauri_build::Attributes::new()
        .windows_attributes(tauri_build::WindowsAttributes::new_without_app_manifest());
    tauri_build::try_build(attributes).expect("failed to run the tauri build script");
}
