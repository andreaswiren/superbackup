//! Google Drive, as the daemon sees it: the sign-in it runs, and the questions
//! it asks Drive directly.
//!
//! ## Why the daemon runs the sign-in
//!
//! The result of a sign-in is two secrets, and the vault they go into is the
//! daemon's. Running it anywhere else would mean a refresh token crossing the
//! socket, and the protocol has no command that carries one — in either
//! direction — for exactly that reason. So the daemon opens the loopback
//! listener, waits for Google's redirect, exchanges the code and stores what
//! comes back; the only thing a client is ever handed is the address to open
//! in a browser, which contains nothing secret.
//!
//! It also means the sign-in works when the daemon is a service with no
//! desktop: the browser belongs to whoever is at the keyboard, and
//! `127.0.0.1` is the same machine for both.
//!
//! ## One at a time
//!
//! A sign-in holds a listening port and waits for a person. Two of them at
//! once would be two tabs racing to be the one that counts, so there is one
//! slot: starting a sign-in cancels whichever was waiting. The slot keeps the
//! *outcome* of the last one as well, because the client learns it by asking —
//! `google.sign_in_status` — and may ask a moment after it ended.
//!
//! ## What never leaves here
//!
//! The PKCE verifier, the client secret, the authorization code, the access
//! token and the refresh token. None is logged, put in an event, or returned.
//! Events name the account by its e-mail address, which the user typed into
//! Google themselves and which is shown on the provider list anyway.

use std::sync::Mutex;

use chrono::{DateTime, Utc};
use superbackup_core::google::oauth::{refresh_access_token, SIGN_IN_TIMEOUT};
use superbackup_core::google::{
    self, drive, Endpoints, GoogleClient, GoogleCredentials, GoogleError, PendingSignIn, SetupStep,
    SignedIn,
};
use superbackup_core::ipc::protocol::{
    GoogleFolderReply, GoogleSignInFailure, GoogleSignInReply, GoogleSignInState, ProbeReply,
};
use superbackup_core::ipc::SecretString;
use superbackup_core::model::{
    default_google_drive_folder, sanitise_drive_folder_name, Config, Destination, ProviderKind,
    StorageProvider, GOOGLE_DRIVE_ROOT_FOLDER,
};
use superbackup_core::secret::Secret;
use superbackup_core::state::Event;
use superbackup_core::{Error, Result};
use uuid::Uuid;

use super::handler::{copy_no_repository_yet, replica_source_name, DaemonHandler};
use super::runtime::resolve_provider;

/// What a new Google account is called when nobody named it.
const DEFAULT_ACCOUNT_NAME: &str = "Google Drive";

// ---------------------------------------------------------------------------
// The sign-in slot
// ---------------------------------------------------------------------------

/// The one sign-in the daemon is running, or the outcome of the last one.
#[derive(Debug)]
pub struct GoogleSessions {
    /// Where Google is. Production addresses unless a test moved them.
    endpoints: Mutex<Endpoints>,
    current: Mutex<Option<Session>>,
}

#[derive(Debug)]
struct Session {
    id: String,
    state: GoogleSignInState,
    auth_url: Option<String>,
    gives_up_at: Option<DateTime<Utc>>,
    /// The account it was saved as, once completed.
    provider: Option<Uuid>,
    error: Option<GoogleSignInFailure>,
    /// Fires the waiting task's cancellation. `Some` exactly while pending.
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
}

/// How a sign-in ended.
#[derive(Debug)]
enum Ended {
    Completed(Uuid),
    Failed(GoogleSignInFailure),
    Cancelled,
}

/// A session with the sender left behind: what a reply is built from.
#[derive(Debug, Clone)]
struct SessionView {
    id: String,
    state: GoogleSignInState,
    auth_url: Option<String>,
    gives_up_at: Option<DateTime<Utc>>,
    provider: Option<Uuid>,
    error: Option<GoogleSignInFailure>,
}

