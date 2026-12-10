//! The credentials file kopia reads, and its short life.
//!
//! kopia cannot be *handed* a Google sign-in. It finds one, through Google's
//! Application Default Credentials: the file named by the environment
//! variable `GOOGLE_APPLICATION_CREDENTIALS`. So the vault's contents have to
//! exist as a file for as long as a kopia process needs them — which is the
//! one place in superbackup where a secret is deliberately written to disk in
//! the clear, and this module is everything that is done about that.
//!
//! * **It contains only what kopia needs.** Four fields: the type, the client
//!   ID, the client secret, the refresh token. No account name, no access
//!   token, nothing that identifies whose it is.
//! * **It is private from the moment it exists.** Created with mode `0600` on
//!   Unix (never created wide and narrowed afterwards), inside superbackup's
//!   data directory, which is itself `0700`. On Windows the directory's
//!   inherited ACL is already scoped to the user, exactly as it is for the
//!   vault — see [`crate::paths::harden_dir`] for why the ACL is not rewritten
//!   by hand.
//! * **It exists only while something needs it.** [`AdcFile`] deletes the file
//!   when it is dropped. A driver holds one for its own lifetime; a
//!   `sync-to` holds a second for the length of that one command.
//! * **Leftovers are swept.** A daemon that is killed, or that aborts on a
//!   panic, runs no destructors. [`sweep_stale_credentials`] removes whatever
//!   is in the directory when the daemon starts, before any driver exists.
//!
//! # Why not the variable alone
//!
//! Because there is no variable that carries the credentials themselves.
//! `GOOGLE_APPLICATION_CREDENTIALS` is a path; Go's ADC has no inline form.
//! kopia's `--embed-credentials` would take JSON directly, but it accepts
//! only a service account and stores what it is given in kopia's own config
//! file, permanently.
//!
//! # Why the variable is always set
//!
//! With it unset, ADC falls back to `gcloud`'s well-known file under
//! `%APPDATA%` or `~/.config` — the user's *own* gcloud login, if they have
//! one. A Drive destination that quietly ran as whatever account the user's
//! command line happened to be signed in to would be a backup going somewhere
//! nobody chose. The driver therefore refuses to build a Google Drive command
//! without one of these files.

use std::path::{Path, PathBuf};

use crate::paths::Paths;
use crate::secret::Secret;

/// The environment variable Google's libraries read the file's path from.
pub const ADC_ENV: &str = "GOOGLE_APPLICATION_CREDENTIALS";

const FILE_PREFIX: &str = "adc-";
const FILE_SUFFIX: &str = ".json";

/// A Google sign-in, resolved out of the vault for one use.
///
/// `Debug` is safe: [`Secret`] prints a redaction marker, and the client ID is
/// not a secret.
#[derive(Debug, Clone)]
pub struct GoogleCredentials {
    pub client_id: String,
    pub client_secret: Secret,
    pub refresh_token: Secret,
}

impl GoogleCredentials {
    /// The `authorized_user` document, as Google's libraries expect it.
    ///
    /// Built by hand into a [`Secret`] rather than through `serde_json::Value`,
    /// so the only copy of the plaintext is one that is zeroed when it is
    /// dropped.
    fn document(&self) -> Option<Secret> {
        let secret = self.client_secret.expose_str()?;
        let refresh = self.refresh_token.expose_str()?;
        let quoted = |s: &str| serde_json::to_string(s).ok();
        let text = format!(
            "{{\"type\":\"authorized_user\",\"client_id\":{},\"client_secret\":{},\"refresh_token\":{}}}",
            quoted(self.client_id.trim())?,
            quoted(secret)?,
            quoted(refresh)?,
        );
        Some(Secret::from_string(text))
    }
}

/// One credentials file on disk, removed when this is dropped.
///
/// Not `Clone`: two owners of one file would mean the first to finish deletes
/// it under the second. Share it with an `Arc`, which is what the driver does.
#[derive(Debug)]
pub struct AdcFile {
    path: PathBuf,
}

