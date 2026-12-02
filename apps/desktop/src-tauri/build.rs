fn main() {
    // Declaring the app commands here puts them under the ACL: a page can only call
    // them if a capability grants `allow-<command>` to it (see capabilities/).
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(&["connect_server"])),
    )
    .expect("failed to run tauri-build");
}
