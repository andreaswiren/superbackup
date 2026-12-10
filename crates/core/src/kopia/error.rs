//! Turning kopia's failure modes into something a human can act on.
//!
//! Kopia's stderr is written for an operator sitting at a terminal: it is
//! wrapped Go error chains such as
//!
//! ```text
//! kopia: error: unable to connect to repository: unable to read format blob: BLOB not found
//! ```
//!
//! Dumping that into a desktop notification is how backup products get a
//! reputation for being unusable. Instead every invocation is classified into
//! a [`KopiaFailure`], which carries a sentence the user can act on and a
//! hint telling them what to do next. The raw (already redacted) stderr tail
//! is kept in [`KopiaError::detail`] for the "show details" disclosure and for
//! [`crate::state::RunError::detail`], never as the headline.
//!
//! ## Why the match strings live here and not in kopia
//!
//! Kopia has no stable machine-readable error taxonomy — no exit-code map, no
//! `--json` error envelope. Matching on message substrings is therefore the
//! only option available, and it is a *lossy* one: a kopia release may reword
//! a message and silently demote a failure to [`KopiaFailure::Unknown`]. That
//! degrades gracefully (the user still sees kopia's own text) and every
//! pattern below is annotated with where it comes from in kopia's source, so
//! a future upgrade can re-verify them.

use crate::error::{Error, ErrorCode};
use crate::redact;
use crate::state::RunError;
use chrono::Utc;

/// A classified kopia failure.
///
/// The GUI branches on this to decide what to offer the user: a passphrase
/// prompt, a "create repository" button, a credential editor, or a plain
/// retry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KopiaFailure {
    /// The repository passphrase we supplied was rejected.
    WrongPassword,
    /// The storage location is reachable but holds no kopia repository.
    RepositoryNotFound,
    /// `repository create` found data where it wanted an empty location.
    RepositoryExists,
    /// `repository sync-to` found a *different* repository at the destination.
    ///
    /// A copy is the same repository in a second place, so `sync-to` refuses a
    /// destination whose format blob has a different unique id. It is the one
    /// failure that looks like a bug and is really a statement about what a
    /// copy is.
    ReplicaMismatch,
    /// The per-destination config file does not describe a connection yet.
    NotConnected,
    /// The object store rejected our credentials.
    StorageAuth,
    /// The bucket named by the destination does not exist.
    BucketNotFound,
    /// Google no longer accepts the stored sign-in: expired, or revoked.
    ///
    /// Its own variant rather than [`KopiaFailure::StorageAuth`] because the
    /// remedy is a different one. Nobody has an access key to check; they
    /// have a button that opens a browser.
    GoogleSignInExpired,
    /// Google does not know the OAuth client, or does not accept its secret.
    GoogleClientRejected,
    /// The Drive API is switched off in the Google Cloud project.
    GoogleApiDisabled,
    /// The Drive folder the repository lives in is gone, or was made with a
    /// different Google client and so cannot be seen with this one.
    GoogleFolderNotFound,
    /// The storage service is asking us to slow down.
    RateLimited,
    /// DNS, TCP, TLS or timeout failure talking to the object store.
    StorageUnreachable,
    /// Another process holds the repository, or an upgrade is in progress.
    Locked,
    /// Source files could not be read, and kopia treated that as fatal.
    ///
    /// Not [`KopiaFailure::Locked`], which was where this landed: the sharing
    /// violation Windows reports for a file another program holds open says
    /// "the process cannot access the file", and so does the one it reports
    /// for a locked repository. One phrase, two entirely different situations
    /// — and the wrong one of them was shown, under a hint telling the user to
    /// wait for a backup that was not running and try again, which it never
    /// would have helped.
    SourceUnreadable,
    /// The target volume ran out of space.
    DiskFull,
    /// The OS refused access to a source file or the repository directory.
    PermissionDenied,
    /// We killed kopia because the caller cancelled the run.
    Cancelled,
    /// We killed kopia because it exceeded its time budget.
    Timeout,
    /// The kopia binary is missing, unreadable, or too old.
    Unusable,
    /// Anything we could not classify. The user sees kopia's own words.
    Unknown,
}

