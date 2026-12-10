//! The handful of Drive API calls superbackup makes itself.
//!
//! kopia does the reading and writing of the repository. This module does the
//! things that have to happen around it: saying *which account* a sign-in was
//! for, making the folder the repository goes in, and answering "is this
//! destination still there?" without needing the repository's key.
//!
//! Every call takes the access token as an argument and keeps nothing. The
//! token is good for an hour and is fetched fresh for each of the few
//! occasions this module is used.
//!
//! # Why the folder is made here
//!
//! Under the `drive.file` scope a client can see only what it created. A
//! folder the user made in the Drive web interface, or one they chose from a
//! picker, does not exist as far as kopia is concerned — it would fail with
//! `File not found`, about a folder the user is looking straight at. So the
//! folder is created with the user's own client, by [`ensure_folder_path`],
//! and is found again the same way: by listing, which under this scope *is*
//! "among the folders this client created".

use super::error::GoogleError;
use super::{encode_pairs, percent_encode, GoogleClient};
use crate::secret::Secret;

const FOLDER_MIME_TYPE: &str = "application/vnd.google-apps.folder";

/// The name kopia's Drive backend gives the repository's format blob.
///
/// `repo/blob/gdrive` stores each blob as a file named exactly as its id, with
/// no suffix — unlike the filesystem backend's `kopia.repository.f` — so this
/// file's presence in the folder is what "there is a repository here" means.
/// Confirmed from the query kopia 0.23.1 itself sends: `'<folder>' in parents
/// and name contains '…'`.
pub const KOPIA_FORMAT_BLOB: &str = "kopia.repository";

/// Which Google account a token belongs to, and how full its Drive is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveAccount {
    pub email: String,
    pub display_name: Option<String>,
    /// Total storage in bytes. `None` for an account with no limit.
    pub quota_limit: Option<u64>,
    pub quota_used: Option<u64>,
}

impl DriveAccount {
    /// Bytes still free, when the account has a limit.
    pub fn quota_free(&self) -> Option<u64> {
        Some(self.quota_limit?.saturating_sub(self.quota_used?))
    }
}

/// One folder, as far as a probe needs to know it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveFolder {
    pub id: String,
    pub name: String,
    pub is_folder: bool,
    /// In Drive's bin. Still readable, about to be deleted for good.
    pub trashed: bool,
    pub can_add_children: bool,
}

/// The folder a destination will live in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnsuredFolder {
    pub id: String,
    /// `Superbackup/awpc34-3d27b710`.
    pub path: String,
    /// True when the last folder in the path did not exist and was made.
    /// False means it was found — which, when a new destination is being set
    /// up, is worth saying: there may already be a repository in it.
    pub created: bool,
}

/// Who is signed in.
///
/// Also the cheapest authenticated Drive call there is, so it doubles as the
/// check that the Drive API is enabled in the client's project.
pub async fn about(client: &GoogleClient, access: &Secret) -> Result<DriveAccount, GoogleError> {
    let url = format!(
        "{}/about?{}",
        client.endpoints().drive(),
        encode_pairs(&[("fields", "user(emailAddress,displayName),storageQuota(limit,usage)")])
    );
    let value = get(client, access, &url).await?;
    let user = value.get("user");
    let text = |name: &str| {
        user.and_then(|u| u.get(name)).and_then(|v| v.as_str()).map(str::trim).unwrap_or_default()
    };
    let email = text("emailAddress").to_string();
    if email.is_empty() {
        return Err(GoogleError::Unexpected {
            status: None,
            detail: "Google did not say which account was signed in".into(),
        });
    }
    // Drive sends 64-bit numbers as strings.
    let quota = |name: &str| {
        value.get("storageQuota").and_then(|q| q.get(name)).and_then(|v| match v {
            serde_json::Value::String(s) => s.parse::<u64>().ok(),
            other => other.as_u64(),
        })
    };
    Ok(DriveAccount {
        email,
        display_name: Some(text("displayName").to_string()).filter(|n| !n.is_empty()),
        quota_limit: quota("limit"),
        quota_used: quota("usage"),
    })
}

