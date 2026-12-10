//! Talking to a Docker-compatible engine.
//!
//! # Why not a ready-made client
//!
//! Two reasons, both about backups in particular.
//!
//! A backup needs the engine's description of a container **verbatim** —
//! every field, including the ones added after this was written. A client
//! with a typed model of the API gives back the fields its model has, and a
//! restore made from that is missing whatever the model was missing.
//!
//! And "Docker-compatible" covers engines that are not Docker. The one this
//! was developed against implements the API itself: it leaves out fields
//! Docker always sends, sends `null` where Docker's schema says array, and
//! adds dozens of its own. A strict model is one absent field away from being
//! unable to list containers at all.
//!
//! So documents are kept as JSON and read leniently ([`types`]), and the
//! transport is the small part: HTTP/1.1 over a named pipe or a Unix socket,
//! one connection per request, on the `hyper` that is already in the binary.
//!
//! # What can be reached
//!
//! This machine's engine, through its pipe or socket. See
//! [`endpoint::Endpoint::parse`] for what is refused and why.

pub mod client;
pub mod compose;
pub mod endpoint;
pub mod stream;
mod transport;
pub mod types;

pub use client::{
    helper_body, valid_volume_name, Client, HelperSpec, LogOptions, Outcome, HELPER_IMAGE,
    HELPER_MOUNT, LABEL_ROLE, LABEL_RUN, ROLE_HELPER,
};
pub use endpoint::{
    discover, Candidate, Discovery, Endpoint, EndpointError, EngineProduct, Source, TargetOs,
};
pub use types::{database_kind, DatabaseKind};

use std::time::Duration;

/// The oldest Engine API this client will talk to: Docker 19.03, from 2019.
///
/// Nothing called here is newer than 1.30. The floor is 1.40 because nothing
/// older has been anywhere near a test, and an engine that old on a machine
/// somebody is trying to back up is worth telling them about.
pub const MINIMUM_API: ApiVersion = ApiVersion { major: 1, minor: 40 };

/// The newest API version this client asks for.
///
/// Requests are pinned to the lower of this and what the engine advertises.
/// Never to more than the engine advertises, even if it would answer: the
/// engine this was developed against serves any version it is asked for,
/// including ones that do not exist yet.
pub const PREFERRED_API: ApiVersion = ApiVersion { major: 1, minor: 47 };

/// An Engine API version, `1.47`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ApiVersion {
    pub major: u32,
    pub minor: u32,
}

impl ApiVersion {
    pub fn parse(text: &str) -> Option<ApiVersion> {
        let (major, minor) = text.trim().split_once('.')?;
        Some(ApiVersion { major: major.parse().ok()?, minor: minor.parse().ok()? })
    }
}

impl std::fmt::Display for ApiVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}

/// Everything that can go wrong between here and the engine.
///
/// Each variant's message is written for the person looking at the screen,
/// and each is a different thing to *do*: start the engine, fix a permission,
/// update something, pick another name. The variants that carry the engine's
/// own words carry them unchanged — Docker's error messages are usually
/// better than a paraphrase of them.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// Nothing is listening. By far the most common failure, and not really
    /// an error: a scheduled run that finds the engine off should be skipped
    /// with this as the reason, not failed.
    #[error("The Docker engine at {endpoint} is not running. Start it and try again.")]
    NotRunning { endpoint: String, detail: String },

    #[error("Superbackup is not allowed to use the Docker engine at {endpoint}. {hint}")]
    PermissionDenied { endpoint: String, hint: String },

    /// An address this build cannot open at all.
    #[error("{reason}")]
    Unsupported { reason: String },

    #[error(
        "The Docker engine at {endpoint} speaks API version {found}, and superbackup needs \
         {minimum} or newer. Update the engine."
    )]
    ApiTooOld { endpoint: String, found: String, minimum: ApiVersion },

    /// 404. The engine's sentence names what is missing.
    #[error("{message}")]
    NotFound { message: String },

    /// 409: a name in use, a container in the wrong state.
    #[error("{message}")]
    Conflict { message: String },

    /// Any other refusal, with the engine's own explanation.
    #[error("The Docker engine refused ({status}): {message}")]
    Refused { status: u16, message: String },

    #[error("The Docker engine did not answer within {} while {what}.", waited(after))]
    Timeout { what: String, after: Duration },

    /// The engine answered with something that is not the Engine API.
    #[error("The Docker engine sent something unexpected while {what}: {detail}")]
    Protocol { what: String, detail: String },

    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },

    /// The engine accepted the request and then reported that it did not
    /// work — how a failed image load arrives.
    #[error("The Docker engine reported a failure while {what}: {message}")]
    Failed { what: String, message: String },

    /// Something asked of this client that it will not do, whatever the
    /// engine thinks — removing a container that is not one of ours.
    #[error("{0}")]
    Declined(String),
}