impl AdcFile {
    /// Write a sign-in to a new private file under `paths`.
    pub fn write(paths: &Paths, credentials: &GoogleCredentials) -> std::io::Result<AdcFile> {
        AdcFile::write_in(&paths.google_credentials_dir(), credentials)
    }

    /// [`AdcFile::write`], into a given directory.
    pub fn write_in(dir: &Path, credentials: &GoogleCredentials) -> std::io::Result<AdcFile> {
        use std::io::Write;

        let document = credentials.document().ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "the stored Google sign-in is not text, so it cannot be one",
            )
        })?;
        std::fs::create_dir_all(dir)?;
        // The data directory is hardened when it is created; this one is new
        // and is given the same treatment rather than trusted to inherit it.
        let _ = crate::paths::harden_dir(dir);

        let mut name = [0u8; 16];
        crate::crypto::fill_random(&mut name).map_err(|e| std::io::Error::other(e.to_string()))?;
        let path = dir.join(format!("{FILE_PREFIX}{}{FILE_SUFFIX}", hex::encode(name)));

        let mut options = std::fs::OpenOptions::new();
        // `create_new`: an unpredictable name that nevertheless exists is
        // somebody else's file, and writing a refresh token into it is not
        // the right response.
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path)?;
        // From here the file exists, so from here it must be cleaned up.
        let guard = AdcFile { path };
        file.write_all(document.expose())?;
        file.flush()?;
        drop(file);
        let _ = crate::paths::harden_file(&guard.path);
        Ok(guard)
    }

    /// The path to give kopia in [`ADC_ENV`].
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for AdcFile {
    fn drop(&mut self) {
        // Best effort, and nothing useful to do on failure: the next start-up
        // sweep removes whatever this could not.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Remove credentials files a previous process left behind.
///
/// Call once, at daemon start-up, before anything builds a driver. Only files
/// this module's own naming produces are touched, and only directly inside
/// the credentials directory — a symlink planted there is removed as a link
/// and never followed.
///
/// Returns how many were removed, for the log.
pub fn sweep_stale_credentials(paths: &Paths) -> usize {
    let dir = paths.google_credentials_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.starts_with(FILE_PREFIX) || !name.ends_with(FILE_SUFFIX) {
            continue;
        }
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if !is_dir && std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "superbackup-adc-{tag}-{}-{:08x}",
            std::process::id(),
            rand::random::<u32>()
        ));
        std::fs::create_dir_all(&dir).expect("a scratch directory");
        dir
    }

    fn credentials() -> GoogleCredentials {
        GoogleCredentials {
            client_id: " 482913057746-k3f0.apps.googleusercontent.com ".into(),
            client_secret: Secret::from_str("GOCSPX-example-only-not-real"),
            refresh_token: Secret::from_str("1//0example-refresh-token-not-real"),
        }
    }

    #[test]
    fn the_file_is_an_authorized_user_document_and_holds_nothing_else() {
        let dir = scratch("shape");
        let file = AdcFile::write_in(&dir, &credentials()).expect("written");
        let text = std::fs::read_to_string(file.path()).expect("readable by its owner");
        let value: serde_json::Value = serde_json::from_str(&text).expect("JSON");
        let object = value.as_object().expect("an object");

        assert_eq!(object.get("type").and_then(|v| v.as_str()), Some("authorized_user"));
        assert_eq!(
            object.get("client_id").and_then(|v| v.as_str()),
            Some("482913057746-k3f0.apps.googleusercontent.com"),
            "trimmed, because a pasted value often carries a space"
        );
        assert_eq!(
            object.get("client_secret").and_then(|v| v.as_str()),
            Some("GOCSPX-example-only-not-real")
        );
        assert_eq!(
            object.get("refresh_token").and_then(|v| v.as_str()),
            Some("1//0example-refresh-token-not-real")
        );
        // Exactly what Google's library needs, and not one field more: no
        // account, no access token, nothing saying whose this is.
        let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["client_id", "client_secret", "refresh_token", "type"]);

        drop(file);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_file_is_gone_the_moment_its_guard_is() {
        let dir = scratch("drop");
        let file = AdcFile::write_in(&dir, &credentials()).expect("written");
        let path = file.path().to_path_buf();
        assert!(path.is_file());
        drop(file);
        assert!(!path.exists(), "the credentials outlived the thing that needed them");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_shared_file_lives_until_the_last_holder_lets_go() {
        let dir = scratch("shared");
        let first = std::sync::Arc::new(AdcFile::write_in(&dir, &credentials()).expect("written"));
        let second = std::sync::Arc::clone(&first);
        let path = first.path().to_path_buf();
        drop(first);
        assert!(path.is_file(), "a clone of the driver still needs it");
        drop(second);
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_files_never_share_a_name() {
        let dir = scratch("names");
        let a = AdcFile::write_in(&dir, &credentials()).expect("written");
        let b = AdcFile::write_in(&dir, &credentials()).expect("written");
        assert_ne!(a.path(), b.path());
        // The name gives nothing away about what is inside or whose it is.
        let name = a.path().file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        assert!(name.starts_with("adc-") && name.ends_with(".json"), "{name}");
        assert!(!name.contains("482913057746"));
        drop((a, b));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("mode");
        let file = AdcFile::write_in(&dir, &credentials()).expect("written");
        let mode = std::fs::metadata(file.path()).expect("metadata").permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{mode:o}");
        let dir_mode = std::fs::metadata(&dir).expect("metadata").permissions().mode();
        assert_eq!(dir_mode & 0o077, 0, "{dir_mode:o}");
        drop(file);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_sweep_removes_leftovers_and_nothing_that_is_not_one() {
        let root = scratch("sweep");
        let paths = Paths::rooted_at(&root, false);
        let dir = paths.google_credentials_dir();
        std::fs::create_dir_all(&dir).expect("the directory");
        // What a killed daemon leaves behind.
        let leaked = AdcFile::write(&paths, &credentials()).expect("written");
        let leaked_path = leaked.path().to_path_buf();
        std::mem::forget(leaked);
        // Things that are not ours to remove.
        let bystander = dir.join("notes.txt");
        std::fs::write(&bystander, "keep").expect("a bystander");
        let lookalike_dir = dir.join("adc-folder.json");
        std::fs::create_dir_all(&lookalike_dir).expect("a directory with our naming");

        assert_eq!(sweep_stale_credentials(&paths), 1);
        assert!(!leaked_path.exists());
        assert!(bystander.is_file());
        assert!(lookalike_dir.is_dir());
        // And a second sweep finds nothing left to do.
        assert_eq!(sweep_stale_credentials(&paths), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sweeping_a_directory_that_does_not_exist_is_not_an_error() {
        let root = scratch("absent");
        let paths = Paths::rooted_at(root.join("nothing-here"), false);
        assert_eq!(sweep_stale_credentials(&paths), 0);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn credentials_do_not_print_their_secrets() {
        let shown = format!("{:?}", credentials());
        assert!(!shown.contains("GOCSPX-example"), "{shown}");
        assert!(!shown.contains("1//0example"), "{shown}");
    }

    #[test]
    fn a_value_with_a_quote_in_it_cannot_break_out_of_the_document() {
        let dir = scratch("quote");
        let hostile = GoogleCredentials {
            client_id: "1-a.apps.googleusercontent.com".into(),
            client_secret: Secret::from_str("x\",\"type\":\"service_account"),
            refresh_token: Secret::from_str("line\nbreak\\"),
        };
        let file = AdcFile::write_in(&dir, &hostile).expect("written");
        let value: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(file.path()).expect("read"))
                .expect("JSON");
        assert_eq!(value["type"], "authorized_user");
        assert_eq!(value["client_secret"], "x\",\"type\":\"service_account");
        assert_eq!(value["refresh_token"], "line\nbreak\\");
        drop(file);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
