//! What can go wrong between superbackup and Google, said so a person can act.
//!
//! Google's own errors are written for the developer of the OAuth client. Here
//! the developer and the user are the same person, ten minutes into a cloud
//! console they have never seen before, so every variant below answers two
//! questions the raw error does not: *what do I do*, and *which page do I do
//! it on*. The second is [`GoogleError::fix_step`], and it is what lets the
//! setup wizard walk somebody back to the step that went wrong instead of
//! showing them `redirect_uri_mismatch`.
//!
//! # What superbackup can and cannot see
//!
//! Some of Google's refusals are shown **only in the browser**. A client of
//! the wrong type, a client ID that does not exist, an account that is not on
//! a Testing app's list of test users: for all of these Google renders an
//! error page and never redirects back, so the loopback listener hears
//! nothing and the sign-in simply times out. No variant here can be produced
//! for them. [`BrowserError`] is the other half of the answer: the three
//! sentences a person may be looking at, each mapped to the step that fixes
//! it, for the interface to offer as "is this what Google is showing you?".

use serde::{Deserialize, Serialize};

/// The pages of the setup, in the order a person does them.
///
/// Defined here rather than in the interface because the *routing* is core's
/// knowledge: which of Google's refusals is fixed on which console page. The
/// GUI and the CLI both render the steps; neither should have to decide that
/// an `accessNotConfigured` belongs on the Drive API page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SetupStep {
    /// Create a Google Cloud project.
    Project,
    /// Enable the Google Drive API in it.
    DriveApi,
    /// Describe the app on the consent screen.
    Consent,
    /// Publish the app, so the sign-in does not expire after seven days.
    Publish,
    /// Create the OAuth client, of type "Desktop app".
    Client,
    /// Paste the client ID and secret into superbackup.
    Paste,
    /// Sign in with Google and approve.
    SignIn,
    /// The folder, and what was set up.
    Done,
}

impl SetupStep {
    pub const ALL: [SetupStep; 8] = [
        SetupStep::Project,
        SetupStep::DriveApi,
        SetupStep::Consent,
        SetupStep::Publish,
        SetupStep::Client,
        SetupStep::Paste,
        SetupStep::SignIn,
        SetupStep::Done,
    ];

    /// 1-based, as it is shown: "Step 4 of 8".
    pub fn number(self) -> usize {
        SetupStep::ALL.iter().position(|s| *s == self).map_or(1, |i| i + 1)
    }
}

/// A failure talking to Google, or being talked to by it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoogleError {
    /// The person pressed Cancel on Google's consent page.
    AccessDenied,
    /// Google refused the sign-in for a reason of its own: an organisation's
    /// policy, an app restricted to one organisation.
    Blocked { reason: String },
    /// The client secret is wrong, or the client does not exist any more.
    InvalidClient { description: String },
    /// The client is not of type "Desktop app", so Google will not send the
    /// browser back to this computer.
    WrongClientType,
    /// A "Personal" client, used by an account other than the one that made it.
    WrongAccount,
    /// The one-time code was refused when it was exchanged.
    CodeRejected { description: String },
    /// Google answered the exchange without a refresh token.
    NoRefreshToken,
    /// The person signed in but did not grant the Drive permission.
    ScopeNotGranted,
    /// The stored sign-in no longer works: expired, or revoked.
    SignInExpired { description: String },
    /// The Drive API is switched off in the client's project.
    DriveApiDisabled { project: Option<String> },
    /// The Drive is full.
    QuotaExceeded,
    /// Google is rate-limiting this client or this user.
    RateLimited,
    /// The folder is not there, or this client cannot see it.
    NotFound,
    /// Drive said no for a reason that fits none of the above.
    Forbidden { message: String },
    /// DNS, TCP, TLS, a timeout: Google was not reached at all.
    Unreachable { detail: String },
    /// Nobody finished signing in before the listener gave up.
    TimedOut,
    /// The sign-in was cancelled from superbackup's side.
    Cancelled,
    /// The loopback listener could not be opened.
    Listener { detail: String },
    /// Google said something this code does not understand.
    Unexpected { status: Option<u16>, detail: String },
}

