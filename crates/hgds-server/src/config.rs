//! Process configuration, read once from the environment at startup.

use std::fmt;
use std::net::SocketAddr;
use std::path::{Component, Path, PathBuf};

use url::Url;

const DEFAULT_BIND: &str = "127.0.0.1:8750";
const DEFAULT_DATA_DIR: &str = "./data";
const DEFAULT_ALLOWED_ROOTS: &str = "/mnt";
const DEFAULT_HF_BASE: &str = "https://huggingface.co";

/// A secret string. `Debug` never prints the value.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    /// The raw value. Call only where the secret is actually used.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret([redacted])")
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub bind: SocketAddr,
    pub password: Secret,
    pub data_dir: PathBuf,
    pub allowed_roots: Vec<PathBuf>,
    pub hf_token: Option<Secret>,
    pub hf_base: Url,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("HGDS_PASSWORD must be set to a non-empty value")]
    MissingPassword,
    #[error("{var} is invalid: {reason}")]
    Invalid { var: &'static str, reason: String },
}

fn invalid(var: &'static str, reason: impl Into<String>) -> ConfigError {
    ConfigError::Invalid {
        var,
        reason: reason.into(),
    }
}

impl Config {
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Builds the configuration from any variable source (tests pass a map).
    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let password = get("HGDS_PASSWORD")
            .filter(|p| !p.trim().is_empty())
            .ok_or(ConfigError::MissingPassword)?;

        let bind_raw = get("HGDS_BIND").unwrap_or_else(|| DEFAULT_BIND.to_owned());
        let bind = bind_raw
            .parse::<SocketAddr>()
            .map_err(|e| invalid("HGDS_BIND", format!("{bind_raw:?}: {e}")))?;

        let data_dir = get("HGDS_DATA_DIR")
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| DEFAULT_DATA_DIR.to_owned())
            .into();

        let roots_raw =
            get("HGDS_ALLOWED_ROOTS").unwrap_or_else(|| DEFAULT_ALLOWED_ROOTS.to_owned());
        let allowed_roots = parse_roots(&roots_raw)?;

        let hf_token = get("HF_TOKEN")
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .map(Secret::new);

        let base_raw = get("HGDS_HF_BASE").unwrap_or_else(|| DEFAULT_HF_BASE.to_owned());
        let hf_base = parse_base(&base_raw)?;

        Ok(Self {
            bind,
            password: Secret::new(password),
            data_dir,
            allowed_roots,
            hf_token,
            hf_base,
        })
    }
}

fn parse_roots(raw: &str) -> Result<Vec<PathBuf>, ConfigError> {
    let mut roots = Vec::new();
    for part in raw.split(':').filter(|p| !p.is_empty()) {
        let path = Path::new(part);
        if !path.is_absolute() {
            return Err(invalid(
                "HGDS_ALLOWED_ROOTS",
                format!("{part:?} is not absolute"),
            ));
        }
        if path.components().any(|c| matches!(c, Component::ParentDir)) {
            return Err(invalid(
                "HGDS_ALLOWED_ROOTS",
                format!("{part:?} contains \"..\""),
            ));
        }
        // Rebuilding from components drops trailing slashes and "." segments.
        let root: PathBuf = path.components().collect();
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    if roots.is_empty() {
        return Err(invalid("HGDS_ALLOWED_ROOTS", "no path given"));
    }
    Ok(roots)
}

fn parse_base(raw: &str) -> Result<Url, ConfigError> {
    let url = Url::parse(raw).map_err(|e| invalid("HGDS_HF_BASE", format!("{raw:?}: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(invalid(
            "HGDS_HF_BASE",
            "must be an http(s) URL with a host",
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(invalid("HGDS_HF_BASE", "must not have a query or fragment"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("HGDS_HF_BASE", "must not contain credentials"));
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn load(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let map: HashMap<String, String> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Config::from_lookup(|k| map.get(k).cloned())
    }

    #[test]
    fn defaults() {
        let c = load(&[("HGDS_PASSWORD", "pw")]).unwrap();
        assert_eq!(c.bind, "127.0.0.1:8750".parse().unwrap());
        assert_eq!(c.data_dir, PathBuf::from("./data"));
        assert_eq!(c.allowed_roots, vec![PathBuf::from("/mnt")]);
        assert!(c.hf_token.is_none());
        assert_eq!(c.hf_base.as_str(), "https://huggingface.co/");
    }

    #[test]
    fn password_is_required_and_non_empty() {
        assert!(matches!(load(&[]), Err(ConfigError::MissingPassword)));
        assert!(matches!(
            load(&[("HGDS_PASSWORD", "")]),
            Err(ConfigError::MissingPassword)
        ));
        assert!(matches!(
            load(&[("HGDS_PASSWORD", "  ")]),
            Err(ConfigError::MissingPassword)
        ));
    }

    #[test]
    fn overrides_and_roots() {
        let c = load(&[
            ("HGDS_PASSWORD", "pw"),
            ("HGDS_BIND", "0.0.0.0:9000"),
            ("HGDS_DATA_DIR", "/var/lib/hgds"),
            ("HGDS_ALLOWED_ROOTS", "/mnt/a/:/srv/models::/mnt/a"),
            ("HF_TOKEN", " hf_secret "),
            ("HGDS_HF_BASE", "http://127.0.0.1:1234"),
        ])
        .unwrap();
        assert_eq!(c.bind.port(), 9000);
        assert_eq!(c.data_dir, PathBuf::from("/var/lib/hgds"));
        assert_eq!(
            c.allowed_roots,
            vec![PathBuf::from("/mnt/a"), PathBuf::from("/srv/models")]
        );
        assert_eq!(c.hf_token.unwrap().expose(), "hf_secret");
    }

    #[test]
    fn invalid_values_are_rejected() {
        let base = ("HGDS_PASSWORD", "pw");
        assert!(load(&[base, ("HGDS_BIND", "nope")]).is_err());
        assert!(load(&[base, ("HGDS_ALLOWED_ROOTS", "relative/dir")]).is_err());
        assert!(load(&[base, ("HGDS_ALLOWED_ROOTS", "/mnt/../etc")]).is_err());
        assert!(load(&[base, ("HGDS_ALLOWED_ROOTS", ":")]).is_err());
        assert!(load(&[base, ("HGDS_HF_BASE", "ftp://x")]).is_err());
        assert!(load(&[base, ("HGDS_HF_BASE", "https://u:p@x")]).is_err());
        assert!(load(&[base, ("HGDS_HF_BASE", "https://x/?a=b")]).is_err());
    }

    #[test]
    fn debug_redacts_secrets() {
        let c = load(&[("HGDS_PASSWORD", "hunter2"), ("HF_TOKEN", "hf_abcdef")]).unwrap();
        let dump = format!("{c:?}");
        assert!(!dump.contains("hunter2"));
        assert!(!dump.contains("hf_abcdef"));
        assert!(dump.contains("redacted"));
    }
}
