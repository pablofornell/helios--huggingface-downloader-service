//! The Hugging Face token that is saved in the interface.
//!
//! It lives in one file, replaced as a whole, so that a crash leaves the old token
//! or the new one. The token and its user name are in the same file: they can
//! never belong to different tokens. Nothing here logs the content.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use axum::Json;
use axum::extract::State;
use rustix::fs::OFlags;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::api::{ApiError, ApiJson, AppState, ErrorCode};
use crate::config::Secret;
use crate::hub::{Credential, TokenSource};
use crate::routes::{Settings, current_settings};

const FILE: &str = "hf_token";
const TEMP_FILE: &str = "hf_token.tmp";
const MAX_TOKEN_LEN: usize = 1000;
const MAX_FILE_LEN: u64 = 8 * 1024;

/// A token without the white space around it; `None` when it cannot be one.
pub fn parse_token(raw: &str) -> Option<Secret> {
    let token = raw.trim();
    let ok = !token.is_empty()
        && token.len() <= MAX_TOKEN_LEN
        && token.bytes().all(|b| b.is_ascii_graphic());
    ok.then(|| Secret::new(token))
}

/// Ties the user name in the file to the token in the file.
fn fingerprint(token: &Secret) -> String {
    hex::encode(Sha256::digest(token.expose()))
}

fn parse_file(text: &str) -> Option<(Secret, Option<String>)> {
    let (first, second) = text.split_once('\n').unwrap_or((text, ""));
    let token = parse_token(first)?;
    let user = second
        .trim_end()
        .split_once(' ')
        .filter(|(hash, _)| *hash == fingerprint(&token))
        .map(|(_, user)| user.to_owned());
    Some((token, user))
}

/// The file in the data folder. Line 1 is the token. Line 2 is the hash of the
/// token and the user name: it does not count after a change by hand of line 1.
///
/// Every function blocks. `save` and `remove` must run one after the other: see
/// [`crate::queue::Queue::run`].
#[derive(Debug, Clone)]
pub struct TokenFile {
    dir: PathBuf,
}

impl TokenFile {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.to_owned(),
        }
    }

    /// The saved token and its user. A bad file counts as no file, with a warning.
    pub fn load(&self) -> Option<(Secret, Option<String>)> {
        // A crash during `save` can leave it.
        let _ = fs::remove_file(self.dir.join(TEMP_FILE));
        let path = self.dir.join(FILE);
        match read(&path) {
            Ok(text) => {
                let found = parse_file(&text);
                if found.is_none() {
                    tracing::warn!("{} has no valid token; it is ignored", path.display());
                }
                found
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => {
                tracing::warn!(
                    "cannot read {}; it is ignored: {}",
                    path.display(),
                    e.kind()
                );
                None
            }
        }
    }

    /// After an error the old token is still there.
    pub fn save(&self, token: &Secret, user: &str) -> io::Result<()> {
        let temp = self.dir.join(TEMP_FILE);
        remove_if_there(&temp)?;
        let saved = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)
            .and_then(|mut f| {
                let text = format!("{}\n{} {user}\n", token.expose(), fingerprint(token));
                f.write_all(text.as_bytes())?;
                f.sync_all()?;
                fs::rename(&temp, self.dir.join(FILE))
            });
        if saved.is_err() {
            let _ = fs::remove_file(&temp);
        }
        saved?;
        self.sync_dir();
        Ok(())
    }

    /// After an error the token is still there.
    pub fn remove(&self) -> io::Result<()> {
        remove_if_there(&self.dir.join(TEMP_FILE))?;
        remove_if_there(&self.dir.join(FILE))?;
        self.sync_dir();
        Ok(())
    }

    /// The change is made when this runs: a failure must not look like no change.
    fn sync_dir(&self) {
        if let Err(e) = File::open(&self.dir).and_then(|d| d.sync_all()) {
            tracing::warn!("cannot sync the data folder: {e}");
        }
    }
}

fn read(path: &Path) -> io::Result<String> {
    // Does not wait for the other end when the file is a pipe.
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(OFlags::NONBLOCK.bits() as i32)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut text = String::new();
    file.take(MAX_FILE_LEN).read_to_string(&mut text)?;
    Ok(text)
}

