//! Google Drive through the Drive API, signed in as the user.
//!
//! This is the second of two ways superbackup can put a repository in Google
//! Drive. The first is a folder: [`crate::platform::gdrive`] finds a Google
//! Drive for Desktop mount and the repository is an ordinary local one that
//! Google's own app uploads. This module is the other one — no app, no mount,
//! the Drive API directly — and exists because the first needs Google's app
//! installed, running and signed in, and because a backup written into a sync
//! folder is finished when the *sync client* says so, which nothing here can
//! see.
//!
//! # Whose client
//!
//! Google lets a program into a Drive only through an OAuth client that
//! belongs to a Google Cloud project. superbackup does not ship one. A shared
//! client would put every user's backups behind a quota, a consent screen and
//! a verification status that one maintainer controls and Google can withdraw;
//! a client the user creates is theirs, costs nothing, and cannot be taken
//! away by anybody else's mistake. The price is ten minutes in a cloud
//! console, which is why the interface walks through it a page at a time
//! ([`SetupStep`]) rather than linking to documentation.
//!
//! # How kopia gets in
//!
//! kopia's `gdrive` backend takes `--credentials-file`, and that flag accepts
//! a **service account** key and nothing else (it goes through
//! `google.JWTConfigFromJSON`). A service account is its own identity with its
//! own, empty, quota: files it writes are not in the user's Drive and do not
//! use the storage the user pays for. That is not what anybody means by
//! "back up to my Google Drive".
//!
//! With no credentials file, kopia falls through to
//! `google.DefaultTokenSource` — Application Default Credentials — and ADC
//! reads the file named by `GOOGLE_APPLICATION_CREDENTIALS`, which may be of
//! type `authorized_user`: a client ID, a client secret and a refresh token.
//! That is a *user's* identity, and it is the route taken here. See [`adc`].
//!
//! Verified against kopia 0.23.1 by pointing it at an `authorized_user` file
//! of obviously fake values: the failure comes back from Google's token
//! endpoint as `oauth2: "invalid_client" "The OAuth client was not found."`,
//! where the same command with the variable unset fails with `could not find
//! default credentials`. The first error is the proof that the file was read
//! and used.
//!
//! `--embed-credentials` is never passed. It copies credential JSON into
//! kopia's own config file, which is a second resting place for a secret that
//! the vault is supposed to be the only home of.
//!
//! # What superbackup can see
//!
//! The scope is [`SCOPE_DRIVE_FILE`], because that is the scope kopia asks
//! for and a token can never do more than its client was granted. Under it a
//! client sees the files and folders **it created**, and nothing else in the
//! Drive. Two consequences shape everything below:
//!
//! * The repository folder cannot be *picked*. It has to be created by
//!   superbackup, with the user's client ([`drive::ensure_folder_path`]).
//! * A folder made with one client is invisible to another. Replacing the
//!   OAuth client orphans the repository from superbackup's point of view,
//!   which is why "sign in again" reuses the stored client rather than asking
//!   for a new one.
//!
//! # Honesty about upstream
//!
//! kopia labels this backend "[Not maintained]" and prints a warning on every
//! use. It works, and the interface says what upstream says about it rather
//! than leaving the user to find out from a log.
//!
//! # Network
//!
//! Three hosts, and no others: `accounts.google.com` (which only the user's
//! browser visits — the URL is built here and opened there),
//! `oauth2.googleapis.com` and `www.googleapis.com`. The HTTP client refuses
//! anything else, including by redirect; see [`GoogleClient`].

pub mod adc;
pub mod drive;
pub mod error;
pub mod oauth;

pub use adc::{sweep_stale_credentials, AdcFile, GoogleCredentials};
pub use drive::{DriveAccount, DriveFolder, EnsuredFolder};
pub use error::{GoogleError, SetupStep};
pub use oauth::{
    check_client_id, check_client_secret, ClientIdProblem, ImportedClient, PendingSignIn, SignedIn,
};

use std::time::Duration;

/// The one permission asked for: files and folders this client created.
///
/// Fixed by kopia rather than chosen here — `repo/blob/gdrive` requests
/// exactly this scope — and it happens to be the narrowest useful one. Google
/// classifies it as non-sensitive, so a client that asks for nothing else
/// needs no review.
pub const SCOPE_DRIVE_FILE: &str = "https://www.googleapis.com/auth/drive.file";

/// Where the user's browser is sent to approve the sign-in.
pub const AUTH_ENDPOINT: &str = "https://accounts.google.com/o/oauth2/v2/auth";
/// Where an authorization code or a refresh token is exchanged.
pub const TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";
/// The Drive API, version 3.
pub const DRIVE_API_BASE: &str = "https://www.googleapis.com/drive/v3";