impl KopiaFailure {
    /// A complete sentence, safe for a notification, with no jargon and no
    /// stderr fragments.
    pub fn message(&self) -> &'static str {
        match self {
            KopiaFailure::WrongPassword => "The repository passphrase was rejected by kopia.",
            KopiaFailure::RepositoryNotFound => {
                "There is no backup repository at this destination yet."
            }
            KopiaFailure::RepositoryExists => {
                "That location already contains data, so a new repository cannot be created there."
            }
            KopiaFailure::ReplicaMismatch => {
                "This destination already holds a different repository, so it cannot be a copy of another one."
            }
            KopiaFailure::NotConnected => "This destination is not connected to its repository.",
            KopiaFailure::StorageAuth => {
                "The storage provider rejected the access key for this destination."
            }
            KopiaFailure::BucketNotFound => "The bucket does not exist on this provider.",
            KopiaFailure::GoogleSignInExpired => {
                "Google no longer accepts superbackup's sign-in for this account."
            }
            KopiaFailure::GoogleClientRejected => {
                "Google did not accept the client ID and client secret for this account."
            }
            KopiaFailure::GoogleApiDisabled => {
                "The Google Drive API is not switched on in the Google Cloud project this account's client belongs to."
            }
            KopiaFailure::GoogleFolderNotFound => {
                "The Google Drive folder for this destination cannot be found."
            }
            KopiaFailure::RateLimited => {
                "The storage service is limiting how fast this account may be used right now."
            }
            KopiaFailure::StorageUnreachable => "The storage provider could not be reached.",
            KopiaFailure::Locked => {
                "The repository is in use by another process and cannot be modified right now."
            }
            KopiaFailure::SourceUnreadable => {
                "Some files could not be read, so no snapshot was created."
            }
            KopiaFailure::DiskFull => "The destination ran out of free space.",
            KopiaFailure::PermissionDenied => {
                "Access was denied while reading a source file or writing to the destination."
            }
            KopiaFailure::Cancelled => "The backup was cancelled.",
            KopiaFailure::Timeout => {
                "kopia did not finish within the allowed time and was stopped."
            }
            KopiaFailure::Unusable => "The kopia executable could not be used.",
            KopiaFailure::Unknown => "kopia reported an error.",
        }
    }

    /// What to do about it. Shown under the message in the GUI and printed
    /// after the error in the CLI.
    pub fn hint(&self) -> Option<&'static str> {
        match self {
            KopiaFailure::WrongPassword => Some(
                "Unlock the vault and check the destination's passphrase. A repository passphrase cannot be recovered, only replaced from a machine that still has it.",
            ),
            KopiaFailure::RepositoryNotFound => {
                Some("Use \"Create repository\" on this destination, or point it at the folder or prefix that already holds one.")
            }
            KopiaFailure::ReplicaMismatch => Some(
                "A copy is the same repository in a second place, so it has to start empty or already be a copy of the same source. Point this destination at an empty folder or key prefix, or delete what is there, and run the job again.",
            ),
            KopiaFailure::RepositoryExists => Some(
                "Connect to the existing repository instead, or choose an empty folder or key prefix.",
            ),
            KopiaFailure::NotConnected => {
                Some("Run \"Test connection\" on the destination; superbackup will reconnect it.")
            }
            KopiaFailure::StorageAuth => {
                Some("Check the access key and secret on the storage provider, and that the key is allowed to write to this bucket.")
            }
            KopiaFailure::BucketNotFound => {
                Some("Create the bucket at the provider, or correct the bucket name on the destination.")
            }
            KopiaFailure::GoogleSignInExpired => Some(
                "Open the Google account under Storage providers and choose \"Sign in again\". If this happens every seven days, the app is still in \"Testing\" in the Google Cloud console: publish it, then sign in once more.",
            ),
            KopiaFailure::GoogleClientRejected => Some(
                "Open the Google account under Storage providers and check the client ID and secret. If the client was deleted in the Google Cloud console — Google removes clients that go unused for six months — create a new one; the setup guide walks through it.",
            ),
            KopiaFailure::GoogleApiDisabled => Some(
                "In the Google Cloud console, open the Google Drive API page for the project, press Enable, wait a minute, and run the backup again.",
            ),
            KopiaFailure::GoogleFolderNotFound => Some(
                "If the folder was deleted, restore it from the bin in Google Drive. If the Google client was replaced, the folder made with the old one is invisible to the new one: sign in with the original client, or create a new destination.",
            ),
            KopiaFailure::RateLimited => {
                Some("Nothing to do: superbackup tries again by itself. If it keeps happening, lower the upload parallelism or spread the jobs out.")
            }
            KopiaFailure::StorageUnreachable => {
                Some("Check the network connection and the provider's endpoint and region.")
            }
            KopiaFailure::Locked => {
                Some("Wait for the other backup or maintenance run to finish, then try again.")
            }
            KopiaFailure::SourceUnreadable => Some(
                "The files are open in another program — an editor's lock file, a build's temporary output. Turn on \"Leave out files that cannot be read\" for this job and they will be skipped and counted instead of stopping the backup, or exclude the folder they are in.",
            ),
            KopiaFailure::DiskFull => {
                Some("Free space at the destination, or run maintenance to drop unreferenced data.")
            }
            KopiaFailure::PermissionDenied => {
                Some("Run superbackup as a user that can read the source, or install it as a service.")
            }
            KopiaFailure::Timeout => {
                Some("Raise the job timeout, or split a very large source into several jobs.")
            }
            KopiaFailure::Unusable => {
                Some("Run `superbackup doctor --fix` to download a supported kopia build.")
            }
            KopiaFailure::Cancelled | KopiaFailure::Unknown => None,
        }
    }

    /// The stable error code emitted in `--json` output and over IPC.
    pub fn error_code(&self) -> ErrorCode {
        match self {
            KopiaFailure::WrongPassword => ErrorCode::BadPassphrase,
            KopiaFailure::RepositoryExists => ErrorCode::RepoExists,
            KopiaFailure::ReplicaMismatch => ErrorCode::RepoExists,
            KopiaFailure::NotConnected | KopiaFailure::RepositoryNotFound => {
                ErrorCode::RepoNotConnected
            }
            KopiaFailure::Cancelled => ErrorCode::JobCancelled,
            KopiaFailure::Unusable => ErrorCode::KopiaMissing,
            _ => ErrorCode::Kopia,
        }
    }

    /// Whether trying again unchanged could plausibly succeed. The scheduler
    /// uses this to decide between a retry and a hard stop: retrying a wrong
    /// passphrase forever just burns the user's battery.
    pub fn is_transient(&self) -> bool {
        // Deliberately not `SourceUnreadable`: the editor's lock file is there
        // for as long as the editor is open, so a retry in ninety seconds
        // fails the same way. The next scheduled run is the better bet.
        matches!(
            self,
            KopiaFailure::StorageUnreachable
                | KopiaFailure::RateLimited
                | KopiaFailure::Locked
                | KopiaFailure::Timeout
        )
    }
}