impl EngineError {
    /// True when the engine simply is not there.
    ///
    /// The difference between "skip this run" and "this run failed".
    pub fn is_not_running(&self) -> bool {
        matches!(self, EngineError::NotRunning { .. })
    }

    pub(crate) fn io(context: impl Into<String>, source: std::io::Error) -> Self {
        EngineError::Io { context: context.into(), source }
    }

    pub(crate) fn protocol(what: impl Into<String>, detail: impl Into<String>) -> Self {
        EngineError::Protocol { what: what.into(), detail: detail.into() }
    }
}

impl From<EngineError> for crate::error::Error {
    /// Into the application's error type, keeping the sentence.
    ///
    /// There is no container-specific [`crate::error::ErrorCode`] yet; adding
    /// one belongs with the IPC work, where it would mean something to a
    /// caller. Until then a refused request is a validation failure (the
    /// caller asked for something that cannot be done) and everything else is
    /// the platform not cooperating.
    fn from(e: EngineError) -> Self {
        match e {
            EngineError::Io { context, source } => crate::error::Error::Io { context, source },
            EngineError::NotFound { .. }
            | EngineError::Conflict { .. }
            | EngineError::Declined(_)
            | EngineError::Unsupported { .. } => crate::error::Error::Validation(e.to_string()),
            other => crate::error::Error::Platform(other.to_string()),
        }
    }
}

pub type EngineResult<T> = std::result::Result<T, EngineError>;

/// How long a timeout waited, the way a person would say it: `40s`,
/// `1m 30s`, `500ms`.
///
/// Written here rather than taken from `humantime`, which is what the branch
/// this arrived on used: that crate left the tree in 0.11.1, declared
/// unmaintained (RUSTSEC-2026-0542), and one sentence in one error is not a
/// reason to bring it back. Every limit in this module is a whole number of
/// seconds, so nothing finer than a second is reported above one.
fn waited(after: &Duration) -> String {
    let seconds = after.as_secs();
    if seconds == 0 {
        return format!("{}ms", after.as_millis());
    }
    match (seconds / 60, seconds % 60) {
        (0, s) => format!("{s}s"),
        (m, 0) => format!("{m}m"),
        (m, s) => format!("{m}m {s}s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_versions_parse_and_compare_numerically() {
        assert_eq!(ApiVersion::parse("1.47"), Some(ApiVersion { major: 1, minor: 47 }));
        assert_eq!(ApiVersion::parse(" 1.5 "), Some(ApiVersion { major: 1, minor: 5 }));
        assert_eq!(ApiVersion::parse("1"), None);
        assert_eq!(ApiVersion::parse("one.two"), None);
        // 1.5 is older than 1.40: these are numbers, not decimals.
        assert!(ApiVersion::parse("1.5") < ApiVersion::parse("1.40"));
        assert!(MINIMUM_API <= PREFERRED_API);
        assert_eq!(PREFERRED_API.to_string(), "1.47");
    }

    /// The sentence a person sees for the commonest failure says what to do.
    #[test]
    fn an_engine_that_is_off_reads_as_something_to_start() {
        let e = EngineError::NotRunning {
            endpoint: "npipe:////./pipe/docker_engine".into(),
            detail: "os error 2".into(),
        };
        assert!(e.is_not_running());
        let text = e.to_string();
        assert!(text.contains("not running") && text.contains("Start it"), "{text}");
        assert!(!text.contains("os error"), "the raw OS error is detail, not the message: {text}");
    }

    #[test]
    fn engine_errors_keep_their_sentence_as_application_errors() {
        let conflict: crate::error::Error = EngineError::Conflict {
            message: "The container name \"/web\" is already in use.".into(),
        }
        .into();
        assert_eq!(conflict.code(), crate::error::ErrorCode::Validation);
        assert!(conflict.to_string().contains("already in use"));

        let timeout: crate::error::Error =
            EngineError::Timeout { what: "stopping web".into(), after: Duration::from_secs(40) }
                .into();
        assert_eq!(timeout.code(), crate::error::ErrorCode::Platform);
        assert!(timeout.to_string().contains("40s"), "{timeout}");
    }

    #[test]
    fn a_timeout_is_said_in_minutes_and_seconds() {
        assert_eq!(waited(&Duration::from_millis(500)), "500ms");
        assert_eq!(waited(&Duration::from_secs(40)), "40s");
        assert_eq!(waited(&Duration::from_secs(120)), "2m");
        assert_eq!(waited(&Duration::from_secs(90)), "1m 30s");
    }
}