/// Find, or make, a chain of folders starting at the top of the Drive.
///
/// `names` is the path one folder at a time: `["Superbackup", "awpc34-3d27b710"]`.
/// Each level is looked for first and created only when it is missing, so
/// calling this twice returns the same folder rather than a second one with
/// the same name — which Drive would happily allow.
pub async fn ensure_folder_path(
    client: &GoogleClient,
    access: &Secret,
    names: &[String],
) -> Result<EnsuredFolder, GoogleError> {
    if names.is_empty() || names.iter().any(|n| n.trim().is_empty()) {
        return Err(GoogleError::Unexpected {
            status: None,
            detail: "a Drive folder needs a name".into(),
        });
    }
    let mut parent = "root".to_string();
    let mut created = false;
    for name in names {
        let name = name.trim();
        match find_folder(client, access, &parent, name).await? {
            Some(id) => {
                parent = id;
                created = false;
            }
            None => {
                parent = create_folder(client, access, &parent, name).await?;
                created = true;
            }
        }
    }
    Ok(EnsuredFolder { id: parent, path: names.join("/"), created })
}

/// The id of the folder called `name` directly inside `parent`, if this
/// client can see one. The oldest wins when there are several.
pub async fn find_folder(
    client: &GoogleClient,
    access: &Secret,
    parent: &str,
    name: &str,
) -> Result<Option<String>, GoogleError> {
    require_id(parent)?;
    let query = format!(
        "name = '{}' and mimeType = '{FOLDER_MIME_TYPE}' and '{parent}' in parents and trashed = false",
        escape_query_value(name)
    );
    let url = format!(
        "{}/files?{}",
        client.endpoints().drive(),
        encode_pairs(&[
            ("q", &query),
            ("fields", "files(id,name)"),
            ("spaces", "drive"),
            ("orderBy", "createdTime"),
            ("pageSize", "10"),
        ])
    );
    let value = get(client, access, &url).await?;
    Ok(value
        .get("files")
        .and_then(|f| f.as_array())
        .into_iter()
        .flatten()
        // The query is an exact match, but Drive's `name =` is not
        // case-sensitive and this is the folder a repository goes in.
        .find(|f| f.get("name").and_then(|n| n.as_str()) == Some(name))
        .and_then(|f| f.get("id").and_then(|id| id.as_str()))
        .filter(|id| valid_id(id))
        .map(str::to_string))
}

/// Make a folder called `name` inside `parent` and return its id.
pub async fn create_folder(
    client: &GoogleClient,
    access: &Secret,
    parent: &str,
    name: &str,
) -> Result<String, GoogleError> {
    require_id(parent)?;
    let url = format!("{}/files?{}", client.endpoints().drive(), encode_pairs(&[("fields", "id")]));
    let body = serde_json::json!({
        "name": name,
        "mimeType": FOLDER_MIME_TYPE,
        "parents": [parent],
    });
    let request = authorised(client.http().post(&url), access)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body.to_string());
    let (status, bytes) = client.send(request, &url).await?;
    let value = parse(status, &bytes)?;
    value
        .get("id")
        .and_then(|id| id.as_str())
        .filter(|id| valid_id(id))
        .map(str::to_string)
        .ok_or_else(|| GoogleError::Unexpected {
            status: Some(status),
            detail: "Drive created the folder without saying what its id is".into(),
        })
}