/// Substring patterns, lowercased, in most-specific-first order.
///
/// Provenance of each group is noted so a kopia upgrade can re-verify it:
/// * `invalid repository password` — `repo/format/format_blob.go`.
/// * `repository already initialized` — `repo/format/format_manager.go`.
/// * `found existing data in storage location` — `cli/command_repository_create.go`.
/// * `repository is not connected` / `not connected to a repository` — `cli/config.go`.
/// * `unable to read format blob` + `blob not found` — `repo/format/format_manager.go`
///   and `repo/blob/storage.go`.
/// * `repository upgrade in progress` — `repo/open.go`.
/// * The S3, network, and OS patterns come from the AWS/minio SDK and from Go's
///   `os`/`net` packages rather than from kopia itself, so they are the most
///   likely to drift. They are matched last and failing to match is harmless.
const PATTERNS: &[(&str, KopiaFailure)] = &[
    ("invalid repository password", KopiaFailure::WrongPassword),
    // Google Drive. Before everything else storage-shaped, because Google's
    // errors arrive wrapped in kopia's — `unable to read format blob: …
    // googleapi: Error 403: … accessNotConfigured` — and matching the wrapper
    // first would report a project with the API switched off as "there is no
    // repository here yet", with a button offering to create one.
    //
    // * `oauth2: "invalid_grant"` and friends — `golang.org/x/oauth2`, quoting
    //   Google's token endpoint. Seen verbatim from kopia 0.23.1:
    //   `oauth2: "invalid_client" "The OAuth client was not found."`.
    // * `could not find default credentials` — `golang.org/x/oauth2/google`,
    //   when `GOOGLE_APPLICATION_CREDENTIALS` names nothing usable. The driver
    //   always sets it, so this means the file was removed under a running
    //   kopia; signing in again is still the thing that fixes it.
    // * `accessNotConfigured`, `storageQuotaExceeded`, `userRateLimitExceeded`
    //   — the `reason` field of a Drive API error, which `googleapi.Error`
    //   prints after the message.
    // * `googleapi: Error 404` — a folder id Drive does not know. A missing
    //   *blob* never produces this: kopia looks blobs up by listing the
    //   folder, and reports its own `BLOB not found`.
    ("invalid_grant", KopiaFailure::GoogleSignInExpired),
    ("token has been expired or revoked", KopiaFailure::GoogleSignInExpired),
    ("could not find default credentials", KopiaFailure::GoogleSignInExpired),
    ("invalid_client", KopiaFailure::GoogleClientRejected),
    ("unauthorized_client", KopiaFailure::GoogleClientRejected),
    ("deleted_client", KopiaFailure::GoogleClientRejected),
    ("accessnotconfigured", KopiaFailure::GoogleApiDisabled),
    ("service_disabled", KopiaFailure::GoogleApiDisabled),
    ("has not been used in project", KopiaFailure::GoogleApiDisabled),
    ("storagequotaexceeded", KopiaFailure::DiskFull),
    ("storage quota has been exceeded", KopiaFailure::DiskFull),
    ("userratelimitexceeded", KopiaFailure::RateLimited),
    ("ratelimitexceeded", KopiaFailure::RateLimited),
    ("googleapi: error 404", KopiaFailure::GoogleFolderNotFound),
    // `repo/blob` when `sync-to` finds a format blob with a different unique
    // id. Checked before the generic "existing data" patterns, because it is
    // the more specific statement of the same situation.
    ("destination repository contains incompatible data", KopiaFailure::ReplicaMismatch),
    ("found existing data in storage location", KopiaFailure::RepositoryExists),
    ("repository already initialized", KopiaFailure::RepositoryExists),
    ("repository is not connected", KopiaFailure::NotConnected),
    ("not connected to a repository", KopiaFailure::NotConnected),
    ("repository not initialized", KopiaFailure::RepositoryNotFound),
    ("unable to read format blob", KopiaFailure::RepositoryNotFound),
    ("repository upgrade in progress", KopiaFailure::Locked),
    // S3 / object-store credential rejection.
    ("invalidaccesskeyid", KopiaFailure::StorageAuth),
    ("signaturedoesnotmatch", KopiaFailure::StorageAuth),
    ("the request signature we calculated does not match", KopiaFailure::StorageAuth),
    ("invalid access key", KopiaFailure::StorageAuth),
    ("accessdenied", KopiaFailure::StorageAuth),
    ("access denied", KopiaFailure::StorageAuth),
    ("nosuchbucket", KopiaFailure::BucketNotFound),
    ("specified bucket does not exist", KopiaFailure::BucketNotFound),
    // Disk / filesystem.
    ("no space left on device", KopiaFailure::DiskFull),
    ("not enough space on the disk", KopiaFailure::DiskFull),
    ("insufficient disk space", KopiaFailure::DiskFull),
    ("disk quota exceeded", KopiaFailure::DiskFull),
    // Source files, before the sharing-violation patterns below.
    //
    // kopia says this once at the end, having already listed each file it
    // could not open — and each of *those* lines carries the operating
    // system's sharing-violation wording, which is the same wording a locked
    // repository produces. Matching the summary first is what tells the two
    // apart: it only ever appears for a source walk.
    ("fatal error(s) while snapshotting", KopiaFailure::SourceUnreadable),
    ("error when processing", KopiaFailure::SourceUnreadable),
    // Sharing violations look like permission errors but mean "locked".
    ("being used by another process", KopiaFailure::Locked),
    ("the process cannot access the file", KopiaFailure::Locked),
    ("resource temporarily unavailable", KopiaFailure::Locked),
    ("permission denied", KopiaFailure::PermissionDenied),
    ("access is denied", KopiaFailure::PermissionDenied),
    ("operation not permitted", KopiaFailure::PermissionDenied),
    // Network. Checked late: "connection refused" can appear inside a longer
    // credential error, and mis-labelling that as a network fault is worse
    // than the other way round.
    ("no such host", KopiaFailure::StorageUnreachable),
    ("connection refused", KopiaFailure::StorageUnreachable),
    ("connection reset", KopiaFailure::StorageUnreachable),
    ("network is unreachable", KopiaFailure::StorageUnreachable),
    ("i/o timeout", KopiaFailure::StorageUnreachable),
    ("context deadline exceeded", KopiaFailure::StorageUnreachable),
    ("tls handshake", KopiaFailure::StorageUnreachable),
    ("x509:", KopiaFailure::StorageUnreachable),
    ("dial tcp", KopiaFailure::StorageUnreachable),
    // `BLOB not found` on its own is ambiguous (a corrupt repository produces
    // it too), so it is the last repository-shaped pattern we try.
    ("blob not found", KopiaFailure::RepositoryNotFound),
];

