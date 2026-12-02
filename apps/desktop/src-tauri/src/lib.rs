//! HDS desktop shell (Tauri 2): a thin window around a web app served on the LAN.
//!
//! The window first shows the bundled setup page (local origin), asks for the server
//! address, saves it and navigates there. Only the local pages can call app commands.

mod config;
mod reach;
mod server_url;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder};
use url::Url;

use server_url::{normalize, origin_string, same_origin};

const MAIN_WINDOW: &str = "main";
const MENU_CHANGE_SERVER: &str = "change-server";
const MENU_RELOAD: &str = "reload";

/// Shared between the commands, the menu and the navigation filter.
struct AppState {
    config_dir: PathBuf,
    /// Origin of the bundled pages (`tauri://localhost/`, or `http(s)://tauri.localhost/`).
    local_base: Url,
    /// The saved server; the only remote origin the window may visit.
    server: Mutex<Option<Url>>,
}

impl AppState {
    fn server(&self) -> Option<Url> {
        self.server
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set_server(&self, server: Url) {
        *self.server.lock().unwrap_or_else(PoisonError::into_inner) = Some(server);
    }

    /// URL of the setup page with the given query parameters.
    fn setup_url(&self, params: &[(&str, &str)]) -> Url {
        setup_url(&self.local_base, params)
    }
}

fn setup_url(base: &Url, params: &[(&str, &str)]) -> Url {
    let mut url = base.join("index.html").expect("static path");
    if !params.is_empty() {
        url.query_pairs_mut().extend_pairs(params);
    }
    url
}

/// Navigation filter: bundled pages and the saved server, nothing else.
fn is_allowed(url: &Url, local_base: &Url, server: Option<&Url>) -> bool {
    same_origin(url, local_base) || server.is_some_and(|s| same_origin(url, s))
}

fn app_local_base() -> Url {
    // Matches what Tauri serves the embedded assets from on each platform.
    let base = if cfg!(any(windows, target_os = "android")) {
        "http://tauri.localhost/"
    } else {
        "tauri://localhost/"
    };
    Url::parse(base).expect("static url")
}

/// Probes `server` on a blocking thread.
async fn probe(server: Url) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || reach::check(&server))
        .await
        .map_err(|e| e.to_string())?
}

fn main_window(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    app.get_webview_window(MAIN_WINDOW)
        .ok_or_else(|| "The window is gone.".to_string())
}

/// Called by the setup page. Validates the address, checks that the server answers,
/// saves it and moves the window there. The errors are shown to the user as they are.
#[tauri::command]
async fn connect_server(
    app: AppHandle,
    state: State<'_, Arc<AppState>>,
    url: String,
) -> Result<(), String> {
    let server = normalize(&url).map_err(|e| e.to_string())?;
    if probe(server.clone()).await.is_err() {
        return Err(format!(
            "Could not reach {}. Check the address and that the server is running.",
            origin_string(&server)
        ));
    }
    config::save(&state.config_dir, &config::Config::with_server(&server))
        .map_err(|e| format!("Could not save the setting: {e}"))?;
    // The filter must know the new origin before the window navigates there.
    state.set_server(server.clone());
    main_window(&app)?
        .navigate(server)
        .map_err(|e| e.to_string())
}

/// Start-up: go straight to the saved server, or back to the setup page with a message.
async fn open_saved_server(app: AppHandle, state: Arc<AppState>, server: Url) {
    let origin = origin_string(&server);
    let target = match probe(server.clone()).await {
        Ok(()) => server,
        Err(e) => {
            eprintln!("hds-desktop: {origin} unreachable: {e}");
            state.setup_url(&[("error", "unreachable"), ("server", &origin)])
        }
    };
    match main_window(&app) {
        Ok(window) => {
            if let Err(e) = window.navigate(target) {
                eprintln!("hds-desktop: navigation failed: {e}");
            }
        }
        Err(e) => eprintln!("hds-desktop: {e}"),
    }
}