impl Session {
    fn view(&self) -> SessionView {
        SessionView {
            id: self.id.clone(),
            state: self.state,
            auth_url: self.auth_url.clone(),
            gives_up_at: self.gives_up_at,
            provider: self.provider,
            error: self.error.clone(),
        }
    }

    /// Stop being pending. The address and the deadline go with it: an
    /// address whose listener is closed must not be offered to anyone.
    fn end(&mut self, how: Ended) {
        self.auth_url = None;
        self.gives_up_at = None;
        self.cancel = None;
        match how {
            Ended::Completed(provider) => {
                self.state = GoogleSignInState::Completed;
                self.provider = Some(provider);
            }
            Ended::Failed(failure) => {
                self.state = GoogleSignInState::Failed;
                self.error = Some(failure);
            }
            Ended::Cancelled => self.state = GoogleSignInState::Cancelled,
        }
    }
}

impl Default for GoogleSessions {
    fn default() -> Self {
        GoogleSessions::new()
    }
}

impl GoogleSessions {
    pub fn new() -> GoogleSessions {
        GoogleSessions { endpoints: Mutex::new(Endpoints::google()), current: Mutex::new(None) }
    }

    pub fn endpoints(&self) -> Endpoints {
        self.endpoints.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Point the daemon at something other than Google.
    ///
    /// For tests, which stand a local server in for all three of Google's
    /// addresses. Nothing in the product calls it, and nothing on the socket
    /// can: there is no command that reaches it.
    #[allow(dead_code)]
    pub fn set_endpoints(&self, endpoints: Endpoints) {
        *self.endpoints.lock().unwrap_or_else(|e| e.into_inner()) = endpoints;
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Session>> {
        self.current.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Take the slot for a new sign-in, cancelling whichever was waiting.
    fn begin(
        &self,
        id: String,
        auth_url: String,
        gives_up_at: DateTime<Utc>,
        cancel: tokio::sync::oneshot::Sender<()>,
    ) {
        let mut slot = self.slot();
        if let Some(previous) = slot.as_mut() {
            if let Some(stop) = previous.cancel.take() {
                // The task may already be gone; a closed channel is fine.
                let _ = stop.send(());
            }
        }
        *slot = Some(Session {
            id,
            state: GoogleSignInState::Pending,
            auth_url: Some(auth_url),
            gives_up_at: Some(gives_up_at),
            provider: None,
            error: None,
            cancel: Some(cancel),
        });
    }

    /// Record how a sign-in ended — if it is still the one in the slot and
    /// has not been ended already. A task that was cancelled and replaced
    /// must not overwrite its successor's state when it finally unwinds.
    fn end(&self, id: &str, how: Ended) {
        let mut slot = self.slot();
        if let Some(session) = slot.as_mut() {
            if session.id == id && session.state == GoogleSignInState::Pending {
                session.end(how);
            }
        }
    }

    fn view(&self, id: &str) -> Option<SessionView> {
        self.slot().as_ref().filter(|s| s.id == id).map(Session::view)
    }

    /// Cancel a pending sign-in. One that has already ended is left as it
    /// ended, and that is what comes back.
    fn cancel(&self, id: &str) -> Option<SessionView> {
        let mut slot = self.slot();
        let session = slot.as_mut().filter(|s| s.id == id)?;
        if session.state == GoogleSignInState::Pending {
            if let Some(stop) = session.cancel.take() {
                let _ = stop.send(());
            }
            session.end(Ended::Cancelled);
        }
        Some(session.view())
    }

    /// Stop waiting, whatever is waiting. Called when the vault locks: a
    /// sign-in that completed after that could not be saved anyway, and an
    /// open port waiting on behalf of nobody is not something to leave behind.
    pub fn cancel_any(&self) {
        let mut slot = self.slot();
        if let Some(session) = slot.as_mut() {
            if session.state == GoogleSignInState::Pending {
                if let Some(stop) = session.cancel.take() {
                    let _ = stop.send(());
                }
                session.end(Ended::Cancelled);
            }
        }
    }
}

/// Everything the waiting task needs to save a sign-in once it has one.
#[derive(Debug)]
struct SignInPlan {
    session: String,
    /// The account being signed in to again, or `None` for a new one.
    existing: Option<Uuid>,
    /// What a new account will be called.
    name: String,
    client_id: String,
}

// ---------------------------------------------------------------------------
// The commands
// ---------------------------------------------------------------------------

impl DaemonHandler {
    /// `google.sign_in_start`.
    pub(super) async fn start_google_sign_in(
        &self,
        provider: Option<String>,
        client_id: Option<String>,
        client_secret: Option<SecretString>,
        name: Option<String>,
    ) -> Result<GoogleSignInReply> {
        self.require_unlocked().await?;
        let config = self.config().await;

        let existing = match provider.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
            Some(needle) => {
                let found = resolve_provider(&config, needle)?.clone();
                if found.google().is_none() {
                    return Err(Error::Validation(format!(
                        "\"{}\" is not a Google account, so there is nothing to sign in to.",
                        found.name
                    )));
                }
                Some(found)
            }
            None => None,
        };
        let stored = existing.as_ref().and_then(|p| p.google());

        let client_id = client_id
            .map(|c| c.trim().to_string())
            .filter(|c| !c.is_empty())
            .or_else(|| stored.map(|g| g.client_id.to_string()))
            .ok_or_else(|| {
                Error::Validation(
                    "A client ID is needed to sign in to Google. It is the long value ending \
                     in .apps.googleusercontent.com that Google shows when the client is created."
                        .into(),
                )
            })?;
        google::check_client_id(&client_id)
            .map_err(|problem| Error::Validation(problem.message().to_string()))?;

        let client_secret =
            match (client_secret, stored) {
                (Some(supplied), _) => {
                    // Trimmed, because a secret copied out of a web page arrives
                    // with a trailing newline often enough to matter, and Google
                    // then answers `invalid_client` about a value that looks
                    // right on screen.
                    let text = supplied.expose().expose_str().map(str::trim).unwrap_or_default();
                    google::check_client_secret(text)
                        .map_err(|message| Error::Validation(message.to_string()))?;
                    Secret::from_str(text)
                }
                (None, Some(account)) => {
                    let held = self.runtime.store.lock().await.secret(account.client_secret_ref)?;
                    held.ok_or_else(|| {
                        Error::Validation(
                            "This Google account has no client secret stored. Paste the client \
                         secret again; it is in the Google Cloud console under Clients."
                                .into(),
                        )
                    })?
                }
                (None, None) => return Err(Error::Validation(
                    "A client secret is needed to sign in to Google. It starts with GOCSPX- and \
                     is shown beside the client ID when the client is created."
                        .into(),
                )),
            };

        let name = match &existing {
            Some(found) => found.name.clone(),
            None => free_account_name(&config, name.as_deref())?,
        };

        let endpoints = self.runtime.google.endpoints();
        let client = GoogleClient::with_endpoints(endpoints.clone())?;
        // Naming the account lets Google preselect it, which matters when the
        // browser is signed in to several: the backups are in one particular
        // Drive, and signing in to another would not find them.
        let hint = stored.and_then(|g| g.account_email).map(str::to_string);
        let pending = PendingSignIn::begin(&endpoints, &client_id, hint.as_deref()).await?;

        let session = Uuid::new_v4().simple().to_string();
        let gives_up_at = Utc::now()
            + chrono::Duration::from_std(SIGN_IN_TIMEOUT)
                .unwrap_or_else(|_| chrono::Duration::minutes(5));
        let auth_url = pending.auth_url().to_string();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        self.runtime.google.begin(session.clone(), auth_url.clone(), gives_up_at, stop);

        let plan = SignInPlan {
            session: session.clone(),
            existing: existing.as_ref().map(|p| p.id),
            name,
            client_id,
        };
        let handler = self.clone();
        tokio::spawn(async move {
            // A dropped sender counts as a cancellation too: it means the
            // session that owned it is gone.
            let cancelled = async move {
                let _ = stopped.await;
            };
            let outcome =
                pending.complete(&client, &client_secret, SIGN_IN_TIMEOUT, cancelled).await;
            handler.finish_google_sign_in(plan, client_secret, outcome).await;
        });

        Ok(GoogleSignInReply {
            session,
            state: GoogleSignInState::Pending,
            auth_url: Some(auth_url),
            gives_up_at: Some(gives_up_at),
            provider: None,
            error: None,
        })
    }

    /// The tail of a sign-in: runs on the waiting task, after the browser.
    async fn finish_google_sign_in(
        &self,
        plan: SignInPlan,
        client_secret: Secret,
        outcome: std::result::Result<SignedIn, GoogleError>,
    ) {
        let signed_in = match outcome {
            Ok(signed_in) => signed_in,
            Err(GoogleError::Cancelled) => {
                self.runtime.google.end(&plan.session, Ended::Cancelled);
                return;
            }
            Err(error) => {
                self.runtime.record_event(Event::warn(
                    "google.sign_in_failed",
                    format!("A Google sign-in did not finish: {}", error.message()),
                ));
                self.runtime
                    .google
                    .end(&plan.session, Ended::Failed(GoogleSignInFailure::from(&error)));
                return;
            }
        };

        let email = signed_in.account.email.clone();
        match self.store_google_sign_in(&plan, client_secret, signed_in).await {
            Ok(id) => {
                self.runtime.record_event(Event::info(
                    "google.signed_in",
                    format!("Signed in to Google Drive as {email}."),
                ));
                self.runtime.google.end(&plan.session, Ended::Completed(id));
            }
            Err(failure) => {
                self.runtime.record_event(Event::warn(
                    "google.sign_in_failed",
                    format!("A Google sign-in was approved but not kept: {}", failure.message),
                ));
                self.runtime.google.end(&plan.session, Ended::Failed(failure));
            }
        }
    }

    /// Put an approved sign-in in the vault and the account in the
    /// configuration.
    ///
    /// The secrets go in first. If the configuration then fails to save, the
    /// vault holds two entries nothing points at, which the orphan collector
    /// removes; the other order would leave a provider that claims to be
    /// signed in and is not.
    async fn store_google_sign_in(
        &self,
        plan: &SignInPlan,
        client_secret: Secret,
        signed_in: SignedIn,
    ) -> std::result::Result<Uuid, GoogleSignInFailure> {
        let not_saved = |why: String| GoogleSignInFailure {
            code: "not_saved".into(),
            message: format!("Google approved the sign-in, but it could not be saved: {why}"),
            hint: Some("Unlock superbackup if it has locked, then sign in again.".into()),
            fix_step: Some(SetupStep::SignIn),
            help_url: None,
        };

        let now = Utc::now();
        let config = self.config().await;
        let id = plan.existing.unwrap_or_else(Uuid::new_v4);
        let before = plan.existing.and_then(|id| config.provider(&id)).and_then(|p| p.google());
        let (secret_ref, token_ref) =
            match (plan.existing, before) {
                (Some(_), Some(account)) => {
                    // The backups of every destination on this account are in one
                    // particular Drive. A different Google account would sign in
                    // perfectly and then find none of them.
                    let in_use = !config.destinations_using(&id).is_empty();
                    if let Some(expected) = account.account_email.filter(|_| in_use) {
                        if !expected.eq_ignore_ascii_case(&signed_in.account.email) {
                            return Err(GoogleSignInFailure {
                                code: "different_account".into(),
                                message: format!(
                                "You signed in as {}, but this connection is {expected} and its \
                                 backups are in that account's Drive.",
                                signed_in.account.email
                            ),
                                hint: Some(format!(
                                    "Sign in again and choose {expected}. To back up to the other \
                                 account as well, add it as a new Google Drive destination."
                                )),
                                fix_step: Some(SetupStep::SignIn),
                                help_url: None,
                            });
                        }
                    }
                    (account.client_secret_ref.clone(), account.refresh_token_ref.clone())
                }
                (Some(_), None) => return Err(not_saved(
                    "the Google account was removed from superbackup while you were signing in."
                        .into(),
                )),
                (None, _) => ProviderKind::google_secret_refs(&id),
            };

        // Google's `refresh_token_expires_in`, when it sent one: the sign-in
        // has a finite life and this is when it ends.
        let expires_at = signed_in
            .expires_in
            .and_then(|seconds| i64::try_from(seconds).ok())
            .and_then(chrono::Duration::try_seconds)
            .and_then(|life| now.checked_add_signed(life));

        {
            let mut store = self.runtime.store.lock().await;
            if store.is_locked() {
                return Err(not_saved("superbackup locked in the meantime.".into()));
            }
            store
                .put_secret(secret_ref.clone(), client_secret)
                .and_then(|()| store.put_secret(token_ref.clone(), signed_in.refresh_token.clone()))
                .map_err(|e| not_saved(e.to_string()))?;
        }

        let kind = ProviderKind::GoogleDrive {
            client_id: plan.client_id.clone(),
            client_secret_ref: secret_ref,
            refresh_token_ref: token_ref,
            account_email: Some(signed_in.account.email.clone()),
            account_name: signed_in.account.display_name.clone(),
            signed_in_at: Some(now),
            sign_in_expires_at: expires_at,
        };
        let name = plan.name.clone();
        self.commit(move |config| {
            match config.providers.iter_mut().find(|p| p.id == id) {
                Some(slot) => {
                    slot.kind = kind;
                    slot.last_verified_at = Some(now);
                }
                None => config.providers.push(StorageProvider {
                    id,
                    name,
                    kind,
                    notes: String::new(),
                    created_at: now,
                    last_verified_at: Some(now),
                }),
            }
            Ok(())
        })
        .await
        .map_err(|e| not_saved(e.to_string()))?;
        Ok(id)
    }

    /// `google.sign_in_status`.
    pub(super) async fn google_sign_in_reply(&self, session: &str) -> Result<GoogleSignInReply> {
        let view = self.runtime.google.view(session).ok_or_else(unknown_session)?;
        Ok(self.sign_in_reply(view).await)
    }

    /// `google.sign_in_cancel`.
    pub(super) async fn cancel_google_sign_in(&self, session: &str) -> Result<GoogleSignInReply> {
        let view = self.runtime.google.cancel(session).ok_or_else(unknown_session)?;
        Ok(self.sign_in_reply(view).await)
    }

    async fn sign_in_reply(&self, view: SessionView) -> GoogleSignInReply {
        let provider = match view.provider {
            Some(id) => self.config().await.provider(&id).cloned().map(Box::new),
            None => None,
        };
        GoogleSignInReply {
            session: view.id,
            state: view.state,
            auth_url: view.auth_url,
            gives_up_at: view.gives_up_at,
            provider,
            error: view.error,
        }
    }

    /// `google.ensure_folder`.
    pub(super) async fn ensure_google_folder(
        &self,
        provider: &str,
        name: Option<String>,
    ) -> Result<GoogleFolderReply> {
        self.require_unlocked().await?;
        let config = self.config().await;
        let account = resolve_provider(&config, provider)?.clone();
        let credentials = self.google_credentials(&account).await?;
        let client = GoogleClient::with_endpoints(self.runtime.google.endpoints())?;
        let access = refresh(&client, &credentials).await?;

        let names = match name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            Some(chosen) => {
                vec![GOOGLE_DRIVE_ROOT_FOLDER.to_string(), sanitise_drive_folder_name(chosen)]
            }
            None => default_google_drive_folder(&config.machine.slug).to_vec(),
        };
        let folder = drive::ensure_folder_path(&client, &access, &names).await?;
        let repository_present =
            drive::has_child_named(&client, &access, &folder.id, drive::KOPIA_FORMAT_BLOB).await?;
        if folder.created {
            self.runtime.record_event(Event::info(
                "google.folder_created",
                format!("Created the folder \"{}\" in Google Drive.", folder.path),
            ));
        }
        Ok(GoogleFolderReply {
            provider_id: account.id,
            folder_id: folder.id,
            folder_path: folder.path,
            created: folder.created,
            repository_present,
        })
    }

    /// A Google account's sign-in, out of the vault.
    async fn google_credentials(&self, provider: &StorageProvider) -> Result<GoogleCredentials> {
        let Some(account) = provider.google() else {
            return Err(Error::Validation(format!(
                "\"{}\" is not a Google account.",
                provider.name
            )));
        };
        let store = self.runtime.store.lock().await;
        let client_secret = store.secret(account.client_secret_ref)?;
        let refresh_token = store.secret(account.refresh_token_ref)?;
        let (Some(client_secret), Some(refresh_token)) = (client_secret, refresh_token) else {
            return Err(Error::Validation(format!(
                "\"{}\" is not signed in to Google yet. Open it and choose \"Sign in with \
                 Google\".",
                provider.name
            )));
        };
        Ok(GoogleCredentials {
            client_id: account.client_id.to_string(),
            client_secret,
            refresh_token,
        })
    }

    /// `provider.test`, for a Google account: is the sign-in still good?
    ///
    /// Asks Google for a fresh access token and then who it belongs to. The
    /// first proves the client and the refresh token; the second proves the
    /// Drive API is enabled in the client's project, which is the step people
    /// miss and which nothing else reveals until the first backup.
    pub(super) async fn probe_google_account(&self, provider: &StorageProvider) -> ProbeReply {
        let failed = |detail: String| ProbeReply {
            reachable: false,
            writable: false,
            latency_ms: None,
            repository_present: None,
            detail: Some(detail),
        };
        let credentials = match self.google_credentials(provider).await {
            Ok(credentials) => credentials,
            Err(e) => return failed(e.to_string()),
        };
        let client = match GoogleClient::with_endpoints(self.runtime.google.endpoints()) {
            Ok(client) => client,
            Err(e) => return failed(describe(&e)),
        };
        let started = std::time::Instant::now();
        let account = match refresh(&client, &credentials).await {
            Ok(access) => drive::about(&client, &access).await,
            Err(e) => Err(e),
        };
        let latency = Some(started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64);
        match account {
            Ok(account) => {
                self.mark_provider_verified(provider.id).await;
                let room = match (account.quota_free(), account.quota_limit) {
                    (Some(free), Some(limit)) => {
                        format!(" {} free of {}.", human_bytes(free), human_bytes(limit))
                    }
                    _ => String::new(),
                };
                ProbeReply {
                    reachable: true,
                    // An account is not a place; nothing was written.
                    writable: false,
                    latency_ms: latency,
                    repository_present: None,
                    detail: Some(format!("Signed in to Google Drive as {}.{room}", account.email)),
                }
            }
            Err(e) => ProbeReply { latency_ms: latency, ..failed(describe(&e)) },
        }
    }

    /// `dest.test`, for a Google Drive destination.
    ///
    /// The same three facts the S3 probe reports, asked of Drive: the sign-in
    /// works and the folder is there, files can be added to it, and whether a
    /// repository is already in it. Nothing is written — Drive says whether
    /// this account may add to a folder, so there is no need to leave a probe
    /// file in somebody's Drive to find out.
    pub(super) async fn probe_google_destination(
        &self,
        destination: &Destination,
        folder_id: &str,
    ) -> ProbeReply {
        let unreachable = |detail: String| ProbeReply {
            reachable: false,
            writable: false,
            latency_ms: None,
            repository_present: None,
            detail: Some(detail),
        };
        let config = self.config().await;
        let Some(provider) =
            destination.kind.provider_id().and_then(|id| config.provider(id)).cloned()
        else {
            return unreachable(format!(
                "\"{}\" points at a Google account that is no longer in superbackup. Edit the \
                 destination and sign in again.",
                destination.name
            ));
        };
        let credentials = match self.google_credentials(&provider).await {
            Ok(credentials) => credentials,
            Err(e) => return unreachable(e.to_string()),
        };
        let client = match GoogleClient::with_endpoints(self.runtime.google.endpoints()) {
            Ok(client) => client,
            Err(e) => return unreachable(describe(&e)),
        };
        let access = match refresh(&client, &credentials).await {
            Ok(access) => access,
            Err(e) => return unreachable(describe(&e)),
        };
        let folder =
            match drive::folder(&client, &access, folder_id).await {
                Ok(folder) => folder,
                Err(GoogleError::NotFound) => return unreachable(
                    "The sign-in works, but the Drive folder this destination writes to cannot \
                     be found. It was deleted, or it belongs to another Google account, or it \
                     was not made by this client — superbackup can only see folders it created \
                     itself. Edit the destination to make a new folder."
                        .into(),
                ),
                Err(e) => return unreachable(describe(&e)),
            };
        if !folder.is_folder {
            return unreachable(format!(
                "\"{}\" in Google Drive is a file, not a folder, so nothing can be stored in it.",
                folder.name
            ));
        }

        let writable = folder.can_add_children && !folder.trashed;
        // Answered even when the folder cannot be written to: "is there a
        // repository here" is still true or false, and still worth knowing.
        let repository_present =
            drive::has_child_named(&client, &access, &folder.id, drive::KOPIA_FORMAT_BLOB)
                .await
                .ok();
        let detail = if folder.trashed {
            Some(format!(
                "The folder \"{}\" is in Google Drive's bin, and Google deletes what is there \
                 after 30 days. Open Google Drive, find it in the bin and restore it.",
                folder.name
            ))
        } else if !folder.can_add_children {
            Some(format!(
                "The folder \"{}\" can be read but not added to with this sign-in.",
                folder.name
            ))
        } else if repository_present == Some(false) {
            Some(copy_no_repository_yet(
                &destination.kind,
                replica_source_name(&config, destination).as_deref(),
            ))
        } else {
            None
        };
        ProbeReply { reachable: true, writable, latency_ms: None, repository_present, detail }
    }
}

// ---------------------------------------------------------------------------
// Small things
// ---------------------------------------------------------------------------

async fn refresh(
    client: &GoogleClient,
    credentials: &GoogleCredentials,
) -> std::result::Result<Secret, GoogleError> {
    refresh_access_token(
        client,
        &credentials.client_id,
        &credentials.client_secret,
        &credentials.refresh_token,
    )
    .await
}

/// A Google failure as one paragraph: what happened, then what to do.
fn describe(error: &GoogleError) -> String {
    match error.hint() {
        Some(hint) => format!("{} {hint}", error.message()),
        None => error.message(),
    }
}

fn unknown_session() -> Error {
    Error::Validation(
        "That Google sign-in is not known here. It was replaced by a newer one, or superbackup \
         was restarted since. Start the sign-in again."
            .into(),
    )
}

/// A name for a new Google account that no provider has yet.
///
/// A name the caller chose is checked and refused if taken — before the
/// browser opens, not after the person has been through Google's pages. The
/// default is made unique instead: nobody asked for it, so nobody should have
/// to deal with it colliding.
fn free_account_name(config: &Config, wanted: Option<&str>) -> Result<String> {
    let taken =
        |name: &str| config.providers.iter().any(|p| p.name.trim().eq_ignore_ascii_case(name));
    if let Some(chosen) = wanted.map(str::trim).filter(|n| !n.is_empty()) {
        if taken(chosen) {
            return Err(Error::Validation(format!(
                "A provider called \"{chosen}\" already exists. Choose another name for this \
                 connection."
            )));
        }
        return Ok(chosen.to_string());
    }
    if !taken(DEFAULT_ACCOUNT_NAME) {
        return Ok(DEFAULT_ACCOUNT_NAME.to_string());
    }
    Ok((2u32..)
        .map(|n| format!("{DEFAULT_ACCOUNT_NAME} {n}"))
        .find(|candidate| !taken(candidate))
        .unwrap_or_else(|| DEFAULT_ACCOUNT_NAME.to_string()))
}

/// `13.2 GB`. Decimal units, because that is what Google's own storage page
/// shows and the two numbers will be compared.
fn human_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "kB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} bytes")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot() -> (GoogleSessions, tokio::sync::oneshot::Receiver<()>) {
        let sessions = GoogleSessions::new();
        let (stop, stopped) = tokio::sync::oneshot::channel();
        sessions.begin("one".into(), "http://127.0.0.1:9/auth".into(), Utc::now(), stop);
        (sessions, stopped)
    }

    #[test]
    fn a_pending_sign_in_offers_its_address_and_an_ended_one_does_not() {
        let (sessions, _stopped) = slot();
        let pending = sessions.view("one").expect("known");
        assert_eq!(pending.state, GoogleSignInState::Pending);
        assert!(pending.auth_url.is_some() && pending.gives_up_at.is_some());

        let id = Uuid::new_v4();
        sessions.end("one", Ended::Completed(id));
        let done = sessions.view("one").expect("still known, so the outcome can be read");
        assert_eq!(done.state, GoogleSignInState::Completed);
        assert_eq!(done.provider, Some(id));
        assert!(done.auth_url.is_none(), "the listener is closed; the address is dead");
    }

    #[test]
    fn starting_a_second_sign_in_cancels_the_first() {
        let (sessions, mut first) = slot();
        let (stop, _second) = tokio::sync::oneshot::channel();
        sessions.begin("two".into(), "http://127.0.0.1:9/auth".into(), Utc::now(), stop);
        assert!(first.try_recv().is_ok(), "the first task was told to stop");
        assert!(sessions.view("one").is_none(), "and its id no longer answers");
        // When the first task unwinds it reports "cancelled" under its own id.
        // That must not touch the sign-in that replaced it.
        sessions.end("one", Ended::Cancelled);
        assert_eq!(sessions.view("two").expect("two").state, GoogleSignInState::Pending);
    }

    #[test]
    fn cancelling_stops_the_task_and_cancelling_again_changes_nothing() {
        let (sessions, mut stopped) = slot();
        assert_eq!(sessions.cancel("one").expect("known").state, GoogleSignInState::Cancelled);
        assert!(stopped.try_recv().is_ok());
        assert_eq!(sessions.cancel("one").expect("known").state, GoogleSignInState::Cancelled);
        assert!(sessions.cancel("somebody-else").is_none());
    }

    #[test]
    fn an_outcome_is_recorded_once_and_a_late_one_does_not_replace_it() {
        let (sessions, _stopped) = slot();
        sessions.cancel("one");
        sessions.end("one", Ended::Completed(Uuid::new_v4()));
        let view = sessions.view("one").expect("known");
        assert_eq!(view.state, GoogleSignInState::Cancelled);
        assert!(view.provider.is_none(), "a cancelled sign-in must not turn into an account");
    }

    #[test]
    fn a_default_name_is_made_unique_and_a_chosen_one_is_refused_when_taken() {
        let mut config = Config::default();
        assert_eq!(free_account_name(&config, None).expect("free"), "Google Drive");
        assert_eq!(free_account_name(&config, Some("  Mine ")).expect("free"), "Mine");

        let id = Uuid::new_v4();
        let (client_secret_ref, refresh_token_ref) = ProviderKind::google_secret_refs(&id);
        config.providers.push(StorageProvider {
            id,
            name: "Google Drive".into(),
            kind: ProviderKind::GoogleDrive {
                client_id: "1-a.apps.googleusercontent.com".into(),
                client_secret_ref,
                refresh_token_ref,
                account_email: None,
                account_name: None,
                signed_in_at: None,
                sign_in_expires_at: None,
            },
            notes: String::new(),
            created_at: Utc::now(),
            last_verified_at: None,
        });
        assert_eq!(free_account_name(&config, None).expect("free"), "Google Drive 2");
        assert!(free_account_name(&config, Some("google drive")).is_err());
    }

    #[test]
    fn sizes_read_the_way_googles_storage_page_shows_them() {
        assert_eq!(human_bytes(512), "512 bytes");
        assert_eq!(human_bytes(15_000_000_000), "15.0 GB");
        assert_eq!(human_bytes(1_800_000_000), "1.8 GB");
    }
}