fn remove_if_there(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

// ---- routes ----

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TokenBody {
    token: String,
}

pub async fn put_token(
    State(state): State<AppState>,
    ApiJson(body): ApiJson<TokenBody>,
) -> Result<Json<Settings>, ApiError> {
    let invalid = |message| ApiError::new(ErrorCode::InvalidToken, message);
    let token =
        parse_token(&body.token).ok_or_else(|| invalid("This is not a Hugging Face token."))?;
    let mut credential = Credential::new(&token, TokenSource::Ui, None)?;
    let user = state
        .hub
        .whoami(&credential)
        .await?
        .ok_or_else(|| invalid("Hugging Face does not accept this token."))?;
    credential.set_user(user.clone());
    let me = state.clone();
    // One thread runs these calls, each one completely or not at all: the file and
    // the memory always get the same token.
    state
        .queue
        .run(move |_| {
            me.token_file
                .save(&token, &user)
                .map_err(|e| ApiError::internal(format!("cannot save the token: {e}")))?;
            me.hub.set_credential(Some(credential));
            Ok(())
        })
        .await?;
    Ok(Json(current_settings(state).await?))
}

pub async fn delete_token(State(state): State<AppState>) -> Result<Json<Settings>, ApiError> {
    let env = match &state.config.hf_token {
        Some(token) => Some(Credential::new(token, TokenSource::Env, None)?),
        None => None,
    };
    let me = state.clone();
    state
        .queue
        .run(move |_| {
            me.token_file
                .remove()
                .map_err(|e| ApiError::internal(format!("cannot remove the token: {e}")))?;
            me.hub.set_credential(env);
            Ok(())
        })
        .await?;
    Ok(Json(current_settings(state).await?))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    fn setup() -> (tempfile::TempDir, TokenFile, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let file = TokenFile::new(dir.path());
        let path = dir.path().join(FILE);
        (dir, file, path)
    }

    fn loaded(file: &TokenFile) -> Option<(String, Option<String>)> {
        file.load().map(|(t, u)| (t.expose().to_owned(), u))
    }

    fn pair(token: &str, user: Option<&str>) -> Option<(String, Option<String>)> {
        Some((token.to_owned(), user.map(str::to_owned)))
    }

    #[test]
    fn token_rules() {
        for ok in ["hf_abc", " hf_abc\n", "api_org_x", &"x".repeat(1000)] {
            assert_eq!(parse_token(ok).unwrap().expose(), ok.trim());
        }
        for bad in ["", "  ", "a b", "a\nb", "a\0b", "é", &"x".repeat(1001)] {
            assert!(parse_token(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn save_load_and_remove() {
        let (dir, file, path) = setup();
        assert_eq!(loaded(&file), None);
        file.save(&Secret::new("hf_one"), "first user").unwrap();
        assert_eq!(loaded(&file), pair("hf_one", Some("first user")));
        file.save(&Secret::new("hf_two"), "two").unwrap();
        assert_eq!(loaded(&file), pair("hf_two", Some("two")));
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        file.remove().unwrap();
        assert_eq!(loaded(&file), None);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        file.remove().unwrap();
    }

    #[test]
    fn the_file_is_private_from_its_first_moment() {
        let (_dir, file, path) = setup();
        // The old file is open to all, the new one must not be.
        fs::write(&path, "hf_old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
        let old = File::open(&path).unwrap();
        file.save(&Secret::new("hf_new"), "u").unwrap();
        // A reader of the old file never sees the new token.
        assert_eq!(io::read_to_string(old).unwrap(), "hf_old");
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_crash_during_save_keeps_the_old_token() {
        let (dir, file, _) = setup();
        file.save(&Secret::new("hf_old"), "old").unwrap();
        let temp = dir.path().join(TEMP_FILE);
        fs::write(&temp, "hf_ne").unwrap();
        assert_eq!(loaded(&file), pair("hf_old", Some("old")));
        assert!(!temp.exists());
        // Also without a new start in between.
        fs::write(&temp, "hf_ne").unwrap();
        file.save(&Secret::new("hf_new"), "new").unwrap();
        assert_eq!(loaded(&file), pair("hf_new", Some("new")));
        fs::write(&temp, "hf_ne").unwrap();
        file.remove().unwrap();
        assert!(!temp.exists());
    }

    #[test]
    fn a_failed_save_changes_nothing_and_leaves_nothing() {
        let (dir, file, path) = setup();
        // A rename to a folder fails.
        fs::create_dir(&path).unwrap();
        assert!(file.save(&Secret::new("hf_new"), "new").is_err());
        assert!(file.remove().is_err());
        assert!(!dir.path().join(TEMP_FILE).exists());
        assert!(path.is_dir());
        let gone = TokenFile::new(&dir.path().join("missing"));
        assert!(gone.save(&Secret::new("hf_new"), "new").is_err());
    }

    #[test]
    fn the_user_belongs_to_the_token_in_the_file() {
        let (_dir, file, path) = setup();
        file.save(&Secret::new("hf_one"), "one").unwrap();
        let text = fs::read_to_string(&path).unwrap();
        // Another token, by hand.
        fs::write(&path, text.replace("hf_one", "hf_two")).unwrap();
        assert_eq!(loaded(&file), pair("hf_two", None));
        for text in ["hf_two", " hf_two \r\n", "hf_two\nx\n", "hf_two\nx y"] {
            fs::write(&path, text).unwrap();
            assert_eq!(loaded(&file), pair("hf_two", None), "{text:?}");
        }
    }

    #[test]
    fn a_bad_file_counts_as_none() {
        let (dir, file, path) = setup();
        for bad in [
            &b""[..],
            b"\n\n",
            b"two words\n",
            b"\xff\xfe",
            &[b'x'; 100_000],
        ] {
            fs::write(&path, bad).unwrap();
            assert_eq!(loaded(&file), None);
        }
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert_eq!(loaded(&file), None);
        fs::remove_dir(&path).unwrap();
        symlink(dir.path().join("nothing"), &path).unwrap();
        assert_eq!(loaded(&file), None);
    }

    #[test]
    fn a_pipe_does_not_block_the_start() {
        let (_dir, file, path) = setup();
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &path,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o600),
            0,
        )
        .unwrap();
        assert_eq!(loaded(&file), None);
        // And it can be replaced.
        file.save(&Secret::new("hf_new"), "new").unwrap();
        assert_eq!(loaded(&file), pair("hf_new", Some("new")));
    }
}
