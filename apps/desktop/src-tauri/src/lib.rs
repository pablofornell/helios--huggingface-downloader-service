//! HELIOS desktop shell (Tauri 2) skeleton.

/// Starts the Tauri application.
pub fn run() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running HELIOS desktop");
}
