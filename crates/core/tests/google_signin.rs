//! The Google sign-in, end to end, against a pretend Google.
//!
//! Nobody signs in to anything here. The "browser" is a TCP connection the
//! test opens, "Google" is `google_support::FakeGoogle` on a loopback port,
//! and every assertion is about what superbackup sent, what it accepted, and
//! what it refused.

mod google_support;

use std::time::Duration;

use base64::Engine;
use google_support::{
    about_response, api_disabled_response, browser_garbage, browser_get, token_response, url_param,
    Canned, FakeGoogle, Seen, FAKE_ACCESS_TOKEN, FAKE_CLIENT_ID, FAKE_CLIENT_SECRET, FAKE_EMAIL,
    FAKE_FOLDER_ID, FAKE_REFRESH_TOKEN,
};
use sha2::{Digest, Sha256};
use superbackup_core::google::{
    drive, oauth, Endpoints, GoogleClient, GoogleError, PendingSignIn, SetupStep,
};
use superbackup_core::secret::Secret;

fn client_for(google: &FakeGoogle) -> GoogleClient {
    GoogleClient::with_endpoints(Endpoints::with_base(&google.base())).expect("a client")
}

fn secret() -> Secret {
    Secret::from_str(FAKE_CLIENT_SECRET)
}

async fn begin(google: &FakeGoogle) -> PendingSignIn {
    PendingSignIn::begin(&Endpoints::with_base(&google.base()), FAKE_CLIENT_ID, None)
        .await
        .expect("a pending sign-in")
}

/// Approve in the "browser": hit the loopback listener the way Google's
/// redirect would.
fn approve(pending: &PendingSignIn) -> tokio::task::JoinHandle<google_support::BrowserSaw> {
    let (port, state) = (pending.port(), pending.state().to_string());
    tokio::spawn(async move {
        browser_get(port, &format!("/?state={state}&code=4%2F0AExampleCode&scope=x"))
            .await
            .expect("the callback is answered")
    })
}

/// Never resolves: a sign-in nobody cancels.
async fn never() {
    std::future::pending::<()>().await
}

#[tokio::test]
async fn a_sign_in_exchanges_the_code_and_comes_back_with_the_account() {
    let google = FakeGoogle::healthy().await;
    let pending = begin(&google).await;
    let auth_url = pending.auth_url().to_string();
    let challenge = url_param(&auth_url, "code_challenge").expect("a challenge");
    let redirect = url_param(&auth_url, "redirect_uri").expect("a redirect address");
    assert_eq!(redirect, format!("http://127.0.0.1:{}", pending.port()));
    assert_eq!(url_param(&auth_url, "state").as_deref(), Some(pending.state()));

    let browser = approve(&pending);
    let signed_in = pending
        .complete(&client_for(&google), &secret(), Duration::from_secs(20), never())
        .await
        .expect("a completed sign-in");

    assert_eq!(signed_in.refresh_token.expose_str(), Some(FAKE_REFRESH_TOKEN));
    assert_eq!(signed_in.account.email, FAKE_EMAIL);
    assert_eq!(signed_in.account.display_name.as_deref(), Some("Some One"));
    assert_eq!(signed_in.expires_in, None, "Google set no expiry on this one");

    // What went to the token endpoint.
    let exchanges = google.requests_to("/token");
    assert_eq!(exchanges.len(), 1, "one code, exchanged once");
    let exchange = &exchanges[0];
    assert_eq!(exchange.method, "POST");
    assert_eq!(exchange.form("grant_type").as_deref(), Some("authorization_code"));
    assert_eq!(exchange.form("code").as_deref(), Some("4/0AExampleCode"));
    assert_eq!(exchange.form("client_id").as_deref(), Some(FAKE_CLIENT_ID));
    assert_eq!(exchange.form("client_secret").as_deref(), Some(FAKE_CLIENT_SECRET));
    assert_eq!(exchange.form("redirect_uri").as_deref(), Some(redirect.as_str()));
    // The verifier that was sent is the one whose hash went through the browser.
    let verifier = exchange.form("code_verifier").expect("a verifier");
    let expected = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .encode(Sha256::digest(verifier.as_bytes()));
    assert_eq!(challenge, expected, "the challenge is not the S256 of the verifier that was sent");
    // And nothing secret was put in an address.
    assert!(!exchange.target.contains("GOCSPX"), "{}", exchange.target);

    // The account was read back with the access token, as a header.
    let about = google.requests_to("/about");
    assert_eq!(about.len(), 1);
    assert_eq!(about[0].bearer(), Some(FAKE_ACCESS_TOKEN));
    assert!(!about[0].target.contains("ya29"), "{}", about[0].target);

    // And the person in the browser was told it worked.
    let page = browser.await.expect("the browser task");
    assert_eq!(page.status, 200);
    assert!(page.body.contains("You can close this tab"), "{}", page.body);
    assert!(page.body.contains(FAKE_EMAIL));
    assert!(!page.body.contains("1//0g") && !page.body.contains("ya29"), "{}", page.body);
}