/// Read one folder's own metadata.
pub async fn folder(
    client: &GoogleClient,
    access: &Secret,
    id: &str,
) -> Result<DriveFolder, GoogleError> {
    require_id(id)?;
    let url = format!(
        "{}/files/{}?{}",
        client.endpoints().drive(),
        percent_encode(id),
        encode_pairs(&[
            ("fields", "id,name,mimeType,trashed,capabilities(canAddChildren)"),
            ("supportsAllDrives", "true"),
        ])
    );
    let value = get(client, access, &url).await?;
    let text = |name: &str| value.get(name).and_then(|v| v.as_str()).unwrap_or_default();
    Ok(DriveFolder {
        id: id.to_string(),
        name: text("name").to_string(),
        is_folder: text("mimeType") == FOLDER_MIME_TYPE,
        trashed: value.get("trashed").and_then(|v| v.as_bool()).unwrap_or(false),
        can_add_children: value
            .get("capabilities")
            .and_then(|c| c.get("canAddChildren"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    })
}

/// Is there a file with exactly this name directly inside the folder?
///
/// How `dest.test` answers "is there a repository here?" — by looking for
/// [`KOPIA_FORMAT_BLOB`], never by opening it.
pub async fn has_child_named(
    client: &GoogleClient,
    access: &Secret,
    folder_id: &str,
    name: &str,
) -> Result<bool, GoogleError> {
    require_id(folder_id)?;
    let query = format!(
        "'{folder_id}' in parents and name = '{}' and trashed = false",
        escape_query_value(name)
    );
    let url = format!(
        "{}/files?{}",
        client.endpoints().drive(),
        encode_pairs(&[
            ("q", &query),
            ("fields", "files(id,name)"),
            ("pageSize", "10"),
            ("supportsAllDrives", "true"),
            ("includeItemsFromAllDrives", "true"),
        ])
    );
    let value = get(client, access, &url).await?;
    Ok(value
        .get("files")
        .and_then(|f| f.as_array())
        .into_iter()
        .flatten()
        .any(|f| f.get("name").and_then(|n| n.as_str()) == Some(name)))
}

async fn get(
    client: &GoogleClient,
    access: &Secret,
    url: &str,
) -> Result<serde_json::Value, GoogleError> {
    let request = authorised(client.http().get(url), access)
        .header(reqwest::header::ACCEPT, "application/json");
    let (status, bytes) = client.send(request, url).await?;
    parse(status, &bytes)
}

/// Attach the bearer token, marked so it is left out of any debug output the
/// HTTP stack produces.
fn authorised(request: reqwest::RequestBuilder, access: &Secret) -> reqwest::RequestBuilder {
    let token = access.expose_str().unwrap_or_default();
    match reqwest::header::HeaderValue::from_str(&format!("Bearer {token}")) {
        Ok(mut value) => {
            value.set_sensitive(true);
            request.header(reqwest::header::AUTHORIZATION, value)
        }
        // A token with a control character in it is not one Google issued.
        // Sent without the header, the request fails with a 401, which is the
        // right answer.
        Err(_) => request,
    }
}

fn parse(status: u16, bytes: &[u8]) -> Result<serde_json::Value, GoogleError> {
    let value: serde_json::Value = serde_json::from_slice(bytes).unwrap_or_default();
    if (200..300).contains(&status) {
        return Ok(value);
    }
    Err(drive_error(status, &value))
}

/// Turn a Drive API error body into something a person can act on.
///
/// The body has two generations of shape in it at once: `error.errors[].reason`
/// (`accessNotConfigured`, `storageQuotaExceeded`) and the newer
/// `error.details[].reason` (`SERVICE_DISABLED`). Both are read, and for the
/// one that matters most — the API being switched off — the message text is
/// matched as well, because that is the case where a wrong classification
/// leaves somebody with a sign-in that "works" and a backup that never does.
pub fn drive_error(status: u16, value: &serde_json::Value) -> GoogleError {
    let error = value.get("error");
    let message = error
        .and_then(|e| e.get("message"))
        .and_then(|m| m.as_str())
        .unwrap_or_default()
        .to_string();
    let mut reasons: Vec<String> = Vec::new();
    for list in ["errors", "details"] {
        for item in error.and_then(|e| e.get(list)).and_then(|l| l.as_array()).into_iter().flatten()
        {
            if let Some(reason) = item.get("reason").and_then(|r| r.as_str()) {
                reasons.push(reason.to_ascii_lowercase());
            }
        }
    }
    let has = |needle: &str| reasons.iter().any(|r| r == needle);
    let lowered = message.to_ascii_lowercase();

    if has("accessnotconfigured")
        || has("service_disabled")
        || lowered.contains("has not been used in project")
        || lowered.contains("it is disabled")
    {
        return GoogleError::DriveApiDisabled { project: project_number(value, &message) };
    }
    if has("storagequotaexceeded") || lowered.contains("storage quota has been exceeded") {
        return GoogleError::QuotaExceeded;
    }
    if status == 429
        || has("userratelimitexceeded")
        || has("ratelimitexceeded")
        || has("dailylimitexceeded")
    {
        return GoogleError::RateLimited;
    }
    if has("insufficientpermissions")
        || has("access_token_scope_insufficient")
        || lowered.contains("insufficient authentication scopes")
    {
        return GoogleError::ScopeNotGranted;
    }
    match status {
        401 => GoogleError::SignInExpired { description: clip(&message) },
        404 => GoogleError::NotFound,
        403 => GoogleError::Forbidden { message: clip(&message) },
        _ => GoogleError::Unexpected {
            status: Some(status),
            detail: if message.is_empty() {
                "Drive refused the request without saying why".into()
            } else {
                clip(&message)
            },
        },
    }
}

/// The project number out of an "API not enabled" reply.
///
/// From `details[].metadata.consumer` (`projects/123`) when it is there, and
/// otherwise from the sentence, which reads "…has not been used in project
/// 123 before or it is disabled". Digits only, whichever it came from.
fn project_number(value: &serde_json::Value, message: &str) -> Option<String> {
    let from_details = value
        .get("error")
        .and_then(|e| e.get("details"))
        .and_then(|d| d.as_array())
        .into_iter()
        .flatten()
        .filter_map(|d| d.get("metadata")?.get("consumer")?.as_str())
        .find_map(|consumer| consumer.strip_prefix("projects/").map(str::to_string));
    let from_message = message
        .split("project ")
        .nth(1)
        .map(|rest| rest.chars().take_while(|c| c.is_ascii_digit()).collect::<String>());
    from_details
        .or(from_message)
        .filter(|n| !n.is_empty() && n.len() <= 20 && n.bytes().all(|b| b.is_ascii_digit()))
}

fn clip(message: &str) -> String {
    message.chars().filter(|c| !c.is_control()).take(300).collect()
}

/// Drive file ids are letters, digits, `-` and `_`. `root` is the alias for
/// the top of the signed-in user's Drive.
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Refuse an id that could not be one *before* it is put into a query.
///
/// Ids are interpolated into Drive's query language between quotes. One that
/// arrived from a configuration file with a quote in it would change what the
/// query means, so it never gets that far.
fn require_id(id: &str) -> Result<(), GoogleError> {
    if valid_id(id) {
        Ok(())
    } else {
        Err(GoogleError::NotFound)
    }
}

/// Escape a string for a quoted value in Drive's query language.
fn escape_query_value(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\'', "\\'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disabled_api_is_recognised_in_all_three_of_its_shapes() {
        let old = serde_json::json!({"error": {"code": 403, "message": "Access Not Configured.",
            "errors": [{"domain": "usageLimits", "reason": "accessNotConfigured"}]}});
        let new = serde_json::json!({"error": {"code": 403, "status": "PERMISSION_DENIED",
            "message": "Google Drive API has not been used in project 482913057746 before or it is disabled. Enable it by visiting https://console.developers.google.com/apis/api/drive.googleapis.com/overview?project=482913057746 then retry.",
            "details": [{"@type": "type.googleapis.com/google.rpc.ErrorInfo", "reason": "SERVICE_DISABLED",
                "domain": "googleapis.com", "metadata": {"service": "drive.googleapis.com", "consumer": "projects/482913057746"}}]}});
        let text_only = serde_json::json!({"error": {"code": 403,
            "message": "Google Drive API has not been used in project 77 before or it is disabled."}});
        assert_eq!(drive_error(403, &old), GoogleError::DriveApiDisabled { project: None });
        assert_eq!(
            drive_error(403, &new),
            GoogleError::DriveApiDisabled { project: Some("482913057746".into()) }
        );
        assert_eq!(
            drive_error(403, &text_only),
            GoogleError::DriveApiDisabled { project: Some("77".into()) }
        );
    }

    #[test]
    fn a_project_number_is_only_ever_digits() {
        let hostile = serde_json::json!({"error": {"code": 403, "message": "has not been used in project x",
            "details": [{"reason": "SERVICE_DISABLED", "metadata": {"consumer": "projects/1&x=https://evil.example"}}]}});
        assert_eq!(drive_error(403, &hostile), GoogleError::DriveApiDisabled { project: None });
    }

    #[test]
    fn a_full_drive_and_a_rate_limit_are_told_apart_from_a_plain_refusal() {
        let reason = |r: &str| serde_json::json!({"error": {"code": 403, "message": "m", "errors": [{"reason": r}]}});
        assert_eq!(drive_error(403, &reason("storageQuotaExceeded")), GoogleError::QuotaExceeded);
        assert_eq!(drive_error(403, &reason("userRateLimitExceeded")), GoogleError::RateLimited);
        assert_eq!(drive_error(403, &reason("rateLimitExceeded")), GoogleError::RateLimited);
        assert_eq!(drive_error(429, &serde_json::Value::Null), GoogleError::RateLimited);
        assert_eq!(
            drive_error(403, &reason("insufficientFilePermissions")),
            GoogleError::Forbidden { message: "m".into() }
        );
        assert_eq!(
            drive_error(403, &reason("insufficientPermissions")),
            GoogleError::ScopeNotGranted
        );
    }

    #[test]
    fn a_missing_folder_and_a_dead_token_each_get_their_own_answer() {
        let not_found = serde_json::json!({"error": {"code": 404, "message": "File not found: abc.",
            "errors": [{"reason": "notFound"}]}});
        assert_eq!(drive_error(404, &not_found), GoogleError::NotFound);
        assert!(matches!(
            drive_error(401, &serde_json::json!({"error": {"message": "Invalid Credentials"}})),
            GoogleError::SignInExpired { .. }
        ));
        assert!(matches!(
            drive_error(500, &serde_json::Value::Null),
            GoogleError::Unexpected { status: Some(500), .. }
        ));
    }

    #[test]
    fn an_id_that_could_change_a_query_is_refused_before_it_is_used() {
        assert!(valid_id("root"));
        assert!(valid_id("1AbC_dEf-123"));
        for hostile in ["", "a' or name contains '", "a b", "a/b", "ü", &"x".repeat(200)] {
            assert!(!valid_id(hostile), "{hostile:?}");
            assert_eq!(require_id(hostile), Err(GoogleError::NotFound));
        }
    }

    #[test]
    fn a_folder_name_with_a_quote_in_it_stays_inside_its_quotes() {
        assert_eq!(escape_query_value("Andreas' PC"), "Andreas\\' PC");
        assert_eq!(escape_query_value("a\\b"), "a\\\\b");
        assert_eq!(escape_query_value("it\\'s"), "it\\\\\\'s");
    }

    #[test]
    fn free_space_is_what_is_left_and_never_negative() {
        let account = |limit, used| DriveAccount {
            email: "a@example.com".into(),
            display_name: None,
            quota_limit: limit,
            quota_used: used,
        };
        assert_eq!(account(Some(100), Some(40)).quota_free(), Some(60));
        assert_eq!(account(Some(100), Some(140)).quota_free(), Some(0));
        assert_eq!(account(None, Some(40)).quota_free(), None);
    }
}