/// Every host this module may contact. `accounts.google.com` is listed for
/// completeness of the record in `docs/compliance/PRIVACY.md`: the process
/// itself never connects to it, only builds a URL for the browser.
pub const ALLOWED_HOSTS: &[&str] =
    &["accounts.google.com", "oauth2.googleapis.com", "www.googleapis.com"];

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// One request, start to finish. These are small JSON calls; one that has not
/// answered in half a minute is not going to.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// More than any reply this module reads could legitimately be.
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

/// The three addresses, kept together so a test can move all of them at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    auth: String,
    token: String,
    drive: String,
    allowed_hosts: Vec<String>,
}

impl Endpoints {
    /// Google's own. The only value production code ever constructs.
    pub fn google() -> Endpoints {
        Endpoints {
            auth: AUTH_ENDPOINT.to_string(),
            token: TOKEN_ENDPOINT.to_string(),
            drive: DRIVE_API_BASE.to_string(),
            allowed_hosts: ALLOWED_HOSTS.iter().map(|h| h.to_string()).collect(),
        }
    }

    /// Endpoints under one base address, for the test suite.
    ///
    /// Exists for the same reason [`crate::kopia::KopiaInstaller::with_endpoint`]
    /// does: the tests serve a pretend Google from `127.0.0.1`, and no test
    /// may ever contact the real one. Using it anywhere else moves the trust
    /// anchor away from Google, which is why [`GoogleClient::new`] does not
    /// take one.
    pub fn with_base(base: &str) -> Endpoints {
        let base = base.trim_end_matches('/');
        let host = url_host(base).unwrap_or_default();
        Endpoints {
            auth: format!("{base}/o/oauth2/v2/auth"),
            token: format!("{base}/token"),
            drive: format!("{base}/drive/v3"),
            allowed_hosts: vec![host],
        }
    }

    pub fn auth(&self) -> &str {
        &self.auth
    }
    pub fn token(&self) -> &str {
        &self.token
    }
    pub fn drive(&self) -> &str {
        &self.drive
    }
    fn allows(&self, url: &str) -> bool {
        match url_host(url) {
            Some(host) => self.allowed_hosts.iter().any(|a| a.eq_ignore_ascii_case(&host)),
            None => false,
        }
    }
}

/// An HTTP client that will only ever talk to Google's three hosts.
///
/// Built the way [`crate::kopia::install::release_client`] is, for the same
/// reason: the redirect policy *is* the boundary. A redirect that leaves the
/// allowed hosts is stopped by the policy, so no request — and no
/// `Authorization` header — is ever sent to a host that is not on the list.
#[derive(Debug, Clone)]
pub struct GoogleClient {
    http: reqwest::Client,
    endpoints: Endpoints,
}

impl GoogleClient {
    /// The production client: Google's endpoints, Google's hosts only.
    pub fn new() -> Result<GoogleClient, GoogleError> {
        GoogleClient::with_endpoints(Endpoints::google())
    }

    /// A client for other endpoints. Tests only; see [`Endpoints::with_base`].
    pub fn with_endpoints(endpoints: Endpoints) -> Result<GoogleClient, GoogleError> {
        let allowed = endpoints.allowed_hosts.clone();
        // Google's endpoints are HTTPS, and then nothing else is acceptable,
        // a redirect included. Only the test suite's loopback stand-in is
        // plain HTTP, which is the one case this is false for.
        let https_only =
            endpoints.token.starts_with("https://") && endpoints.drive.starts_with("https://");
        let http = reqwest::Client::builder()
            .user_agent(format!("superbackup/{}", crate::VERSION))
            .https_only(https_only)
            .connect_timeout(CONNECT_TIMEOUT)
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::custom(move |attempt| {
                match attempt.url().host_str() {
                    Some(h) if allowed.iter().any(|a| a.eq_ignore_ascii_case(h)) => {
                        if attempt.previous().len() > 4 {
                            attempt.error("too many redirects")
                        } else {
                            attempt.follow()
                        }
                    }
                    _ => attempt.stop(),
                }
            }))
            .build()
            .map_err(|e| GoogleError::Unreachable { detail: e.to_string() })?;
        Ok(GoogleClient { http, endpoints })
    }

    pub fn endpoints(&self) -> &Endpoints {
        &self.endpoints
    }

    /// Send one request and read the whole reply, bounded.
    ///
    /// Returns the status and the body whatever the status was: turning a
    /// non-2xx into the right [`GoogleError`] needs to know which call it was,
    /// so that is the caller's job.
    pub(crate) async fn send(
        &self,
        request: reqwest::RequestBuilder,
        url: &str,
    ) -> Result<(u16, Vec<u8>), GoogleError> {
        if !self.endpoints.allows(url) {
            // Unreachable with the constants above; reachable the day somebody
            // builds a URL from something Google sent back.
            return Err(GoogleError::Unexpected {
                status: None,
                detail: "refused to contact a host that is not one of Google's".into(),
            });
        }
        let response = request.send().await.map_err(transport_error)?;
        let status = response.status().as_u16();
        let body = response.bytes().await.map_err(transport_error)?;
        if body.len() > MAX_RESPONSE_BYTES {
            return Err(GoogleError::Unexpected {
                status: Some(status),
                detail: "the reply was far larger than any reply this asks for".into(),
            });
        }
        Ok((status, body.to_vec()))
    }

    pub(crate) fn http(&self) -> &reqwest::Client {
        &self.http
    }
}