#[tokio::test]
async fn pressing_cancel_on_googles_page_ends_the_sign_in_with_that_said() {
    let google = FakeGoogle::healthy().await;
    let pending = begin(&google).await;
    let (port, state) = (pending.port(), pending.state().to_string());
    let browser = tokio::spawn(async move {
        browser_get(port, &format!("/?error=access_denied&state={state}")).await.expect("answered")
    });
    let outcome =
        pending.complete(&client_for(&google), &secret(), Duration::from_secs(20), never()).await;
    assert_eq!(outcome.err(), Some(GoogleError::AccessDenied));
    assert!(google.requests().is_empty(), "nothing was exchanged for a sign-in that was refused");
    let page = browser.await.expect("the browser task");
    assert!(page.body.contains("did not finish"), "{}", page.body);
}

#[tokio::test]
async fn a_callback_with_the_wrong_state_is_refused_and_does_not_end_the_wait() {
    let google = FakeGoogle::healthy().await;
    let pending = begin(&google).await;
    let (port, state) = (pending.port(), pending.state().to_string());

    let browser = tokio::spawn(async move {
        // Somebody else's code, with a state that is not this sign-in's.
        let forged = browser_get(port, "/?state=not-the-state&code=attackers-code").await;
        // The things a real browser sends that are not the callback at all.
        let favicon = browser_get(port, "/favicon.ico").await;
        browser_garbage(port, b"\x16\x03\x01\x02\x00\x01\x00\x01\xfc\x03\x03").await;
        browser_garbage(port, b"POST / HTTP/1.1\r\n\r\n").await;
        browser_garbage(port, b"").await;
        // A refusal with no state must not be able to cancel it either.
        let unsigned_refusal = browser_get(port, "/?error=access_denied").await;
        // And then the real one.
        let real = browser_get(port, &format!("/?state={state}&code=the-real-code")).await;
        (forged, favicon, unsigned_refusal, real)
    });

    let signed_in = pending
        .complete(&client_for(&google), &secret(), Duration::from_secs(20), never())
        .await
        .expect("the real callback still completes the sign-in");
    assert_eq!(signed_in.account.email, FAKE_EMAIL);

    let (forged, favicon, unsigned_refusal, real) = browser.await.expect("the browser task");
    assert_eq!(forged.expect("answered").status, 400);
    assert_eq!(favicon.expect("answered").status, 404);
    assert_eq!(unsigned_refusal.expect("answered").status, 400);
    assert_eq!(real.expect("answered").status, 200);

    // Exactly one code reached Google, and it was not the attacker's.
    let exchanges = google.requests_to("/token");
    assert_eq!(exchanges.len(), 1);
    assert_eq!(exchanges[0].form("code").as_deref(), Some("the-real-code"));
}

#[tokio::test]
async fn only_a_forged_callback_means_the_sign_in_times_out_with_nothing_exchanged() {
    let google = FakeGoogle::healthy().await;
    let pending = begin(&google).await;
    let port = pending.port();
    let browser =
        tokio::spawn(async move { browser_get(port, "/?state=wrong&code=attackers-code").await });
    let outcome = pending
        .complete(&client_for(&google), &secret(), Duration::from_millis(600), never())
        .await;
    assert_eq!(outcome.err(), Some(GoogleError::TimedOut));
    assert!(google.requests().is_empty());
    let _ = browser.await;
}