/// Classify kopia's output. `text` should be the captured stderr — already
/// redacted, because this result is shown to the user.
pub fn classify(text: &str) -> KopiaFailure {
    let lower = text.to_ascii_lowercase();
    for (needle, failure) in PATTERNS {
        if lower.contains(needle) {
            return *failure;
        }
    }
    KopiaFailure::Unknown
}

/// A kopia invocation that failed, in a shape the GUI, the log, and the run
/// history can all consume without re-deriving anything.
#[derive(Debug, Clone)]
pub struct KopiaError {
    pub failure: KopiaFailure,
    /// The kopia subcommand, e.g. `repository create s3`. Never contains an
    /// argument value, so it is always safe to log.
    pub command: String,
    /// Process exit status, when kopia actually ran and exited.
    pub status: Option<i32>,
    /// The headline sentence. Defaults to [`KopiaFailure::message`] but a
    /// caller may replace it with something more specific.
    pub message: String,
    pub hint: Option<&'static str>,
    /// Redacted tail of kopia's stderr, for the "details" disclosure.
    pub detail: Option<String>,
}

impl KopiaError {
    /// Build from a failed invocation. `stderr` must already be redacted;
    /// it is scrubbed again here because double-scrubbing is idempotent and
    /// forgetting once is not recoverable.
    pub fn from_output(command: impl Into<String>, status: Option<i32>, stderr: &str) -> Self {
        let detail = redact::scrub(stderr).trim().to_string();
        let failure = classify(&detail);
        KopiaError {
            failure,
            command: command.into(),
            status,
            message: failure.message().to_string(),
            hint: failure.hint(),
            detail: if detail.is_empty() { None } else { Some(truncate_tail(&detail, 4096)) },
        }
    }