impl GoogleError {
    /// A stable identifier for the IPC surface and `--json` output. Branch on
    /// this, never on [`GoogleError::message`].
    pub fn code(&self) -> &'static str {
        match self {
            GoogleError::AccessDenied => "access_denied",
            GoogleError::Blocked { .. } => "blocked",
            GoogleError::InvalidClient { .. } => "invalid_client",
            GoogleError::WrongClientType => "wrong_client_type",
            GoogleError::WrongAccount => "wrong_account",
            GoogleError::CodeRejected { .. } => "code_rejected",
            GoogleError::NoRefreshToken => "no_refresh_token",
            GoogleError::ScopeNotGranted => "scope_not_granted",
            GoogleError::SignInExpired { .. } => "sign_in_expired",
            GoogleError::DriveApiDisabled { .. } => "drive_api_disabled",
            GoogleError::QuotaExceeded => "quota_exceeded",
            GoogleError::RateLimited => "rate_limited",
            GoogleError::NotFound => "not_found",
            GoogleError::Forbidden { .. } => "forbidden",
            GoogleError::Unreachable { .. } => "unreachable",
            GoogleError::TimedOut => "timed_out",
            GoogleError::Cancelled => "cancelled",
            GoogleError::Listener { .. } => "listener",
            GoogleError::Unexpected { .. } => "unexpected",
        }
    }

    /// One or two complete sentences: what happened, in the user's terms.
    pub fn message(&self) -> String {
        match self {
            GoogleError::AccessDenied => {
                "The sign-in was cancelled on Google's page, so nothing was connected.".into()
            }
            GoogleError::Blocked { reason } => format!(
                "Google refused the sign-in ({reason}). This usually means the account belongs \
                 to an organisation that restricts which apps may be used."
            ),
            GoogleError::InvalidClient { description } => format!(
                "Google did not accept the client ID and client secret together.{}",
                said(description)
            ),
            GoogleError::WrongClientType => {
                "Google would not send the browser back to this computer, because the client is \
                 not of type \"Desktop app\"."
                    .into()
            }
            GoogleError::WrongAccount => {
                "This client was made with Google's personal setup, and only the Google account \
                 that created it may sign in with it. A different account was used."
                    .into()
            }
            GoogleError::CodeRejected { description } => format!(
                "Google refused to complete the sign-in after it was approved.{}",
                said(description)
            ),
            GoogleError::NoRefreshToken => {
                "Google signed you in but did not hand over the long-lived sign-in that \
                 unattended backups need."
                    .into()
            }
            GoogleError::ScopeNotGranted => {
                "The sign-in worked, but access to Drive files was not granted, so superbackup \
                 could not store anything."
                    .into()
            }
            GoogleError::SignInExpired { description } => format!(
                "Google no longer accepts superbackup's sign-in for this account.{}",
                said(description)
            ),
            GoogleError::DriveApiDisabled { .. } => {
                "The Google Drive API is not switched on in the Google Cloud project this client \
                 belongs to, so Google refuses every Drive request."
                    .into()
            }
            GoogleError::QuotaExceeded => "This Google Drive is full.".into(),
            GoogleError::RateLimited => {
                "Google is limiting how fast this account may be used right now.".into()
            }
            GoogleError::NotFound => {
                "The backup folder is not in this Google Drive any more, or it was not created \
                 by this Google client and so cannot be seen with it."
                    .into()
            }
            GoogleError::Forbidden { message } => {
                format!("Google Drive refused the request.{}", said(message))
            }
            GoogleError::Unreachable { detail } => {
                format!("Google could not be reached ({detail}).")
            }
            GoogleError::TimedOut => {
                "Nobody finished signing in within five minutes, so superbackup stopped waiting."
                    .into()
            }
            GoogleError::Cancelled => "The sign-in was cancelled.".into(),
            GoogleError::Listener { detail } => format!(
                "superbackup could not open a local port for Google to answer on ({detail})."
            ),
            GoogleError::Unexpected { status, detail } => match status {
                Some(status) => format!("Google answered with HTTP {status} ({detail})."),
                None => format!("Something went wrong talking to Google ({detail})."),
            },
        }
    }

    /// What to do about it.
    pub fn hint(&self) -> Option<String> {
        let hint = match self {
            GoogleError::AccessDenied => {
                "Press \"Sign in with Google\" again and approve the request when Google asks."
            }
            GoogleError::Blocked { .. } => {
                "Use a personal Google account, or ask the organisation's administrator to allow \
                 the app."
            }
            GoogleError::InvalidClient { .. } => {
                "Check that the client secret was copied whole and belongs to this client ID. \
                 Google shows a secret only when it is created: if it is lost, open the client \
                 in the Google Cloud console, add a new secret and paste that one."
            }
            GoogleError::WrongClientType => {
                "Create a new client in the Google Cloud console and choose \"Desktop app\" as \
                 its application type. A \"Web application\" client cannot be used."
            }
            GoogleError::WrongAccount => {
                "Sign in with the Google account that created the client, or set up a client \
                 with the classic steps, which any account of yours can use."
            }
            GoogleError::CodeRejected { .. } => {
                "Press \"Sign in with Google\" again. The code Google hands back works once and \
                 only for a few minutes."
            }
            GoogleError::NoRefreshToken => {
                "Remove superbackup's access at myaccount.google.com/linkedapps, then sign in \
                 again so Google asks for approval afresh."
            }
            GoogleError::ScopeNotGranted => {
                "Sign in again and leave the Drive permission ticked on Google's page."
            }
            GoogleError::SignInExpired { .. } => {
                "Open the Google account under Storage providers and choose \"Sign in again\". \
                 If this happens every seven days, the app is still in \"Testing\" in the Google \
                 Cloud console: publish it, then sign in once more."
            }
            GoogleError::DriveApiDisabled { .. } => {
                "Open the Google Drive API page for the project, press Enable, wait a minute for \
                 Google to apply it, and try again."
            }
            GoogleError::QuotaExceeded => {
                "Free some space in Google Drive or buy more storage, or let retention remove \
                 older snapshots."
            }
            GoogleError::RateLimited => "Wait a few minutes. superbackup will try again by itself.",
            GoogleError::NotFound => {
                "If the folder was deleted, restore it from Drive's bin or create a new \
                 destination. If the Google client was replaced, sign in with the original one."
            }
            GoogleError::Unreachable { .. } => "Check the network connection and try again.",
            GoogleError::TimedOut => {
                "Press \"Sign in with Google\" again. If the browser showed an error page from \
                 Google instead of a sign-in, the setup guide says which step fixes it."
            }
            GoogleError::Listener { .. } => {
                "Something on this computer is stopping programs from listening on 127.0.0.1. \
                 Try again, and check any security software if it keeps happening."
            }
            GoogleError::Forbidden { .. }
            | GoogleError::Cancelled
            | GoogleError::Unexpected { .. } => return None,
        };
        Some(hint.to_string())
    }

    /// The setup page that fixes this, when one does.
    ///
    /// `None` is the honest answer for most of these — a network fault is not
    /// fixed in a cloud console — and for those the wizard stays where it is
    /// and shows the message.
    pub fn fix_step(&self) -> Option<SetupStep> {
        match self {
            GoogleError::DriveApiDisabled { .. } => Some(SetupStep::DriveApi),
            GoogleError::WrongClientType => Some(SetupStep::Client),
            GoogleError::InvalidClient { .. } => Some(SetupStep::Paste),
            GoogleError::WrongAccount => Some(SetupStep::SignIn),
            _ => None,
        }
    }

    /// A page to open that addresses this, when there is exactly one.
    pub fn help_url(&self) -> Option<String> {
        match self {
            GoogleError::DriveApiDisabled { project } => Some(drive_api_page(project.as_deref())),
            GoogleError::NoRefreshToken => Some(LINKED_APPS_URL.to_string()),
            _ => None,
        }
    }

    /// Could trying again unchanged plausibly work?
    pub fn is_transient(&self) -> bool {
        matches!(self, GoogleError::Unreachable { .. } | GoogleError::RateLimited)
    }
}

