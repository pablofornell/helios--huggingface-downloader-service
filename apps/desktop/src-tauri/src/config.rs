//! Persistent settings: the saved server origin, as JSON in the app config dir.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::server_url;

const FILE_NAME: &str = "config.json";

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Server origin such as `http://192.168.1.20:8080`.
    #[serde(default)]
    pub server: Option<String>,
}

impl Config {
    pub fn with_server(server: &Url) -> Self {
        Self {
            server: Some(server_url::origin_string(server)),
        }
    }

    /// The saved server, re-validated: a hand-edited file cannot smuggle in a bad address.
    pub fn server_url(&self) -> Option<Url> {
        server_url::normalize(self.server.as_deref()?).ok()
    }
}

/// Reads `dir/config.json`. A missing, unreadable or corrupt file yields the defaults
/// (the setup page is then shown), so a bad file never blocks the app.
pub fn load(dir: &Path) -> Config {
    match fs::read(dir.join(FILE_NAME)) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            eprintln!("hgds-desktop: ignoring invalid {FILE_NAME}: {e}");
            Config::default()
        }),
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                eprintln!("hgds-desktop: cannot read {FILE_NAME}: {e}");
            }
            Config::default()
        }
    }
}

/// Writes `dir/config.json` atomically: temp file in the same dir, fsync, rename.
pub fn save(dir: &Path, config: &Config) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let target = dir.join(FILE_NAME);
    let tmp = dir.join(format!("{FILE_NAME}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut file = File::create(&tmp)?;
        file.write_all(&serde_json::to_vec_pretty(config).map_err(io::Error::other)?)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, &target)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
        return result;
    }
    // Best effort: make the rename itself durable.
    #[cfg(unix)]
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fresh empty directory under the system temp dir, removed on drop.
    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let p =
                std::env::temp_dir().join(format!("hgds-desktop-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn missing_file_gives_defaults() {
        let d = TempDir::new("missing");
        assert_eq!(load(&d.0), Config::default());
        assert!(load(&d.0).server_url().is_none());
    }

    #[test]
    fn save_then_load_roundtrip() {
        let d = TempDir::new("roundtrip");
        let url = server_url::normalize("http://192.168.1.20:8080/ignored").unwrap();
        save(&d.0, &Config::with_server(&url)).unwrap();
        let loaded = load(&d.0);
        assert_eq!(loaded.server.as_deref(), Some("http://192.168.1.20:8080"));
        assert_eq!(loaded.server_url(), Some(url));
    }

    #[test]
    fn save_creates_dir_and_leaves_no_temp_file() {
        let d = TempDir::new("nested");
        let nested = d.0.join("a/b");
        save(&nested, &Config::default()).unwrap();
        let names: Vec<_> = fs::read_dir(&nested)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, vec![FILE_NAME.to_string()]);
    }

    #[test]
    fn save_replaces_previous_content() {
        let d = TempDir::new("replace");
        let a = server_url::normalize("http://a.lan").unwrap();
        let b = server_url::normalize("https://b.lan:8443").unwrap();
        save(&d.0, &Config::with_server(&a)).unwrap();
        save(&d.0, &Config::with_server(&b)).unwrap();
        assert_eq!(load(&d.0).server.as_deref(), Some("https://b.lan:8443"));
    }

    #[test]
    fn corrupt_file_gives_defaults() {
        let d = TempDir::new("corrupt");
        fs::write(d.0.join(FILE_NAME), b"{ not json").unwrap();
        assert_eq!(load(&d.0), Config::default());
    }

    #[test]
    fn unknown_fields_and_missing_server_are_tolerated() {
        let d = TempDir::new("fields");
        fs::write(d.0.join(FILE_NAME), br#"{"other": 1}"#).unwrap();
        assert_eq!(load(&d.0), Config::default());
    }

    #[test]
    fn tampered_server_is_rejected_on_read() {
        for bad in [
            "javascript:alert(1)",
            "file:///etc/passwd",
            "http://u:p@x.lan",
            "http://tauri.localhost",
            "",
        ] {
            let cfg = Config {
                server: Some(bad.to_string()),
            };
            assert!(cfg.server_url().is_none(), "{bad}");
        }
    }
}