    /// A failure that did not come from kopia's own output — a spawn error, a
    /// cancellation, a timeout, unparseable output.
    pub fn local(
        command: impl Into<String>,
        failure: KopiaFailure,
        detail: impl Into<Option<String>>,
    ) -> Self {
        KopiaError {
            failure,
            command: command.into(),
            status: None,
            message: failure.message().to_string(),
            hint: failure.hint(),
            detail: detail.into().map(|d| redact::scrub(&d).into_owned()),
        }
    }

    /// Replace the headline with something more specific while keeping the
    /// classification. Used where the driver knows more than the text does —
    /// "the folder C:\backup is not a repository", say.
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = message.into();
        self
    }

    pub fn is_transient(&self) -> bool {
        self.failure.is_transient()
    }

    /// The record written into [`crate::state::DestinationRun::error`].
    pub fn to_run_error(&self) -> RunError {
        RunError {
            code: self.failure.error_code(),
            message: self.message.clone(),
            hint: self.hint.map(|h| h.to_string()),
            detail: self.detail.clone(),
            occurred_at: Utc::now(),
        }
    }
}

impl std::fmt::Display for KopiaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)?;
        if let Some(d) = &self.detail {
            // One line only: the full detail belongs in the disclosure, not
            // in a log line or a notification body.
            if let Some(first) = d.lines().next_back() {
                write!(f, " ({first})")?;
            }
        }
        Ok(())
    }
}