/// Google's own words, quoted after ours, as a sentence of their own.
///
/// Quoted because they are somebody else's and are often a bare phrase
/// ("Bad Request"); closed with a full stop because the hint follows.
fn said(description: &str) -> String {
    let description = description.trim().trim_end_matches('.');
    if description.is_empty() {
        String::new()
    } else {
        format!(" Google said: \"{description}\".")
    }
}

impl std::fmt::Display for GoogleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for GoogleError {}

impl From<GoogleError> for crate::Error {
    /// Onto the crate-wide type, as a finished sentence with its remedy.
    ///
    /// `Validation` rather than a new variant: every one of these is something
    /// the person fixes by changing what they entered or pressing a button,
    /// which is what that code already means to every client.
    fn from(e: GoogleError) -> crate::Error {
        let message = match e.hint() {
            Some(hint) => format!("{} {hint}", e.message()),
            None => e.message(),
        };
        crate::Error::Validation(message)
    }
}

/// Where a Google account lists the apps that have access, and removes one.
pub const LINKED_APPS_URL: &str = "https://myaccount.google.com/linkedapps";

/// The console page that switches the Drive API on.
///
/// With a project number, the page Google's own "API not enabled" error links
/// to, which opens on the right project. Without one, the API's page in the
/// library, where the project is whichever the console last had selected —
/// which is why the instructions say to check the project picker first.
///
/// The number is only ever digits taken from Google's reply. It is validated
/// here rather than trusted, because it ends up in a URL that is opened in the
/// user's browser.
pub fn drive_api_page(project: Option<&str>) -> String {
    match project.filter(|p| !p.is_empty() && p.len() <= 20 && p.bytes().all(|b| b.is_ascii_digit()))
    {
        Some(number) => format!(
            "https://console.developers.google.com/apis/api/drive.googleapis.com/overview?project={number}"
        ),
        None => "https://console.cloud.google.com/apis/library/drive.googleapis.com".to_string(),
    }
}