fn transport_error(e: reqwest::Error) -> GoogleError {
    if e.is_timeout() {
        return GoogleError::Unreachable { detail: "Google did not answer in time".into() };
    }
    // `without_url`: the URL of a Drive call carries a folder id, and nothing
    // in an error message needs it.
    GoogleError::Unreachable { detail: e.without_url().to_string() }
}

/// Host of a URL, without pulling in a URL parser for one field.
pub(crate) fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let authority = authority.rsplit('@').next()?;
    let host = if let Some(stripped) = authority.strip_prefix('[') {
        stripped.split(']').next()?
    } else {
        authority.split(':').next()?
    };
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    (!host.is_empty()).then_some(host)
}

/// Percent-encode one query or form value (RFC 3986 unreserved set kept).
pub(crate) fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            other => {
                out.push('%');
                out.push_str(&format!("{other:02X}"));
            }
        }
    }
    out
}

/// `a=1&b=2`, every value percent-encoded. Query strings and form bodies both.
pub(crate) fn encode_pairs(pairs: &[(&str, &str)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Undo [`percent_encode`], and the `+` a form uses for a space.
///
/// Lossy on purpose: a callback with bytes that are not UTF-8 is not one of
/// Google's, and a replacement character makes it fail the `state` comparison
/// rather than panic.
pub(crate) fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            // Read as bytes, never as a `str` slice: the two bytes after a `%`
            // can be the middle of a multi-byte character, and slicing there
            // panics.
            b'%' if i + 2 < bytes.len() => match (hex_value(bytes[i + 1]), hex_value(bytes[i + 2]))
            {
                (Some(high), Some(low)) => {
                    out.push(high * 16 + low);
                    i += 3;
                }
                _ => {
                    out.push(b'%');
                    i += 1;
                }
            },
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_production_endpoints_are_googles_and_nobody_elses() {
        let e = Endpoints::google();
        assert_eq!(e.auth(), "https://accounts.google.com/o/oauth2/v2/auth");
        assert_eq!(e.token(), "https://oauth2.googleapis.com/token");
        assert_eq!(e.drive(), "https://www.googleapis.com/drive/v3");
        assert!(e.allows("https://www.googleapis.com/drive/v3/about"));
        assert!(e.allows("https://oauth2.googleapis.com/token"));
        assert!(!e.allows("https://www.googleapis.com.evil.example/drive/v3/about"));
        assert!(!e.allows("https://evil.example/?next=https://www.googleapis.com"));
        assert!(!e.allows("https://user@evil.example/www.googleapis.com"));
        assert!(!e.allows("not a url"));
    }

    #[test]
    fn test_endpoints_do_not_inherit_googles_hosts() {
        let e = Endpoints::with_base("http://127.0.0.1:4010/");
        assert_eq!(e.token(), "http://127.0.0.1:4010/token");
        assert!(e.allows("http://127.0.0.1:4010/drive/v3/files"));
        assert!(!e.allows("https://www.googleapis.com/drive/v3/files"));
    }

    #[test]
    fn values_survive_an_encode_and_decode_round_trip() {
        for value in ["plain", "a b", "4/0Ab_c-d~e.f", "ü/ñ?&=#%", "name = 'Superbackup'", ""] {
            assert_eq!(percent_decode(&percent_encode(value)), value, "{value:?}");
        }
        assert_eq!(percent_encode("a b&c=d/e"), "a%20b%26c%3Dd%2Fe");
        assert_eq!(percent_decode("a+b%20c"), "a b c");
    }

    #[test]
    fn a_truncated_escape_is_kept_rather_than_read_past_the_end() {
        assert_eq!(percent_decode("abc%"), "abc%");
        assert_eq!(percent_decode("abc%4"), "abc%4");
        assert_eq!(percent_decode("abc%zz"), "abc%zz");
        assert_eq!(percent_decode("%41"), "A");
        // The bytes after the `%` are the middle of a two-byte character.
        assert_eq!(percent_decode("%üx"), "%üx");
    }

    #[test]
    fn the_host_of_a_url_is_found_without_being_fooled_by_userinfo_or_ports() {
        assert_eq!(url_host("https://www.googleapis.com/x").as_deref(), Some("www.googleapis.com"));
        assert_eq!(url_host("http://127.0.0.1:8080/x").as_deref(), Some("127.0.0.1"));
        assert_eq!(url_host("http://[::1]:8080/x").as_deref(), Some("::1"));
        assert_eq!(url_host("https://a@b.example/").as_deref(), Some("b.example"));
        assert_eq!(url_host("nothing"), None);
    }
}