fn on_menu_event(app: &AppHandle, id: &str) {
    let Some(state) = app.try_state::<Arc<AppState>>() else {
        return;
    };
    let Ok(window) = main_window(app) else {
        return;
    };
    let result = match id {
        MENU_CHANGE_SERVER => match state.server() {
            Some(server) => {
                window.navigate(state.setup_url(&[("server", &origin_string(&server))]))
            }
            None => window.navigate(state.setup_url(&[])),
        },
        MENU_RELOAD => window.reload(),
        _ => Ok(()),
    };
    if let Err(e) = result {
        eprintln!("hds-desktop: menu action {id} failed: {e}");
    }
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let change = MenuItem::with_id(
        app,
        MENU_CHANGE_SERVER,
        "Change server...",
        true,
        Some("CmdOrCtrl+Shift+S"),
    )?;
    let reload = MenuItem::with_id(app, MENU_RELOAD, "Reload", true, Some("CmdOrCtrl+R"))?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit = PredefinedMenuItem::quit(app, None)?;
    let submenu = Submenu::with_items(app, "HDS", true, &[&change, &reload, &separator, &quit])?;
    Menu::with_items(app, &[&submenu])
}

/// Starts the Tauri application.
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![connect_server])
        .setup(|app| {
            let config_dir = app.path().app_config_dir()?;
            let saved = config::load(&config_dir).server_url();
            let state = Arc::new(AppState {
                config_dir,
                local_base: app_local_base(),
                server: Mutex::new(saved.clone()),
            });
            app.manage(state.clone());

            app.set_menu(build_menu(app.handle())?)?;
            app.on_menu_event(|app, event| on_menu_event(app, event.id().as_ref()));

            let initial = match &saved {
                Some(server) => state.setup_url(&[("connecting", &origin_string(server))]),
                None => state.setup_url(&[]),
            };
            let nav_state = state.clone();
            WebviewWindowBuilder::new(app, MAIN_WINDOW, WebviewUrl::External(initial))
                .title("HDS")
                .inner_size(1200.0, 800.0)
                .min_inner_size(480.0, 420.0)
                .on_navigation(move |url| {
                    let allowed =
                        is_allowed(url, &nav_state.local_base, nav_state.server().as_ref());
                    if !allowed {
                        eprintln!(
                            "hds-desktop: navigation to {} denied",
                            url.origin().ascii_serialization()
                        );
                    }
                    allowed
                })
                // Links that open a new window (target=_blank, window.open) are refused too.
                .on_new_window(|_, _| NewWindowResponse::Deny)
                .build()?;

            if let Some(server) = saved {
                tauri::async_runtime::spawn(open_saved_server(app.handle().clone(), state, server));
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running HDS desktop");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn navigation_is_limited_to_local_and_saved_server() {
        let local = u("tauri://localhost/");
        let server = u("http://192.168.1.20:8080");
        let allowed = |s: &str, srv: Option<&Url>| is_allowed(&u(s), &local, srv);
        assert!(allowed("tauri://localhost/index.html?x=1", None));
        assert!(allowed("http://192.168.1.20:8080/some/page", Some(&server)));
        assert!(!allowed("http://192.168.1.20:8080/", None));
        assert!(!allowed("http://192.168.1.20:8081/", Some(&server)));
        assert!(!allowed("https://192.168.1.20:8080/", Some(&server)));
        assert!(!allowed("http://evil.example/", Some(&server)));
        assert!(!allowed("http://192.168.1.20.evil.example/", Some(&server)));
        assert!(!allowed("file:///etc/passwd", Some(&server)));
        assert!(!allowed("javascript:alert(1)", Some(&server)));
        assert!(!allowed("about:blank", Some(&server)));
        assert!(!allowed("data:text/html,x", Some(&server)));
    }

    #[test]
    fn setup_url_carries_query() {
        let base = u("tauri://localhost/");
        assert_eq!(
            setup_url(&base, &[]).as_str(),
            "tauri://localhost/index.html"
        );
        let url = setup_url(
            &base,
            &[("error", "unreachable"), ("server", "http://a.lan:80")],
        );
        assert_eq!(url.path(), "/index.html");
        let pairs: Vec<_> = url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(
            pairs[1],
            ("server".to_string(), "http://a.lan:80".to_string())
        );
    }
}