impl std::error::Error for KopiaError {}

impl From<KopiaError> for Error {
    /// Map onto the crate-wide error type, preferring a specific variant so
    /// that `ErrorCode` stays meaningful for automation, and falling back to
    /// [`Error::Kopia`] with the *actionable* message rather than raw stderr.
    fn from(e: KopiaError) -> Error {
        match e.failure {
            KopiaFailure::WrongPassword => Error::BadPassphrase,
            // The sentence, not the command. These variants carry a finished
            // message; handing them `kopia snapshot list` produced "repository
            // kopia snapshot list is not connected", which names the wrong
            // thing and explains nothing.
            KopiaFailure::RepositoryExists => Error::RepoExists(e.message.clone()),
            KopiaFailure::NotConnected | KopiaFailure::RepositoryNotFound => {
                Error::RepoNotConnected(e.message.clone())
            }
            KopiaFailure::Cancelled => Error::JobCancelled(e.message.clone()),
            KopiaFailure::Unusable => Error::KopiaMissing,
            _ => Error::Kopia { status: e.status.unwrap_or(-1), stderr: e.to_string() },
        }
    }
}

/// Keep the *end* of a long error: Go error chains put the root cause last.
fn truncate_tail(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let start = s.len() - max;
    // Do not split a UTF-8 sequence.
    let start = (start..s.len()).find(|i| s.is_char_boundary(*i)).unwrap_or(s.len());
    format!("… {}", &s[start..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_failure_has_a_message() {
        for f in [
            KopiaFailure::WrongPassword,
            KopiaFailure::RepositoryNotFound,
            KopiaFailure::RepositoryExists,
            KopiaFailure::NotConnected,
            KopiaFailure::StorageAuth,
            KopiaFailure::BucketNotFound,
            KopiaFailure::GoogleSignInExpired,
            KopiaFailure::GoogleClientRejected,
            KopiaFailure::GoogleApiDisabled,
            KopiaFailure::GoogleFolderNotFound,
            KopiaFailure::RateLimited,
            KopiaFailure::StorageUnreachable,
            KopiaFailure::Locked,
            KopiaFailure::SourceUnreadable,
            KopiaFailure::DiskFull,
            KopiaFailure::PermissionDenied,
            KopiaFailure::Cancelled,
            KopiaFailure::Timeout,
            KopiaFailure::Unusable,
            KopiaFailure::Unknown,
        ] {
            assert!(!f.message().is_empty(), "{f:?} has no message");
        }
    }

    /// A file another program holds open is not a locked repository.
    ///
    /// Both produce Windows' sharing-violation wording, so the summary line
    /// kopia prints at the end of a source walk is what tells them apart. This
    /// is real output from a workspace backup that failed on three Unity
    /// files: 110,052 processed, 15 GB read, nothing kept, and a message
    /// telling the user to wait for a backup that was not running.
    #[test]
    fn locked_source_files_are_not_a_locked_repository() {
        let snapshotting = concat!(
            r#"! Error when processing "brumbrum2/Temp/UnityLockfile": unable to open file: "#,
            r"unable to open local file: open C:\Users\Andreas\workspace\brumbrum2\Temp\",
            r"UnityLockfile: The process cannot access the file because it is being used by ",
            "another process.\n",
            r"Found 3 fatal error(s) while snapshotting Andreas@awpc34:C:\Users\Andreas\work.",
        );
        assert_eq!(
            classify(snapshotting),
            KopiaFailure::SourceUnreadable,
            "the sharing violation is about the source, not the repository"
        );
        // And the remedy has to be one that could work. "Wait and try again"
        // cannot: the lock file is there for as long as the editor is.
        assert!(!KopiaFailure::SourceUnreadable.is_transient());
        let hint = KopiaFailure::SourceUnreadable.hint().expect("a hint");
        assert!(hint.contains("cannot be read"), "{hint}");

        // The repository case still classifies as it did.
        let repository = concat!(
            "error opening repository: unable to acquire lock: the process cannot access the ",
            "file because it is being used by another process",
        );
        assert_eq!(classify(repository), KopiaFailure::Locked);
        assert!(KopiaFailure::Locked.is_transient());
    }

    /// Real stderr from kopia 0.23.1's Drive backend, and the shapes Google's
    /// API errors take inside it.
    #[test]
    fn googles_refusals_are_told_apart_and_none_is_mistaken_for_a_missing_repository() {
        // Captured from `kopia repository connect gdrive` with a client ID
        // Google has never heard of.
        let unknown_client = concat!(
            "can't connect to storage: unable to list from the folder: List in ListBlobs(",
            "kopia-gdrive-storage-initializing-1796860516221096800): unexpected Google Drive ",
            "error: Get \"https://www.googleapis.com/drive/v3/files?alt=json\": oauth2: ",
            "\"invalid_client\" \"The OAuth client was not found.\"",
        );
        assert_eq!(classify(unknown_client), KopiaFailure::GoogleClientRejected);

        let expired =
            "unable to list: oauth2: \"invalid_grant\" \"Token has been expired or revoked.\"";
        assert_eq!(classify(expired), KopiaFailure::GoogleSignInExpired);
        assert_eq!(
            classify(
                "unable to initialize token source: google: could not find default credentials."
            ),
            KopiaFailure::GoogleSignInExpired
        );

        // Wrapped in kopia's own "unable to read format blob", which on its
        // own means "no repository here". The API being off must win.
        let api_off = concat!(
            "unable to read format blob: googleapi: Error 403: Google Drive API has not been ",
            "used in project 482913057746 before or it is disabled., accessNotConfigured",
        );
        assert_eq!(classify(api_off), KopiaFailure::GoogleApiDisabled);

        let missing_folder =
            "unable to list from the folder: googleapi: Error 404: File not found: 1AbC., notFound";
        assert_eq!(classify(missing_folder), KopiaFailure::GoogleFolderNotFound);

        let full = "error writing blob: googleapi: Error 403: The user's Drive storage quota has been exceeded., storageQuotaExceeded";
        assert_eq!(classify(full), KopiaFailure::DiskFull);

        let slow = "googleapi: Error 403: User rate limit exceeded., userRateLimitExceeded";
        assert_eq!(classify(slow), KopiaFailure::RateLimited);
        assert!(KopiaFailure::RateLimited.is_transient());

        // An expired sign-in is not fixed by trying again in ninety seconds.
        assert!(!KopiaFailure::GoogleSignInExpired.is_transient());
        assert!(KopiaFailure::GoogleSignInExpired
            .hint()
            .unwrap_or_default()
            .contains("Sign in again"));

        // And an empty Drive folder is still simply "no repository yet".
        assert_eq!(
            classify("unable to read format blob: BLOB not found"),
            KopiaFailure::RepositoryNotFound
        );
    }

    #[test]
    fn truncate_keeps_the_root_cause() {
        let long = format!("{}root cause here", "x".repeat(9000));
        let t = truncate_tail(&long, 100);
        assert!(t.ends_with("root cause here"));
        assert!(t.len() < 200);
    }
}