#[tokio::test]
async fn a_sign_in_can_be_cancelled_and_its_port_is_closed_afterwards() {
    let google = FakeGoogle::healthy().await;
    let pending = begin(&google).await;
    let port = pending.port();
    let (cancel, cancelled) = tokio::sync::oneshot::channel::<()>();
    let waiting = tokio::spawn({
        let client = client_for(&google);
        async move {
            pending
                .complete(&client, &secret(), Duration::from_secs(30), async move {
                    let _ = cancelled.await;
                })
                .await
        }
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    cancel.send(()).expect("still waiting");
    assert_eq!(waiting.await.expect("the task").err(), Some(GoogleError::Cancelled));
    // The listener went with it: a late callback has nowhere to land.
    assert!(
        tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err(),
        "the loopback port outlived the sign-in it was opened for"
    );
}

#[tokio::test]
async fn a_token_response_with_no_refresh_token_is_not_a_sign_in() {
    let google = FakeGoogle::start(|request: &Seen| {
        if request.path().ends_with("/token") {
            return Canned::json(
                200,
                serde_json::json!({"access_token": FAKE_ACCESS_TOKEN, "expires_in": 3599,
                    "scope": "https://www.googleapis.com/auth/drive.file", "token_type": "Bearer"}),
            );
        }
        about_response()
    })
    .await;
    let pending = begin(&google).await;
    let browser = approve(&pending);
    let outcome =
        pending.complete(&client_for(&google), &secret(), Duration::from_secs(20), never()).await;
    let error = outcome.expect_err("an hour of access is not a sign-in");
    assert_eq!(error, GoogleError::NoRefreshToken);
    assert!(error.hint().unwrap_or_default().contains("myaccount.google.com"));
    assert!(google.requests_to("/about").is_empty(), "nothing further was asked of Google");
    assert!(browser.await.expect("the browser task").body.contains("did not finish"));
}

#[tokio::test]
async fn a_project_with_the_drive_api_off_is_caught_at_sign_in_and_routed_to_its_step() {
    let google = FakeGoogle::start(|request: &Seen| {
        if request.path().ends_with("/token") {
            token_response()
        } else {
            api_disabled_response()
        }
    })
    .await;
    let pending = begin(&google).await;
    let browser = approve(&pending);
    let error = pending
        .complete(&client_for(&google), &secret(), Duration::from_secs(20), never())
        .await
        .expect_err("a sign-in that cannot use Drive is not finished");
    assert_eq!(error, GoogleError::DriveApiDisabled { project: Some("482913057746".into()) });
    assert_eq!(error.fix_step(), Some(SetupStep::DriveApi));
    let url = error.help_url().expect("the page that enables it");
    assert!(url.ends_with("project=482913057746"), "{url}");
    assert!(browser.await.expect("the browser task").body.contains("Google Drive API"));
}

#[tokio::test]
async fn a_sign_in_without_the_drive_permission_is_refused() {
    let google = FakeGoogle::start(|request: &Seen| {
        if request.path().ends_with("/token") {
            return Canned::json(
                200,
                serde_json::json!({"access_token": FAKE_ACCESS_TOKEN, "refresh_token": FAKE_REFRESH_TOKEN,
                    "scope": "openid", "token_type": "Bearer"}),
            );
        }
        about_response()
    })
    .await;
    let pending = begin(&google).await;
    let _browser = approve(&pending);
    let outcome =
        pending.complete(&client_for(&google), &secret(), Duration::from_secs(20), never()).await;
    assert_eq!(outcome.err(), Some(GoogleError::ScopeNotGranted));
}

#[tokio::test]
async fn an_expiry_google_puts_on_the_sign_in_is_passed_on() {
    let google = FakeGoogle::start(|request: &Seen| {
        if request.path().ends_with("/token") {
            return Canned::json(
                200,
                serde_json::json!({"access_token": FAKE_ACCESS_TOKEN, "refresh_token": FAKE_REFRESH_TOKEN,
                    "scope": "https://www.googleapis.com/auth/drive.file",
                    "refresh_token_expires_in": 604799, "token_type": "Bearer"}),
            );
        }
        about_response()
    })
    .await;
    let pending = begin(&google).await;
    let _browser = approve(&pending);
    let signed_in = pending
        .complete(&client_for(&google), &secret(), Duration::from_secs(20), never())
        .await
        .expect("still a sign-in");
    assert_eq!(signed_in.expires_in, Some(604_799), "seven days, and the caller must be told");
}

#[tokio::test]
async fn a_wrong_client_secret_is_reported_as_that_and_routed_to_the_paste_step() {
    let google = FakeGoogle::start(|_request: &Seen| {
        Canned::json(
            401,
            serde_json::json!({"error": "invalid_client", "error_description": "Unauthorized"}),
        )
    })
    .await;
    let pending = begin(&google).await;
    let _browser = approve(&pending);
    let error = pending
        .complete(&client_for(&google), &secret(), Duration::from_secs(20), never())
        .await
        .expect_err("a wrong secret");
    assert!(matches!(error, GoogleError::InvalidClient { .. }), "{error:?}");
    assert_eq!(error.fix_step(), Some(SetupStep::Paste));
    assert!(!error.message().contains("GOCSPX"));
}

#[tokio::test]
async fn a_stored_sign_in_is_refreshed_into_an_access_token() {
    let google = FakeGoogle::healthy().await;
    let access = oauth::refresh_access_token(
        &client_for(&google),
        FAKE_CLIENT_ID,
        &secret(),
        &Secret::from_str(FAKE_REFRESH_TOKEN),
    )
    .await
    .expect("a fresh access token");
    assert_eq!(access.expose_str(), Some(FAKE_ACCESS_TOKEN));
    let sent = &google.requests_to("/token")[0];
    assert_eq!(sent.form("grant_type").as_deref(), Some("refresh_token"));
    assert_eq!(sent.form("refresh_token").as_deref(), Some(FAKE_REFRESH_TOKEN));
    assert_eq!(sent.form("client_id").as_deref(), Some(FAKE_CLIENT_ID));
    assert_eq!(sent.form("client_secret").as_deref(), Some(FAKE_CLIENT_SECRET));
    assert!(sent.form("code").is_none() && sent.form("redirect_uri").is_none());
    assert!(!sent.target.contains("1//"), "a refresh token in an address: {}", sent.target);
}

#[tokio::test]
async fn a_revoked_sign_in_says_sign_in_again_rather_than_bad_request() {
    let google = FakeGoogle::start(|_request: &Seen| {
        Canned::json(
            400,
            serde_json::json!({"error": "invalid_grant",
                "error_description": "Token has been expired or revoked."}),
        )
    })
    .await;
    let error = oauth::refresh_access_token(
        &client_for(&google),
        FAKE_CLIENT_ID,
        &secret(),
        &Secret::from_str(FAKE_REFRESH_TOKEN),
    )
    .await
    .expect_err("a revoked sign-in");
    assert!(matches!(error, GoogleError::SignInExpired { .. }), "{error:?}");
    assert!(error.hint().unwrap_or_default().contains("Sign in again"));
    assert!(!error.is_transient(), "retrying an expired sign-in only repeats the failure");
}

#[tokio::test]
async fn google_being_unreachable_is_a_network_fault_and_may_be_retried() {
    // A port nothing is listening on.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let base = format!("http://{}", listener.local_addr().expect("addr"));
    drop(listener);
    let client = GoogleClient::with_endpoints(Endpoints::with_base(&base)).expect("a client");
    let error = oauth::refresh_access_token(
        &client,
        FAKE_CLIENT_ID,
        &secret(),
        &Secret::from_str(FAKE_REFRESH_TOKEN),
    )
    .await
    .expect_err("nobody is there");
    assert!(matches!(error, GoogleError::Unreachable { .. }), "{error:?}");
    assert!(error.is_transient());
    assert!(!error.message().contains("1//"), "{}", error.message());
}

#[tokio::test]
async fn the_folder_is_created_one_level_at_a_time_when_it_is_not_there() {
    let google = FakeGoogle::healthy().await;
    let names = ["Superbackup".to_string(), "awpc34-3d27b710".to_string()];
    let folder = drive::ensure_folder_path(
        &client_for(&google),
        &Secret::from_str(FAKE_ACCESS_TOKEN),
        &names,
    )
    .await
    .expect("a folder");
    assert_eq!(folder.id, FAKE_FOLDER_ID);
    assert_eq!(folder.path, "Superbackup/awpc34-3d27b710");
    assert!(folder.created);

    let requests = google.requests_to("/files");
    let created: Vec<serde_json::Value> = requests
        .iter()
        .filter(|r| r.method == "POST")
        .map(|r| serde_json::from_str(&r.body).expect("a JSON body"))
        .collect();
    assert_eq!(created.len(), 2, "two levels, two folders");
    assert_eq!(created[0]["name"], "Superbackup");
    assert_eq!(created[0]["parents"][0], "root");
    assert_eq!(created[0]["mimeType"], "application/vnd.google-apps.folder");
    assert_eq!(created[1]["name"], "awpc34-3d27b710");
    assert_eq!(created[1]["parents"][0], FAKE_FOLDER_ID, "inside the one just made");

    // Each level was looked for before it was made.
    let looked: Vec<String> =
        requests.iter().filter(|r| r.method == "GET").filter_map(|r| r.query("q")).collect();
    assert_eq!(looked.len(), 2);
    assert!(looked[0].contains("name = 'Superbackup'") && looked[0].contains("'root' in parents"));
    assert!(looked[0].contains("trashed = false"));
    for request in &requests {
        assert_eq!(request.bearer(), Some(FAKE_ACCESS_TOKEN));
    }
}

#[tokio::test]
async fn a_folder_that_already_exists_is_found_and_not_made_a_second_time() {
    let google = FakeGoogle::start(|request: &Seen| {
        if request.method == "GET" {
            let query = request.query("q").unwrap_or_default();
            let (id, name) = if query.contains("'root' in parents") {
                ("1TopFolder", "Superbackup")
            } else {
                ("1MachineFolder", "awpc34-3d27b710")
            };
            return Canned::json(200, serde_json::json!({"files": [{"id": id, "name": name}]}));
        }
        Canned { status: 500, body: String::new() }
    })
    .await;
    let names = ["Superbackup".to_string(), "awpc34-3d27b710".to_string()];
    let folder = drive::ensure_folder_path(
        &client_for(&google),
        &Secret::from_str(FAKE_ACCESS_TOKEN),
        &names,
    )
    .await
    .expect("the existing folder");
    assert_eq!(folder.id, "1MachineFolder");
    assert!(!folder.created, "found, which is worth saying: it may already hold a repository");
    assert!(google.requests().iter().all(|r| r.method == "GET"), "nothing was created");
    // The second lookup was inside the first folder, by id.
    let second = google.requests()[1].query("q").unwrap_or_default();
    assert!(second.contains("'1TopFolder' in parents"), "{second}");
}

#[tokio::test]
async fn a_folder_name_with_a_quote_cannot_rewrite_the_search() {
    let google = FakeGoogle::healthy().await;
    let names = ["O'Brien' or name contains '".to_string()];
    drive::ensure_folder_path(&client_for(&google), &Secret::from_str(FAKE_ACCESS_TOKEN), &names)
        .await
        .expect("created under its literal name");
    let query = google.requests()[0].query("q").expect("a query");
    assert!(query.starts_with("name = 'O\\'Brien\\' or name contains \\'' and "), "{query}");
}

#[tokio::test]
async fn a_folder_is_read_back_with_what_a_probe_needs_to_know() {
    let google = FakeGoogle::healthy().await;
    let client = client_for(&google);
    let access = Secret::from_str(FAKE_ACCESS_TOKEN);
    let folder = drive::folder(&client, &access, FAKE_FOLDER_ID).await.expect("the folder");
    assert!(folder.is_folder && folder.can_add_children && !folder.trashed);

    // No repository in it yet: the healthy pretend Google lists nothing.
    let present =
        drive::has_child_named(&client, &access, FAKE_FOLDER_ID, drive::KOPIA_FORMAT_BLOB)
            .await
            .expect("a listing");
    assert!(!present);
    let query = google.requests().last().and_then(|r| r.query("q")).unwrap_or_default();
    assert!(query.contains(&format!("'{FAKE_FOLDER_ID}' in parents")), "{query}");
    assert!(query.contains("name = 'kopia.repository'"), "{query}");
}

#[tokio::test]
async fn a_repository_in_the_folder_is_seen_without_being_opened() {
    let google = FakeGoogle::start(|_request: &Seen| {
        Canned::json(
            200,
            serde_json::json!({"files": [{"id": "1Blob", "name": "kopia.repository"}]}),
        )
    })
    .await;
    let present = drive::has_child_named(
        &client_for(&google),
        &Secret::from_str(FAKE_ACCESS_TOKEN),
        FAKE_FOLDER_ID,
        drive::KOPIA_FORMAT_BLOB,
    )
    .await
    .expect("a listing");
    assert!(present);
}

#[tokio::test]
async fn a_folder_that_is_gone_is_not_found_rather_than_an_http_status() {
    let google = FakeGoogle::start(|_request: &Seen| {
        Canned::json(
            404,
            serde_json::json!({"error": {"code": 404, "message": "File not found: x.",
                "errors": [{"reason": "notFound"}]}}),
        )
    })
    .await;
    let error =
        drive::folder(&client_for(&google), &Secret::from_str(FAKE_ACCESS_TOKEN), FAKE_FOLDER_ID)
            .await
            .expect_err("gone");
    assert_eq!(error, GoogleError::NotFound);
    assert!(error.message().contains("not created by this Google client"), "{}", error.message());
}

#[tokio::test]
async fn a_folder_id_that_is_not_one_never_reaches_google() {
    let google = FakeGoogle::healthy().await;
    let error =
        drive::folder(&client_for(&google), &Secret::from_str(FAKE_ACCESS_TOKEN), "x' or '1'='1")
            .await
            .expect_err("not an id");
    assert_eq!(error, GoogleError::NotFound);
    assert!(google.requests().is_empty());
}