/// An error page Google shows in the browser and never tells superbackup about.
///
/// See the module documentation. The phrases are the ones on Google's pages;
/// they are matched by a *person*, who is asked which of them they can see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrowserError {
    /// The words to look for on Google's page.
    pub phrase: &'static str,
    /// What it means, in a few words.
    pub meaning: &'static str,
    pub fix_step: SetupStep,
}

/// The browser-only refusals worth naming, most common first.
pub const BROWSER_ERRORS: [BrowserError; 4] = [
    BrowserError {
        phrase: "redirect_uri_mismatch",
        meaning: "the client is not a Desktop app",
        fix_step: SetupStep::Client,
    },
    BrowserError {
        phrase: "has not completed the Google verification process",
        meaning: "the app is still in Testing",
        fix_step: SetupStep::Publish,
    },
    BrowserError {
        phrase: "The OAuth client was not found",
        meaning: "the client ID has a typo, or the client was deleted",
        fix_step: SetupStep::Paste,
    },
    BrowserError {
        phrase: "client_user_mismatch",
        meaning: "a personal client, opened with a different Google account",
        fix_step: SetupStep::SignIn,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    fn every_error() -> Vec<GoogleError> {
        vec![
            GoogleError::AccessDenied,
            GoogleError::Blocked { reason: "org_internal".into() },
            GoogleError::InvalidClient { description: "Unauthorized".into() },
            GoogleError::WrongClientType,
            GoogleError::WrongAccount,
            GoogleError::CodeRejected { description: "Bad Request".into() },
            GoogleError::NoRefreshToken,
            GoogleError::ScopeNotGranted,
            GoogleError::SignInExpired { description: "Token has been expired or revoked.".into() },
            GoogleError::DriveApiDisabled { project: Some("123456789012".into()) },
            GoogleError::QuotaExceeded,
            GoogleError::RateLimited,
            GoogleError::NotFound,
            GoogleError::Forbidden { message: "no".into() },
            GoogleError::Unreachable { detail: "dns".into() },
            GoogleError::TimedOut,
            GoogleError::Cancelled,
            GoogleError::Listener { detail: "in use".into() },
            GoogleError::Unexpected { status: Some(500), detail: "boom".into() },
        ]
    }

    #[test]
    fn every_error_is_a_sentence_and_none_of_them_shows_googles_jargon_alone() {
        for error in every_error() {
            let message = error.message();
            assert!(message.ends_with('.') || message.ends_with(')'), "{error:?}: {message}");
            assert!(message.len() > 20, "{error:?} says too little: {message}");
            assert!(!error.code().is_empty());
        }
    }

    /// Every message crosses the IPC boundary, which scrubs anything that
    /// looks like `secret: value`. A sentence that happened to be phrased that
    /// way would reach the user with its second half replaced by `[redacted]`.
    #[test]
    fn no_message_or_hint_is_mangled_by_the_redaction_it_passes_through() {
        for error in every_error() {
            for text in [Some(error.message()), error.hint()].into_iter().flatten() {
                assert_eq!(crate::redact::scrub(&text), text, "{error:?}");
            }
            let crossed: crate::Error = error.clone().into();
            let text = crossed.to_string();
            assert_eq!(crate::redact::scrub(&text), text, "{error:?}");
        }
    }

    #[test]
    fn error_codes_are_distinct_so_a_client_can_branch_on_them() {
        let mut seen = std::collections::BTreeSet::new();
        for error in every_error() {
            assert!(seen.insert(error.code()), "{} is used twice", error.code());
        }
    }

    #[test]
    fn the_refusals_a_console_page_fixes_name_that_page() {
        assert_eq!(
            GoogleError::DriveApiDisabled { project: None }.fix_step(),
            Some(SetupStep::DriveApi)
        );
        assert_eq!(GoogleError::WrongClientType.fix_step(), Some(SetupStep::Client));
        assert_eq!(
            GoogleError::InvalidClient { description: String::new() }.fix_step(),
            Some(SetupStep::Paste)
        );
        // A network fault is not fixed in a cloud console.
        assert_eq!(GoogleError::Unreachable { detail: "x".into() }.fix_step(), None);
        assert_eq!(GoogleError::AccessDenied.fix_step(), None);
    }

    #[test]
    fn the_wrong_client_type_says_desktop_app_in_so_many_words() {
        let error = GoogleError::WrongClientType;
        assert!(error.message().contains("Desktop app"));
        assert!(error.hint().unwrap_or_default().contains("Desktop app"));
    }

    #[test]
    fn a_disabled_drive_api_says_exactly_that_and_links_to_the_page_that_enables_it() {
        let error = GoogleError::DriveApiDisabled { project: Some("482913057746".into()) };
        assert!(error.message().contains("Google Drive API is not switched on"));
        let url = error.help_url().expect("a page to open");
        assert!(url.contains("drive.googleapis.com"), "{url}");
        assert!(url.ends_with("project=482913057746"), "{url}");
    }

    #[test]
    fn a_project_number_that_is_not_a_number_never_reaches_a_url() {
        for hostile in ["1&next=https://evil.example", "abc", "", "12 34", "1234567890123456789012"]
        {
            let url = drive_api_page(Some(hostile));
            assert_eq!(
                url, "https://console.cloud.google.com/apis/library/drive.googleapis.com",
                "{hostile:?} got into {url}"
            );
        }
    }

    #[test]
    fn steps_are_numbered_from_one_in_the_order_they_are_done() {
        assert_eq!(SetupStep::Project.number(), 1);
        assert_eq!(SetupStep::Publish.number(), 4);
        assert_eq!(SetupStep::Done.number(), 8);
        let mut sorted = SetupStep::ALL;
        sorted.sort();
        assert_eq!(sorted, SetupStep::ALL, "the derive order must be the order of the steps");
    }

    #[test]
    fn every_browser_only_error_leads_to_a_step() {
        for error in BROWSER_ERRORS {
            assert!(!error.phrase.is_empty() && !error.meaning.is_empty());
            assert!(SetupStep::ALL.contains(&error.fix_step));
        }
    }

    #[test]
    fn a_google_error_crosses_into_the_crate_error_with_its_remedy_attached() {
        let error: crate::Error = GoogleError::WrongClientType.into();
        let text = error.to_string();
        assert!(text.contains("Desktop app") && text.contains("Create a new client"), "{text}");
        assert_eq!(error.code(), crate::ErrorCode::Validation);
    }
}
