//! Every command, driven through the real argument parser against a real IPC
//! server backed by [`MockHandler`](superbackup_core::ipc::testing::MockHandler).
//!
//! Nothing below is mocked at the CLI's own boundary: each test parses an
//! argv, dispatches it, and reads what came out of stdout and stderr. That is
//! deliberate — the bugs worth catching here are the ones a unit test of a
//! formatting function cannot see: a reply of the wrong shape, prose leaking
//! into `--json`, an exit code that says the wrong thing, a prompt that would
//! hang a script.

use superbackup_core::error::ErrorCode;
use superbackup_core::ipc::protocol::StreamItem;
use superbackup_core::state::{Event, Severity};

use crate::cli::exit;
use crate::cli::testing::{run, run_without_daemon, Harness, RunResult};

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn temp_path(tag: &str) -> String {
    std::env::temp_dir()
        .join(format!("sb-{tag}-{}", uuid::Uuid::new_v4().simple()))
        .display()
        .to_string()
}

/// Create a destination through the CLI, which is also the fixture for
/// everything that needs one.
fn add_destination(harness: &Harness, name: &str) -> RunResult {
    let result =
        run(harness, &["destination", "add", "--local", &temp_path("dest"), "--name", name]);
    assert_eq!(result.code, exit::OK, "{}{}", result.stdout, result.stderr);
    result
}

fn add_job(harness: &Harness, name: &str, destination: Option<&str>) -> RunResult {
    let source = temp_path("src");
    let mut argv = vec!["job", "add", "--name", name, "--source", &source];
    if let Some(destination) = destination {
        argv.push("-d");
        argv.push(destination);
    }
    let result = run(harness, &argv);
    assert_eq!(result.code, exit::OK, "{}{}", result.stdout, result.stderr);
    result
}

/// The JSON stream must be a document and nothing else: no escapes, no prose,
/// no second document.
fn assert_clean_json(result: &RunResult) {
    assert!(
        !result.stdout.contains('\u{1b}'),
        "an escape sequence reached a machine-readable stream:\n{}",
        result.stdout
    );
    let value = result.json();
    assert!(value.get("ok").is_some(), "the envelope must carry `ok`: {}", result.stdout);
    // One document: serde_json refuses trailing content, so parsing at all is
    // the proof. Belt and braces on the shape of the envelope itself.
    if value["ok"] == serde_json::Value::Bool(true) {
        assert!(value.get("data").is_some(), "a successful envelope carries `data`");
        assert!(value.get("error").is_none(), "a successful envelope carries no `error`");
    } else {
        let error = &value["error"];
        assert!(error.get("code").is_some());
        assert!(error.get("message").is_some());
    }
}

// ---------------------------------------------------------------------------
// status
// ---------------------------------------------------------------------------

#[test]
fn status_says_what_is_happening_at_a_glance() {
    let harness = Harness::start("status");
    add_destination(&harness, "local-ssd");
    add_job(&harness, "dev-projects", Some("local-ssd"));

    let result = run(&harness, &["status"]);
    assert_eq!(result.code, exit::OK, "{}", result.stderr);
    // Health, the machine, the job, and what runs next: the four questions
    // somebody runs `status` to answer.
    assert!(result.stdout.contains("Up to date"), "{}", result.stdout);
    assert!(result.stdout.contains("dev-projects"), "{}", result.stdout);
    assert!(result.stdout.contains("Jobs"), "{}", result.stdout);
    assert!(result.stdout.contains("Next"), "{}", result.stdout);
    assert!(result.stdout.contains("Never run"), "a job with no history must say so");
}

#[test]
fn status_json_is_a_document_with_no_prose_in_it() {
    let harness = Harness::start("status-json");
    add_job(&harness, "docs", None);

    let result = run(&harness, &["status", "--json"]);
    assert_clean_json(&result);
    let data = result.data();
    assert_eq!(data["snapshot"]["machine_slug"], "mock");
    assert!(data["jobs"].is_array());

    // The human words must be nowhere in the document.
    for prose in ["Up to date", "Never run", "Next:", "Jobs", "superbackup 0."] {
        assert!(!result.stdout.contains(prose), "`{prose}` leaked into --json:\n{}", result.stdout);
    }
}

#[test]
fn status_for_one_job_shows_that_job() {
    let harness = Harness::start("status-one");
    add_job(&harness, "photos", None);
    let result = run(&harness, &["status", "photos", "--json"]);
    assert_eq!(result.code, exit::OK);
    assert_eq!(result.data()["job"]["name"], "photos");
}

#[test]
fn watching_the_status_screen_is_refused_in_json_mode() {
    // It would emit one document per refresh, which is not a document.
    let harness = Harness::start("status-watch-json");
    let result = run(&harness, &["status", "--watch", "1", "--json"]);
    assert_eq!(result.code, exit::USAGE);
    assert_eq!(result.error()["code"], "validation");
}

// ---------------------------------------------------------------------------
// Name resolution
// ---------------------------------------------------------------------------

#[test]
fn an_ambiguous_prefix_is_an_error_that_lists_the_candidates() {
    let harness = Harness::start("ambiguous");
    add_job(&harness, "docs", None);
    add_job(&harness, "documents", None);

    let result = run(&harness, &["job", "show", "doc", "--json"]);
    assert_eq!(result.code, exit::USAGE, "guessing is never acceptable here");
    let error = result.error();
    assert_eq!(error["code"], "validation");
    let message = error["message"].as_str().unwrap_or_default();
    assert!(message.contains("docs"), "{message}");
    assert!(message.contains("documents"), "{message}");
    assert!(
        error["hint"].as_str().unwrap_or_default().contains("in full"),
        "the user must be told how to disambiguate"
    );
}

#[test]
fn a_unique_prefix_resolves_to_the_one_job() {
    let harness = Harness::start("prefix");
    add_job(&harness, "dev-projects", None);
    add_job(&harness, "photos", None);
    let result = run(&harness, &["job", "show", "dev", "--json"]);
    assert_eq!(result.code, exit::OK, "{}", result.stderr);
    assert_eq!(result.data()["name"], "dev-projects");
}

#[test]
fn an_unknown_job_is_job_not_found_and_exits_two() {
    let harness = Harness::start("unknown");
    add_job(&harness, "docs", None);
    let result = run(&harness, &["job", "show", "nope", "--json"]);
    assert_eq!(result.code, exit::USAGE);
    assert_eq!(result.error()["code"], "job_not_found");
    assert!(result.error()["hint"].as_str().unwrap_or_default().contains("docs"));
}

// ---------------------------------------------------------------------------
// job
// ---------------------------------------------------------------------------

#[test]
fn a_job_can_be_added_listed_shown_disabled_and_removed() {
    let harness = Harness::start("job-lifecycle");
    add_destination(&harness, "local-ssd");

    let added = add_job(&harness, "dev-projects", Some("local-ssd"));
    assert!(added.stdout.contains("Created dev-projects"), "{}", added.stdout);
    assert!(added.stdout.contains("Writes to     local-ssd"), "{}", added.stdout);

    let listed = run(&harness, &["job", "list"]);
    assert_eq!(listed.code, exit::OK);
    assert!(listed.stdout.contains("dev-projects"));
    assert!(listed.stdout.contains("local-ssd"), "the destination name, not its id");

    let shown = run(&harness, &["job", "show", "dev-projects"]);
    assert!(shown.stdout.contains("Sources"));
    assert!(shown.stdout.contains("node_modules"), "the developer template must be applied");

    let disabled = run(&harness, &["job", "disable", "dev-projects"]);
    assert_eq!(disabled.code, exit::OK);
    assert!(disabled.stdout.contains("Nothing was deleted"), "{}", disabled.stdout);

    let removed = run(&harness, &["job", "remove", "dev-projects", "-y"]);
    assert_eq!(removed.code, exit::OK);
    assert!(removed.stdout.contains("snapshots are still"), "{}", removed.stdout);
    assert_eq!(harness.handler.calls("job.delete"), 1);
}

#[test]
fn adding_a_job_with_no_destination_warns_that_it_backs_up_nowhere() {
    let harness = Harness::start("job-no-dest");
    let added = add_job(&harness, "orphan", None);
    assert!(
        added.stderr.contains("no destination"),
        "silence here would let somebody believe they were protected:\n{}",
        added.stderr
    );
}

#[test]
fn a_duplicate_job_name_is_refused_before_it_reaches_the_daemon() {
    let harness = Harness::start("job-dup");
    add_job(&harness, "docs", None);
    let source = temp_path("src");
    let result = run(&harness, &["job", "add", "--name", "docs", "--source", &source]);
    assert_eq!(result.code, exit::USAGE);
    assert_eq!(harness.handler.calls("job.create"), 1, "the second one must not be sent");
}

#[test]
fn job_edit_reports_exactly_what_it_changed() {
    let harness = Harness::start("job-edit");
    add_destination(&harness, "offsite");
    add_job(&harness, "docs", None);
    let result = run(
        &harness,
        &["job", "edit", "docs", "--add-destination", "offsite", "--schedule", "hourly"],
    );
    assert_eq!(result.code, exit::OK, "{}", result.stderr);
    assert!(result.stdout.contains("added destination offsite"), "{}", result.stdout);
    assert!(result.stdout.contains("schedule is now"), "{}", result.stdout);
}

#[test]
fn job_edit_with_nothing_to_change_says_so_rather_than_writing() {
    let harness = Harness::start("job-edit-noop");
    add_job(&harness, "docs", None);
    let result = run(&harness, &["job", "edit", "docs"]);
    assert_eq!(result.code, exit::USAGE);
    assert_eq!(harness.handler.calls("job.update"), 0);
}

#[test]
fn a_bad_schedule_is_refused_with_the_accepted_forms() {
    let harness = Harness::start("job-sched");
    add_job(&harness, "docs", None);
    let result = run(&harness, &["job", "edit", "docs", "--schedule", "sometimes", "--json"]);
    assert_eq!(result.code, exit::USAGE);
    assert!(result.error()["hint"].as_str().unwrap_or_default().contains("daily@02:00"));
}

#[test]
fn job_preview_says_it_is_not_available_rather_than_pretending() {
    let harness = Harness::start("job-preview");
    add_job(&harness, "docs", None);
    let result = run(&harness, &["job", "preview", "docs", "--json"]);
    assert_eq!(result.code, exit::USAGE);
    let hint = result.error()["hint"].as_str().unwrap_or_default().to_string();
    assert!(hint.contains("--dry-run"), "it must point at the nearest thing that works: {hint}");
}

// ---------------------------------------------------------------------------
// Confirmation
// ---------------------------------------------------------------------------

#[test]
fn a_destructive_command_under_no_input_fails_instead_of_prompting() {
    let harness = Harness::start("confirm");
    add_job(&harness, "docs", None);

    let result = run(&harness, &["job", "remove", "docs", "--json"]);
    assert_eq!(result.code, exit::USAGE, "a script must be told, not blocked");
    let error = result.error();
    assert!(error["message"].as_str().unwrap_or_default().contains("--no-input"));
    assert!(error["hint"].as_str().unwrap_or_default().contains("-y"));
    assert_eq!(harness.handler.calls("job.delete"), 0, "nothing may have been deleted");
}

#[test]
fn removing_a_destination_names_the_jobs_that_still_use_it() {
    let harness = Harness::start("dest-remove");
    add_destination(&harness, "local-ssd");
    add_job(&harness, "dev", Some("local-ssd"));

    let refused = run(&harness, &["destination", "remove", "local-ssd", "--json"]);
    assert_eq!(refused.code, exit::USAGE);
    let message = refused.error()["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("local-ssd"), "{message}");

    let removed = run(&harness, &["destination", "remove", "local-ssd", "-y"]);
    assert_eq!(removed.code, exit::OK, "{}", removed.stderr);
    assert!(removed.stdout.contains("Nothing stored there was deleted"));
}

// ---------------------------------------------------------------------------
// run
// ---------------------------------------------------------------------------

#[test]
fn run_without_wait_says_it_only_queued_the_work() {
    let harness = Harness::start("run-queue");
    add_job(&harness, "docs", None);
    let result = run(&harness, &["run", "docs"]);
    assert_eq!(result.code, exit::OK, "{}", result.stderr);
    assert_eq!(harness.handler.calls("job.run"), 1);
    assert!(
        result.stdout.contains("Not waiting"),
        "silence after `run` reads as \"it did nothing\":\n{}",
        result.stdout
    );
}

#[test]
fn a_dry_run_passes_the_flag_through_and_reports_the_note() {
    let harness = Harness::start("run-dry");
    add_job(&harness, "docs", None);
    let result = run(&harness, &["run", "docs", "--dry-run"]);
    assert_eq!(result.code, exit::OK);
    assert!(result.stdout.contains("nothing will be written"), "{}", result.stdout);
}

#[test]
fn a_destination_filter_on_run_is_refused_rather_than_silently_ignored() {
    // Backing up to a destination the user excluded is not a smaller problem
    // than not backing up at all.
    let harness = Harness::start("run-filter");
    add_destination(&harness, "local-ssd");
    add_job(&harness, "docs", Some("local-ssd"));
    let result = run(&harness, &["run", "docs", "-d", "local-ssd", "--json"]);
    assert_eq!(result.code, exit::USAGE);
    assert_eq!(harness.handler.calls("job.run"), 0);
    assert!(result.error()["message"].as_str().unwrap_or_default().contains("--destination"));
}

#[test]
fn run_all_with_no_enabled_jobs_says_so() {
    let harness = Harness::start("run-all-empty");
    let result = run(&harness, &["run", "--all", "--json"]);
    assert_eq!(result.code, exit::USAGE);
    assert!(result.error()["hint"].as_str().unwrap_or_default().contains("job enable"));
}

// ---------------------------------------------------------------------------
// stop, pause, resume
// ---------------------------------------------------------------------------

#[test]
fn stopping_a_job_that_is_not_running_is_a_success() {
    let harness = Harness::start("stop-idle");
    add_job(&harness, "docs", None);
    let result = run(&harness, &["stop", "docs"]);
    assert_eq!(result.code, exit::OK, "idempotence is the point of `stop`");
    assert!(result.stdout.contains("is not running"));
    assert_eq!(harness.handler.calls("job.stop"), 0);
}

#[test]
fn stop_all_is_forwarded_even_with_nothing_running() {
    let harness = Harness::start("stop-all");
    let result = run(&harness, &["stop", "--all"]);
    assert_eq!(result.code, exit::OK);
    assert_eq!(harness.handler.calls("job.stop_all"), 1);
    assert!(result.stdout.contains("Nothing was running"));
}

#[test]
fn pause_accepts_the_durations_the_help_promises_and_refuses_a_bare_number() {
    let harness = Harness::start("pause");
    let good = run(&harness, &["pause", "2h30m"]);
    assert_eq!(good.code, exit::OK, "{}", good.stderr);
    assert!(good.stdout.contains("paused until"), "{}", good.stdout);

    let bad = run(&harness, &["pause", "30", "--json"]);
    assert_eq!(bad.code, exit::USAGE);
    assert!(bad.error()["hint"].as_str().unwrap_or_default().contains("30m"));

    let indefinite = run(&harness, &["pause", "--until-resumed", "--reason", "on a plane"]);
    assert_eq!(indefinite.code, exit::OK);
    assert!(indefinite.stdout.contains("on a plane"));

    let resumed = run(&harness, &["resume"]);
    assert_eq!(resumed.code, exit::OK);
    assert!(resumed.stdout.contains("schedules again"));
}

// ---------------------------------------------------------------------------
// watch
// ---------------------------------------------------------------------------

#[test]
fn watch_emits_one_json_object_per_line() {
    let harness = Harness::start("watch");
    let publisher = std::sync::Arc::clone(&harness.handler);

    // Publish once the subscription exists. The handler counts subscriptions,
    // so this waits for the real thing rather than sleeping and hoping.
    std::thread::spawn(move || {
        for _ in 0..200 {
            if publisher.subscriber_count() > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        for n in 0..3 {
            publisher.publish(StreamItem::Event {
                event: Box::new(Event::info("job.started", format!("run {n} started"))),
            });
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    });

    let result = run(&harness, &["watch", "--limit", "3"]);
    assert_eq!(result.code, exit::OK);

    let lines: Vec<&str> = result.stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 3, "one object per line:\n{}", result.stdout);
    for line in &lines {
        let value: serde_json::Value =
            serde_json::from_str(line).unwrap_or_else(|e| panic!("`{line}` is not JSON: {e}"));
        assert_eq!(value["kind"], "event");
    }
    assert!(result.stderr.contains("Ctrl-C"), "the user must be told how to stop it");
}

#[test]
fn watch_with_json_stays_ndjson_and_gains_no_envelope() {
    // A stream is not a document. Appending `{"ok":true,"data":null}` after
    // the last event would hand `| jq` one line it cannot parse.
    let harness = Harness::start("watch-json");
    let publisher = std::sync::Arc::clone(&harness.handler);
    std::thread::spawn(move || {
        for _ in 0..200 {
            if publisher.subscriber_count() > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        publisher
            .publish(StreamItem::Event { event: Box::new(Event::info("job.started", "started")) });
    });

    let result = run(&harness, &["watch", "--limit", "1", "--json"]);
    assert_eq!(result.code, exit::OK);
    let lines: Vec<&str> = result.stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 1, "an envelope was appended to the stream:\n{}", result.stdout);
    let value: serde_json::Value = serde_json::from_str(lines[0]).expect("NDJSON");
    assert_eq!(value["kind"], "event");
    assert!(value.get("ok").is_none(), "a stream item must not be wrapped");
}

#[test]
fn watch_filters_by_kind_without_dropping_the_lag_marker() {
    let harness = Harness::start("watch-kind");
    let publisher = std::sync::Arc::clone(&harness.handler);
    std::thread::spawn(move || {
        for _ in 0..200 {
            if publisher.subscriber_count() > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        publisher.publish(StreamItem::Event {
            event: Box::new(Event::new(Severity::Info, "vault.unlocked", "unlocked")),
        });
        publisher.publish(StreamItem::Event {
            event: Box::new(Event::new(Severity::Error, "job.failed", "it failed")),
        });
    });

    let result = run(&harness, &["watch", "--kind", "job", "--limit", "1"]);
    assert_eq!(result.code, exit::OK);
    let lines: Vec<&str> = result.stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    assert_eq!(lines.len(), 1, "{}", result.stdout);
    assert!(lines[0].contains("job.failed"), "`--kind job` must match `job.failed`: {}", lines[0]);
}

// ---------------------------------------------------------------------------
// Failure classes
// ---------------------------------------------------------------------------

#[test]
fn a_locked_vault_exits_four() {
    let harness = Harness::start("locked");
    harness.handler.fail_with(Some(ErrorCode::Locked));
    let result = run(&harness, &["job", "list", "--json"]);
    assert_eq!(result.code, exit::LOCKED);
    let error = result.error();
    assert_eq!(error["code"], "locked");
    assert!(
        error["hint"].as_str().unwrap_or_default().contains("unlock"),
        "the fix must be in the message"
    );
}

#[test]
fn nothing_listening_is_exit_three_and_not_an_os_error() {
    let result = run_without_daemon(&["status", "--json"]);
    assert_eq!(result.code, exit::DAEMON_UNREACHABLE);
    let error = result.error();
    assert_eq!(error["code"], "daemon_unreachable");
    let message = error["message"].as_str().unwrap_or_default().to_string();
    assert!(!message.contains("os error"), "raw OS errors help nobody: {message}");
    assert!(error["hint"].as_str().unwrap_or_default().contains("superbackup daemon"));
}

#[test]
fn a_query_never_starts_a_daemon() {
    let result = run_without_daemon(&["job", "list"]);
    assert_eq!(result.code, exit::DAEMON_UNREACHABLE);
    assert!(
        !result.stderr.contains("Starting one in the background"),
        "a read-only query must not launch a background process"
    );
}

// ---------------------------------------------------------------------------
// destinations and providers
// ---------------------------------------------------------------------------

#[test]
fn a_destination_is_created_and_its_repository_with_it() {
    let harness = Harness::start("dest-add");
    let result = add_destination(&harness, "local-ssd");
    assert!(result.stdout.contains("Added local-ssd"), "{}", result.stdout);
    assert_eq!(harness.handler.calls("dest.create"), 1);
    assert_eq!(harness.handler.calls("dest.repo_create"), 1);

    let listed = run(&harness, &["destination", "list"]);
    assert!(listed.stdout.contains("Repository in a local folder"));
    assert!(listed.stderr.contains("destination test"), "say where the fresh answer lives");
}

#[test]
fn encryption_flags_are_meaningless_on_a_mirror_and_say_so() {
    let harness = Harness::start("mirror");
    let path = temp_path("mirror");
    let result = run(
        &harness,
        &[
            "destination",
            "add",
            "--mirror",
            &path,
            "--name",
            "usb",
            "--encryption",
            "AES256-GCM-HMAC-SHA256",
            "--json",
        ],
    );
    assert_eq!(result.code, exit::USAGE);
    assert!(result.error()["message"].as_str().unwrap_or_default().contains("folder mirror"));
}

#[test]
fn an_unknown_encryption_algorithm_lists_the_ones_that_exist() {
    let harness = Harness::start("enc");
    let path = temp_path("repo");
    let result =
        run(&harness, &["destination", "add", "--local", &path, "--encryption", "rot13", "--json"]);
    assert_eq!(result.code, exit::USAGE);
    assert!(result.error()["hint"].as_str().unwrap_or_default().contains("AES256"));
}

#[test]
fn testing_a_destination_reports_reachable_and_writable() {
    let harness = Harness::start("dest-test");
    add_destination(&harness, "local-ssd");
    let result = run(&harness, &["destination", "test", "local-ssd", "--json"]);
    assert_eq!(result.code, exit::OK);
    assert_eq!(result.data()["reachable"], true);
    assert_eq!(result.data()["writable"], true);
}

#[test]
fn maintenance_and_machines_report_what_the_protocol_cannot_do() {
    let harness = Harness::start("dest-gaps");
    add_destination(&harness, "local-ssd");
    for argv in [
        vec!["destination", "maintain", "local-ssd", "--json"],
        vec!["destination", "machines", "local-ssd", "--json"],
    ] {
        let result = run(&harness, &argv);
        assert_eq!(result.code, exit::USAGE, "{argv:?}");
        assert!(result.error()["message"]
            .as_str()
            .unwrap_or_default()
            .contains("running instance"));
    }
}

#[test]
fn provider_commands_never_print_a_secret() {
    let harness = Harness::start("provider");
    let listed = run(&harness, &["provider", "list"]);
    assert_eq!(listed.code, exit::OK);
    assert!(listed.stdout.contains("No storage providers yet"));
}

/// The daemon the tests talk to ends every sign-in as cancelled, which is
/// enough to check the two things that matter from this side: the address
/// reaches a script on stderr, and the secret that was read from the file is
/// printed nowhere.
#[test]
fn a_google_sign_in_shows_the_address_on_stderr_and_never_the_secret() {
    let harness = Harness::start("google-sign-in");
    let file = std::path::PathBuf::from(temp_path("client")).with_extension("json");
    std::fs::write(
        &file,
        r#"{"installed":{"client_id":"482913057746-example0only.apps.googleusercontent.com",
            "client_secret":"GOCSPX-ExampleOnlyNotReal_0123456789",
            "redirect_uris":["http://localhost"]}}"#,
    )
    .expect("write the client file");
    let result = run(
        &harness,
        &["provider", "google-sign-in", "--client-file", &file.display().to_string(), "--json"],
    );
    let _ = std::fs::remove_file(&file);

    assert_eq!(result.code, exit::CANCELLED, "{}{}", result.stdout, result.stderr);
    assert!(result.stderr.contains("http://127.0.0.1:9/"), "{}", result.stderr);
    for stream in [&result.stdout, &result.stderr] {
        assert!(!stream.contains("GOCSPX-"), "the client secret was printed: {stream}");
    }
}

#[test]
fn a_google_sign_in_with_no_client_says_how_to_name_one() {
    let harness = Harness::start("google-no-client");
    let result = run(&harness, &["provider", "google-sign-in"]);
    assert_eq!(result.code, exit::USAGE);
    assert!(result.stderr.contains("--client-file"), "{}", result.stderr);
}

/// A web client's file is the commonest wrong download, and it is refused
/// here rather than after a round trip through Google.
#[test]
fn a_google_client_file_for_a_web_application_is_refused_before_anything_is_sent() {
    let harness = Harness::start("google-web-client");
    let file = std::path::PathBuf::from(temp_path("web-client")).with_extension("json");
    std::fs::write(
        &file,
        r#"{"web":{"client_id":"1-x.apps.googleusercontent.com","client_secret":"GOCSPX-ExampleOnlyNotReal_0123456789"}}"#,
    )
    .expect("write the client file");
    let result = run(
        &harness,
        &["provider", "google-sign-in", "--client-file", &file.display().to_string()],
    );
    let _ = std::fs::remove_file(&file);
    assert_eq!(result.code, exit::USAGE);
    assert!(result.stderr.contains("Desktop app"), "{}", result.stderr);
    assert!(!result.stderr.contains("GOCSPX-"));
}

#[test]
fn project_commands_say_exactly_what_is_missing() {
    let harness = Harness::start("project");
    let result = run(&harness, &["project", "list", "--json"]);
    assert_eq!(result.code, exit::USAGE);
    let message = result.error()["message"].as_str().unwrap_or_default().to_string();
    assert!(message.contains("project"), "{message}");
}

// ---------------------------------------------------------------------------
// vault
// ---------------------------------------------------------------------------

#[test]
fn unlock_reads_a_passphrase_from_a_file_and_never_from_argv() {
    let harness = Harness::start("unlock");
    let dir = std::env::temp_dir().join(format!("sb-unlock-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let file = dir.join("pp");
    std::fs::write(&file, b"correct horse battery staple\n").expect("write");

    let result =
        run(&harness, &["unlock", "--passphrase-file", &file.display().to_string(), "--json"]);
    assert_eq!(result.code, exit::OK, "{}{}", result.stdout, result.stderr);
    assert_eq!(result.data()["unlocked"], true);
    assert_eq!(harness.handler.calls("vault.unlock"), 1);
    // The passphrase must not appear in anything the program emitted.
    assert!(!result.stdout.contains("correct horse"));
    assert!(!result.stderr.contains("correct horse"));

    let locked = run(&harness, &["lock"]);
    assert_eq!(locked.code, exit::OK);
    assert!(locked.stdout.contains("will not run until you unlock"));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn there_is_no_way_to_pass_a_passphrase_on_the_command_line() {
    use clap::Parser;
    // A companion to the parser-level test in `args.rs`: these are the shapes
    // somebody would actually try if they wanted to reintroduce the capability.
    for argv in [
        vec!["superbackup", "unlock", "--passphrase", "hunter2"],
        vec!["superbackup", "unlock", "-p", "hunter2"],
        vec!["superbackup", "init", "--passphrase", "hunter2"],
        vec!["superbackup", "change-passphrase", "--passphrase", "hunter2"],
    ] {
        assert!(crate::cli::Cli::try_parse_from(&argv).is_err(), "{argv:?} must not be accepted");
    }
}

#[test]
fn a_passphrase_is_needed_and_no_input_refuses_to_ask() {
    let harness = Harness::start("unlock-noinput");
    let result = run(&harness, &["unlock", "--json"]);
    assert_eq!(result.code, exit::USAGE);
    assert!(result.error()["hint"].as_str().unwrap_or_default().contains("--passphrase-file"));
    assert_eq!(harness.handler.calls("vault.unlock"), 0, "nothing may be sent");
}

// ---------------------------------------------------------------------------
// snapshots, browse, restore
// ---------------------------------------------------------------------------

#[test]
fn snapshots_for_a_job_with_only_a_mirror_explains_why_there_are_none() {
    let harness = Harness::start("snapshots-mirror");
    let path = temp_path("mirror");
    let added = run(&harness, &["destination", "add", "--mirror", &path, "--name", "usb"]);
    assert_eq!(added.code, exit::OK, "{}", added.stderr);
    add_job(&harness, "docs", Some("usb"));

    let result = run(&harness, &["snapshots", "docs", "--json"]);
    assert_eq!(result.code, exit::USAGE);
    assert!(result.error()["message"].as_str().unwrap_or_default().contains("no repository"));
}

#[test]
fn snapshots_lists_nothing_without_pretending_it_failed() {
    let harness = Harness::start("snapshots-empty");
    add_destination(&harness, "local-ssd");
    add_job(&harness, "docs", Some("local-ssd"));
    let result = run(&harness, &["snapshots", "docs"]);
    assert_eq!(result.code, exit::OK);
    assert!(result.stdout.contains("no snapshots yet"), "{}", result.stdout);
}

#[test]
fn a_time_that_cannot_be_parsed_stops_the_restore_before_anything_is_written() {
    let harness = Harness::start("restore-at");
    add_destination(&harness, "local-ssd");
    add_job(&harness, "docs", Some("local-ssd"));
    let target = temp_path("restore");
    let result =
        run(&harness, &["restore", "docs", "--to", &target, "--at", "last tuesday", "--json"]);
    assert_eq!(result.code, exit::USAGE);
    assert_eq!(harness.handler.calls("snapshot.restore"), 0);
    assert!(result.error()["hint"].as_str().unwrap_or_default().contains("3 days ago"));
}

#[test]
fn browsing_needs_a_snapshot_and_says_so_when_there_is_none() {
    let harness = Harness::start("browse");
    add_destination(&harness, "local-ssd");
    add_job(&harness, "docs", Some("local-ssd"));
    let result = run(&harness, &["browse", "docs", "--json"]);
    assert_eq!(result.code, exit::USAGE);
    assert!(result.error()["message"].as_str().unwrap_or_default().contains("no snapshots"));
}

// ---------------------------------------------------------------------------
// config
// ---------------------------------------------------------------------------

#[test]
fn a_setting_can_be_read_and_written_by_its_dotted_name() {
    let harness = Harness::start("config");
    let read = run(&harness, &["config", "get", "auto_lock_minutes"]);
    assert_eq!(read.code, exit::OK, "{}", read.stderr);
    assert_eq!(read.stdout.trim(), "30");

    let written = run(&harness, &["config", "set", "auto_lock_minutes", "60"]);
    assert_eq!(written.code, exit::OK, "{}", written.stderr);
    assert!(written.stdout.contains("30 -> 60"), "{}", written.stdout);

    let nested = run(&harness, &["config", "get", "bandwidth.upload_kbps", "--json"]);
    assert_eq!(nested.code, exit::OK);
    assert_eq!(nested.data(), serde_json::Value::Null);
}

#[test]
fn an_unknown_setting_suggests_the_ones_that_exist() {
    let harness = Harness::start("config-unknown");
    let result = run(&harness, &["config", "get", "auto_lock", "--json"]);
    assert_eq!(result.code, exit::USAGE);
    assert!(result.error()["hint"].as_str().unwrap_or_default().contains("auto_lock_minutes"));
}

#[test]
fn a_setting_of_the_wrong_type_is_rejected_here_not_by_the_daemon() {
    let harness = Harness::start("config-type");
    let result = run(&harness, &["config", "set", "auto_lock_minutes", "never", "--json"]);
    assert_eq!(result.code, exit::USAGE);
    assert_eq!(harness.handler.calls("settings.update"), 0);
    assert!(result.error()["message"].as_str().unwrap_or_default().contains("auto_lock_minutes"));
}

#[test]
fn config_show_lists_settings_by_the_keys_config_set_accepts() {
    let harness = Harness::start("config-show");
    let result = run(&harness, &["config", "show"]);
    assert_eq!(result.code, exit::OK);
    assert!(result.stdout.contains("auto_lock_minutes"));
    assert!(result.stdout.contains("bandwidth.upload_kbps"), "nested keys must be dotted");
    assert!(result.stdout.contains("Secrets are held in the vault"));
}

#[test]
fn config_validate_passes_on_an_empty_configuration() {
    let harness = Harness::start("config-validate");
    let result = run(&harness, &["config", "validate"]);
    assert_eq!(result.code, exit::OK, "{}{}", result.stdout, result.stderr);
    assert!(result.stdout.contains("valid"));
}

// ---------------------------------------------------------------------------
// doctor
// ---------------------------------------------------------------------------

#[test]
fn doctor_diagnoses_a_missing_daemon_and_exits_nonzero() {
    // The moment doctor matters most is the moment nothing is running, so it
    // must not simply fail to connect and give up.
    let result = run_without_daemon(&["doctor", "--json"]);
    assert_eq!(result.code, exit::FAILED, "a failed check is a negative answer, not a crash");
    assert_clean_json(&result);
    let data = result.data();
    assert_eq!(data["ok"], false);

    let checks = data["checks"].as_array().cloned().unwrap_or_default();
    let ids: Vec<&str> = checks.iter().filter_map(|c| c["id"].as_str()).collect();
    for expected in [
        "daemon.reachable",
        "paths.present",
        "kopia.present",
        "vault.present",
        "disk.space",
        "autostart.state",
        "service.state",
    ] {
        assert!(ids.contains(&expected), "`{expected}` is missing from {ids:?}");
    }
    let daemon_check =
        checks.iter().find(|c| c["id"] == "daemon.reachable").cloned().unwrap_or_default();
    assert_eq!(daemon_check["status"], "fail");
    assert!(!data["limitations"].as_array().cloned().unwrap_or_default().is_empty());
}

#[test]
fn doctor_passes_when_everything_it_can_check_is_fine() {
    let harness = Harness::start("doctor-ok");
    let result = run(&harness, &["doctor", "--json"]);
    // kopia may genuinely be absent on a build machine, so the overall verdict
    // is not asserted; what must hold is that the daemon check passed and the
    // envelope is well formed.
    assert_clean_json(&result);
    let checks = result.data()["checks"].as_array().cloned().unwrap_or_default();
    let daemon_check =
        checks.iter().find(|c| c["id"] == "daemon.reachable").cloned().unwrap_or_default();
    assert_eq!(daemon_check["status"], "pass");
    assert_eq!(harness.handler.calls("doctor"), 1, "the daemon's own checks must be merged in");
}

#[test]
fn doctor_fix_creates_the_missing_directories_and_says_which() {
    let result = run_without_daemon(&["doctor", "--fix"]);
    assert!(result.stdout.contains("Fixed"), "{}", result.stdout);
    assert!(result.stdout.contains("paths.present"), "it must say exactly what it did");
}

#[test]
fn doctor_skips_destination_checks_unless_asked() {
    let harness = Harness::start("doctor-dests");
    add_destination(&harness, "local-ssd");
    let quiet = run(&harness, &["doctor", "--json"]);
    assert_eq!(harness.handler.calls("dest.test"), 0, "a plain doctor makes no network requests");
    let checks = quiet.data()["checks"].as_array().cloned().unwrap_or_default();
    let skipped = checks.iter().find(|c| c["id"] == "dest.reachable").cloned().unwrap_or_default();
    assert_eq!(skipped["status"], "skipped");

    let thorough = run(&harness, &["doctor", "--check-destinations", "--json"]);
    assert_eq!(harness.handler.calls("dest.test"), 1);
    let checks = thorough.data()["checks"].as_array().cloned().unwrap_or_default();
    assert!(checks.iter().any(|c| c["id"] == "dest.reachable:local-ssd"));
}

// ---------------------------------------------------------------------------
// Cross-cutting
// ---------------------------------------------------------------------------

#[test]
fn every_command_that_answers_in_json_emits_exactly_one_document() {
    let harness = Harness::start("json-sweep");
    add_destination(&harness, "local-ssd");
    add_job(&harness, "docs", Some("local-ssd"));

    for argv in [
        vec!["status", "--json"],
        vec!["job", "list", "--json"],
        vec!["job", "show", "docs", "--json"],
        vec!["destination", "list", "--json"],
        vec!["destination", "show", "local-ssd", "--json"],
        vec!["destination", "test", "local-ssd", "--json"],
        vec!["destination", "stats", "local-ssd", "--json"],
        vec!["provider", "list", "--json"],
        vec!["snapshots", "docs", "--json"],
        vec!["config", "show", "--json"],
        vec!["config", "validate", "--json"],
        vec!["autostart", "status", "--json"],
        vec!["service", "status", "--json"],
        vec!["doctor", "--json"],
        vec!["remote", "status", "--json"],
        vec!["remote", "diff", "--json"],
        vec!["run", "docs", "--json"],
        vec!["stop", "--all", "--json"],
        vec!["pause", "1h", "--json"],
        vec!["resume", "--json"],
    ] {
        let result = run(&harness, &argv);
        assert_clean_json(&result);
        assert!(
            result.stdout.starts_with('{'),
            "{argv:?} put something before the document:\n{}",
            result.stdout
        );
    }
}

#[test]
fn quiet_silences_the_narration_but_never_the_error() {
    let harness = Harness::start("quiet");
    add_job(&harness, "docs", None);

    let listed = run(&harness, &["job", "list", "--quiet"]);
    assert_eq!(listed.code, exit::OK);
    assert_eq!(listed.stdout, "", "--quiet must produce nothing on stdout");

    let failed = run(&harness, &["job", "show", "nope", "--quiet"]);
    assert_eq!(failed.code, exit::USAGE);
    assert!(failed.stderr.contains("nope"), "errors survive --quiet");
}

/// Columns start at the same offset on every line, header included.
///
/// A golden test on the exact text would rot every time a word changed; this
/// asserts the property that actually matters and that silently decays — that
/// the table is a table.
fn assert_columns_line_up(text: &str, header_word: &str) {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines
        .iter()
        .position(|l| l.contains(header_word))
        .unwrap_or_else(|| panic!("no header containing `{header_word}` in:\n{text}"));

    // Column starts are the character offsets that follow a two-space gap.
    let offsets = |line: &str| -> Vec<usize> {
        let chars: Vec<char> = line.chars().collect();
        let mut out = vec![0usize];
        let mut i = 0;
        while i + 2 < chars.len() {
            if chars[i] == ' ' && chars[i + 1] == ' ' && chars[i + 2] != ' ' {
                out.push(i + 2);
            }
            i += 1;
        }
        out
    };

    let header = offsets(lines[start]);
    for line in lines.iter().skip(start + 1) {
        if line.trim().is_empty() {
            break;
        }
        let row = offsets(line);
        // Right-aligned cells push their start rightwards, so the assertion is
        // containment: every row boundary must be one the header declared, or
        // sit inside a column rather than straddling two.
        assert!(
            row.iter().all(|o| header.iter().any(|h| h <= o)),
            "row `{line}` does not line up with header `{}`",
            lines[start]
        );
        assert!(
            row.len() <= header.len(),
            "row `{line}` has more columns than the header `{}`",
            lines[start]
        );
    }
}

#[test]
fn a_job_list_stays_a_table_when_a_name_is_long_and_a_value_is_missing() {
    let harness = Harness::start("alignment");
    add_destination(&harness, "local-ssd");
    add_job(&harness, "a", Some("local-ssd"));
    add_job(&harness, "a-very-long-job-name-that-would-wreck-a-naive-table", None);

    let result = run(&harness, &["job", "list"]);
    assert_eq!(result.code, exit::OK, "{}", result.stderr);
    assert_columns_line_up(&result.stdout, "JOB");
    // A job with no destination still occupies its column rather than
    // collapsing the row.
    assert!(result.stdout.contains(crate::cli::format::MISSING));
}

#[test]
fn a_narrow_terminal_never_wraps_a_row() {
    let harness = Harness::start("narrow");
    add_destination(&harness, "local-ssd");
    add_job(&harness, "a-very-long-job-name-indeed-yes-really", Some("local-ssd"));

    let (mut ctx, captured) = harness.ctx(false);
    ctx.ui.width = 60;
    let command = {
        use clap::Parser;
        crate::cli::Cli::try_parse_from(["superbackup", "job", "list"])
            .ok()
            .and_then(|c| c.command)
            .unwrap_or_else(|| panic!("`job list` must parse"))
    };
    let outcome = super::dispatch(&mut ctx, command).expect("job list");
    ctx.ui.finish(&outcome);

    for line in captured.stdout().lines() {
        assert!(
            line.chars().count() <= 60,
            "a {}-column line overflows a 60-column terminal: {line}",
            line.chars().count()
        );
    }
}

#[test]
fn human_output_carries_no_escape_sequences_when_colour_is_off() {
    let harness = Harness::start("no-colour");
    add_job(&harness, "docs", None);
    let result = run(&harness, &["status"]);
    assert!(!result.stdout.contains('\u{1b}'), "a pipe must get plain text");
}

// ---------------------------------------------------------------------------
// containers and wsl
// ---------------------------------------------------------------------------

use superbackup_core::ipc::testing::{MOCK_CONTAINER, MOCK_ENGINE, MOCK_STOPPED_CONTAINER};

#[test]
fn containers_are_listed_with_the_id_a_later_command_needs() {
    let harness = Harness::start("ct-list");

    let result = run(&harness, &["containers", "list"]);
    assert_eq!(result.code, exit::OK, "{}", result.stderr);
    // The short id is the first thing on the row, because it is what `stop`
    // and `logs` take.
    assert!(result.stdout.contains(&MOCK_CONTAINER[..12]), "{}", result.stdout);
    assert!(!result.stdout.contains(MOCK_CONTAINER), "the table shows the short id");
    for expected in ["shop-db-1", "postgres:16", "running", "shop", "127.0.0.1:5432"] {
        assert!(result.stdout.contains(expected), "missing {expected}:\n{}", result.stdout);
    }
    assert!(result.stdout.contains("scratch"), "stopped containers are listed too");

    let running = run(&harness, &["containers", "ls", "--running"]);
    assert!(running.stdout.contains("shop-db-1"));
    assert!(!running.stdout.contains("scratch"), "{}", running.stdout);

    let none = run(&harness, &["containers", "list", "--project", "nothing-is-called-this"]);
    assert_eq!(none.code, exit::OK);
    assert!(none.stdout.contains("No container matches"), "{}", none.stdout);

    let json = run(&harness, &["containers", "list", "--json"]);
    assert_clean_json(&json);
    let data = json.data();
    assert_eq!(data["engine"], MOCK_ENGINE);
    assert_eq!(data["containers"][0]["id"], MOCK_CONTAINER, "JSON carries the whole id");
    assert_eq!(data["projects"][0]["name"], "shop");
}

#[test]
fn every_container_listing_has_a_table_and_a_document() {
    let harness = Harness::start("ct-all");
    for (argv, in_the_table, in_the_document) in [
        (vec!["containers", "engines"], "mock", "engines"),
        (vec!["containers", "projects"], "shop", "projects"),
        (vec!["containers", "volumes"], "shop_db", "volumes"),
        (vec!["containers", "images"], "postgres:16", "images"),
        (vec!["containers", "networks"], "shop_default", "networks"),
        (vec!["containers", "sizes"], "shop_db", "sizes"),
        (vec!["wsl", "list"], "Ubuntu", "distros"),
    ] {
        let human = run(&harness, &argv);
        assert_eq!(human.code, exit::OK, "{argv:?}: {}", human.stderr);
        assert!(human.stdout.contains(in_the_table), "{argv:?}:\n{}", human.stdout);
        assert!(!human.stdout.contains('\u{1b}'), "{argv:?} wrote an escape to a pipe");

        let mut with_json = argv.clone();
        with_json.push("--json");
        let json = run(&harness, &with_json);
        assert_clean_json(&json);
        assert!(
            json.data().get(in_the_document).is_some(),
            "{argv:?} --json has no `{in_the_document}`: {}",
            json.stdout
        );
    }

    // The engine that is not running is in the list, and says so.
    let engines = run(&harness, &["containers", "engines"]);
    assert!(engines.stdout.contains("not running"), "{}", engines.stdout);
    // An engine is chosen by name and the choice is passed through.
    let chosen = run(&harness, &["containers", "volumes", "--engine", "mock", "--json"]);
    assert_eq!(chosen.data()["engine"], "mock");
}

#[test]
fn inspecting_a_container_shows_names_and_keys_and_says_why_no_values() {
    let harness = Harness::start("ct-inspect");
    let result = run(&harness, &["containers", "inspect", MOCK_CONTAINER]);
    assert_eq!(result.code, exit::OK, "{}", result.stderr);
    assert!(result.stdout.contains("shop-db-1"));
    assert!(result.stdout.contains("POSTGRES_PASSWORD"), "{}", result.stdout);
    assert!(result.stdout.contains("looks like a secret"), "{}", result.stdout);
    assert!(result.stdout.contains("Environment (names only)"));
    assert!(result.stderr.contains("never read out of the engine"), "{}", result.stderr);

    let json = run(&harness, &["containers", "inspect", MOCK_CONTAINER, "--json"]);
    assert_clean_json(&json);
    let env = &json.data()["container"]["env"];
    assert!(env.is_array());
    for variable in env.as_array().expect("an array") {
        let keys: Vec<&String> = variable.as_object().expect("an object").keys().collect();
        assert_eq!(keys, ["name", "secret_like"], "a variable is a name and a flag: {variable}");
    }
}

#[test]
fn a_container_is_stopped_started_and_restarted_by_id() {
    let harness = Harness::start("ct-life");

    let stopped = run(&harness, &["containers", "stop", MOCK_CONTAINER]);
    assert_eq!(stopped.code, exit::OK, "{}", stopped.stderr);
    assert!(stopped.stdout.contains("Stopped shop-db-1"), "{}", stopped.stdout);
    assert!(stopped.stdout.contains(&MOCK_CONTAINER[..12]));

    // Already in the state that was asked for: said, and not an error.
    let again = run(&harness, &["containers", "stop", MOCK_STOPPED_CONTAINER]);
    assert_eq!(again.code, exit::OK);
    assert!(again.stdout.contains("scratch") && again.stdout.contains("was not running"));
    let already = run(&harness, &["containers", "start", &MOCK_CONTAINER[..12]]);
    assert_eq!(already.code, exit::OK);
    assert!(already.stdout.contains("was already running"), "{}", already.stdout);

    let started = run(&harness, &["containers", "start", MOCK_STOPPED_CONTAINER, "--json"]);
    assert_clean_json(&started);
    let data = started.data();
    assert_eq!(data["action"], "start");
    assert_eq!(data["changed"], true);
    assert_eq!(data["id"], MOCK_STOPPED_CONTAINER);

    let restarted =
        run(&harness, &["containers", "restart", MOCK_CONTAINER, "--grace", "5", "--json"]);
    assert_eq!(restarted.data()["action"], "restart");

    assert_eq!(harness.handler.calls("containers.stop"), 2);
    assert_eq!(harness.handler.calls("containers.start"), 2);
    assert_eq!(harness.handler.calls("containers.restart"), 1);
}

#[test]
fn a_name_a_pattern_or_all_never_reaches_the_daemon() {
    let harness = Harness::start("ct-refuse");
    for verb in ["start", "stop", "restart", "logs", "inspect", "terminal"] {
        for not_an_id in ["shop-db-1", "all", "*", "shop-*", "1111", "--all"] {
            // `--all` is not a flag these commands have, so the parser is
            // what refuses it; everything else parses and is refused as a
            // value.
            let argv = ["superbackup", "containers", verb, not_an_id];
            let parsed = {
                use clap::Parser;
                crate::cli::Cli::try_parse_from(argv)
            };
            if not_an_id.starts_with("--") {
                assert!(parsed.is_err(), "`containers {verb} {not_an_id}` must not parse");
                continue;
            }
            let result = run(&harness, &["containers", verb, not_an_id]);
            assert_eq!(result.code, exit::USAGE, "`containers {verb} {not_an_id}`");
            assert!(result.stderr.contains("not a container id"), "{}", result.stderr);
            assert!(result.stderr.contains("containers list"), "it says where ids come from");
        }
    }
    // Two ids are one too many, and the parser says so.
    {
        use clap::Parser;
        let two = crate::cli::Cli::try_parse_from([
            "superbackup",
            "containers",
            "stop",
            MOCK_CONTAINER,
            MOCK_STOPPED_CONTAINER,
        ]);
        assert!(two.is_err(), "`containers stop` takes exactly one id");
    }
    let calls = harness.handler.all_calls();
    assert!(
        !calls.keys().any(|command| command.starts_with("containers.")),
        "nothing was asked of the daemon: {calls:?}"
    );

    // An id nothing has is the daemon's to refuse, and it does.
    let unknown = "9".repeat(64);
    let result = run(&harness, &["containers", "stop", &unknown]);
    assert_eq!(result.code, exit::USAGE, "{}", result.stderr);
}

#[test]
fn a_log_is_printed_as_text_whatever_the_container_wrote() {
    let harness = Harness::start("ct-logs");

    let result = run(&harness, &["containers", "logs", MOCK_CONTAINER]);
    assert_eq!(result.code, exit::OK, "{}", result.stderr);
    assert!(result.stdout.contains("ready to accept connections"));
    // The container printed a colour escape. What reaches the terminal is
    // the text of it and not the escape.
    assert!(result.stdout.contains("slow checkpoint"));
    assert!(!result.stdout.contains('\u{1b}'), "an escape from a container reached the terminal");

    let stamped = run(&harness, &["containers", "logs", MOCK_CONTAINER, "--timestamps"]);
    assert!(stamped.stdout.contains("2026-12-10T09:15:02"), "{}", stamped.stdout);

    let last = run(&harness, &["containers", "logs", MOCK_CONTAINER, "-n", "1"]);
    assert_eq!(last.stdout.lines().count(), 1, "{}", last.stdout);
    assert!(last.stderr.contains("cut to fit"), "{}", last.stderr);

    // As data the escape is kept, escaped, for whoever wants the bytes.
    let json = run(&harness, &["containers", "logs", MOCK_CONTAINER, "--json"]);
    assert_clean_json(&json);
    let lines = &json.data()["lines"];
    assert_eq!(lines[1]["stream"], "stderr");
    assert!(lines[1]["text"].as_str().unwrap_or_default().contains('\u{1b}'));
}

#[test]
fn a_terminal_command_is_printed_one_argument_to_a_line_and_not_run() {
    let harness = Harness::start("ct-term");

    let result = run(&harness, &["containers", "terminal", MOCK_CONTAINER]);
    assert_eq!(result.code, exit::OK, "{}", result.stderr);
    let lines: Vec<&str> = result.stdout.lines().collect();
    assert_eq!(lines, ["docker", "--context", "mock", "exec", "-it", MOCK_CONTAINER, "sh"]);
    assert!(result.stderr.contains("no shell in between"), "{}", result.stderr);

    let json = run(&harness, &["containers", "terminal", MOCK_CONTAINER, "--json"]);
    assert_clean_json(&json);
    assert_eq!(json.data()["argv"][0], "docker");
    assert_eq!(json.data()["argv"][5], MOCK_CONTAINER);

    let distro = run(&harness, &["wsl", "terminal", "Ubuntu", "--user", "ada", "--json"]);
    assert_clean_json(&distro);
    let argv: Vec<String> = distro.data()["argv"]
        .as_array()
        .expect("an array")
        .iter()
        .filter_map(|a| a.as_str().map(str::to_string))
        .collect();
    assert_eq!(argv, ["wsl.exe", "-d", "Ubuntu", "-u", "ada", "--cd", "~"]);
}

#[test]
fn wsl_distributions_are_listed_and_there_is_nothing_to_do_to_them() {
    let harness = Harness::start("wsl-list");
    let result = run(&harness, &["wsl", "list"]);
    assert_eq!(result.code, exit::OK, "{}", result.stderr);
    for expected in ["Ubuntu", "running", "docker-desktop", "stopped", "belongs to Docker Desktop"]
    {
        assert!(result.stdout.contains(expected), "missing {expected}:\n{}", result.stdout);
    }
    assert!(result.stderr.contains("WSL 2.6.2"), "{}", result.stderr);

    // The whole family is five commands, and one of them changes something:
    // `restore`, which imports a backup. Backing a distribution up is a job,
    // made with `job add --wsl`. There is no command that unregisters,
    // exports or stops a distribution on its own.
    use clap::CommandFactory;
    let command = crate::cli::Cli::command();
    let wsl = command.find_subcommand("wsl").expect("the wsl family");
    let mut verbs: Vec<&str> = wsl.get_subcommands().map(|c| c.get_name()).collect();
    verbs.sort_unstable();
    assert_eq!(verbs, ["list", "plan", "restore", "restore-plan", "terminal"]);
    let containers = command.find_subcommand("containers").expect("the containers family");
    for forbidden in [
        "rm",
        "remove",
        "prune",
        "kill",
        "exec",
        "pull",
        "pause",
        "unregister",
        "export",
        "import",
        "terminate",
        "shutdown",
    ] {
        assert!(
            containers.find_subcommand(forbidden).is_none()
                && wsl.find_subcommand(forbidden).is_none(),
            "`{forbidden}` is not something this release does"
        );
    }
}

// ---------------------------------------------------------------------------
// Backing up containers and a WSL distribution
// ---------------------------------------------------------------------------

/// The whole path from a terminal: make the job, ask what it would stop,
/// read it back. Running and watching it are `run` and `watch`, which do not
/// care what a job backs up.
#[test]
fn a_containers_job_is_made_shown_and_planned_from_a_terminal() {
    let harness = Harness::start("ct-job");
    add_destination(&harness, "local-ssd");

    let made = run(
        &harness,
        &[
            "job",
            "add",
            "--name",
            "shop",
            "--compose-project",
            "shop",
            "--container",
            "scratch",
            "--images",
            "reference",
            "--stop-timeout",
            "45",
            "-d",
            "local-ssd",
        ],
    );
    assert_eq!(made.code, exit::OK, "{}{}", made.stdout, made.stderr);
    assert!(made.stdout.contains("Created shop."), "{}", made.stdout);
    assert!(made.stdout.contains("project shop, scratch on mock"), "{}", made.stdout);
    assert!(made.stdout.contains("Writes to     local-ssd"), "{}", made.stdout);
    // The next thing to do is said, because it is the thing to do before a
    // job that stops a database is left to a schedule.
    assert!(made.stderr.contains("superbackup containers plan shop"), "{}", made.stderr);

    let json = run(&harness, &["job", "show", "shop", "--json"]);
    assert_clean_json(&json);
    let job = json.data();
    assert_eq!(job["content"], "containers");
    assert_eq!(job["sources"], serde_json::json!([]));
    // The engine is stored by the address the daemon found it at.
    assert_eq!(job["containers"]["engine"]["endpoint"], MOCK_ENGINE);
    assert_eq!(job["containers"]["engine"]["context"], "mock");
    assert_eq!(
        job["containers"]["select"],
        serde_json::json!([{ "compose_project": "shop" }, { "container": "scratch" }])
    );
    assert_eq!(job["containers"]["images"], "reference_only");
    assert_eq!(job["containers"]["stop_timeout_secs"], 45);
    // What was not said comes from Settings.
    assert_eq!(job["containers"]["consistency"], "stop");
    assert_eq!(job["containers"]["volumes"], "all");
    // A folder template's exclusions mean nothing here and are not stored.
    assert_eq!(job["exclusions"]["presets"], serde_json::json!([]));

    let shown = run(&harness, &["job", "show", "shop"]);
    assert_eq!(shown.code, exit::OK, "{}", shown.stderr);
    for expected in [
        "project shop, scratch",
        MOCK_ENGINE,
        "every named volume the chosen containers use",
        "name and digest only",
        "stopped, then started again",
        "45 seconds",
        "superbackup containers plan shop",
    ] {
        assert!(shown.stdout.contains(expected), "missing {expected}:\n{}", shown.stdout);
    }
    let listed = run(&harness, &["job", "list"]);
    assert!(listed.stdout.contains("Containers"), "{}", listed.stdout);

    let plan = run(&harness, &["containers", "plan", "shop"]);
    assert_eq!(plan.code, exit::OK, "{}", plan.stderr);
    for expected in [
        "shop on Docker Desktop",
        "Nothing has been changed",
        "between 5s and 36s",
        "shop-db-1",
        "stopped (up to 30 s to exit), then started again",
        "shop_db",
        "50.3 MB",
        "nothing writes to it",
        "postgres:16",
        "name and digest",
        "1. Stop shop-db-1",
        "3. Start shop-db-1 again",
    ] {
        assert!(plan.stdout.contains(expected), "missing {expected}:\n{}", plan.stdout);
    }
    assert!(plan.stderr.contains("PostgreSQL database"), "the note: {}", plan.stderr);

    let plan = run(&harness, &["containers", "plan", "shop", "--json"]);
    assert_clean_json(&plan);
    let data = plan.data();
    assert_eq!(data["containers"][0]["action"], "stop");
    assert_eq!(data["containers"][0]["order"], 1);
    assert_eq!(data["downtime_low_secs"], 5);
    assert_eq!(data["downtime_high_secs"], 36);
    assert_eq!(data["steps"][0]["kind"], "stop");
    assert!(data["refusal"].is_null());

    // Changing it says what changed, in the words `show` uses.
    let edited = run(
        &harness,
        &[
            "job",
            "edit",
            "shop",
            "--remove-container",
            "scratch",
            "--add-compose-project",
            "blog",
            "--volumes",
            "none",
        ],
    );
    assert_eq!(edited.code, exit::OK, "{}", edited.stderr);
    assert!(edited.stdout.contains("removed container scratch"), "{}", edited.stdout);
    assert!(edited.stdout.contains("added Compose project blog"), "{}", edited.stdout);
    assert!(edited.stdout.contains("volumes: none"), "{}", edited.stdout);
    let job = run(&harness, &["job", "show", "shop", "--json"]).data();
    assert_eq!(
        job["containers"]["select"],
        serde_json::json!([{ "compose_project": "shop" }, { "compose_project": "blog" }])
    );
    assert_eq!(job["containers"]["volumes"], "none");

    let gone = run(&harness, &["job", "edit", "shop", "--remove-container", "never-there"]);
    assert_eq!(gone.code, exit::USAGE);
    assert!(gone.stderr.contains("It selects: project shop, project blog"), "{}", gone.stderr);
}

#[test]
fn a_wsl_job_is_made_shown_and_planned_from_a_terminal() {
    let harness = Harness::start("wsl-job");
    add_destination(&harness, "local-ssd");

    let made = run(
        &harness,
        &[
            "job",
            "add",
            "--name",
            "ubuntu",
            "--wsl",
            "Ubuntu",
            "--when-running",
            "skip",
            "-d",
            "local-ssd",
        ],
    );
    assert_eq!(made.code, exit::OK, "{}{}", made.stdout, made.stderr);
    assert!(made.stdout.contains("the WSL distribution Ubuntu, whole"), "{}", made.stdout);
    // Said when the job is made, not discovered at two in the morning.
    assert!(made.stderr.contains("stops it and everything running in it"), "{}", made.stderr);
    assert!(made.stderr.contains("superbackup wsl plan ubuntu"), "{}", made.stderr);

    let job = run(&harness, &["job", "show", "ubuntu", "--json"]).data();
    assert_eq!(job["content"], "wsl");
    assert_eq!(job["wsl"]["distro"], "Ubuntu");
    assert_eq!(job["wsl"]["when_running"], "skip");
    assert_eq!(job["wsl"]["start_again"], true);

    let shown = run(&harness, &["job", "show", "ubuntu"]);
    for expected in ["Ubuntu", "if it is running: skip the run", "started again after the export"] {
        assert!(shown.stdout.contains(expected), "missing {expected}:\n{}", shown.stdout);
    }

    let plan = run(&harness, &["wsl", "plan", "ubuntu"]);
    assert_eq!(plan.code, exit::OK, "{}", plan.stderr);
    for expected in [
        "the WSL distribution Ubuntu",
        "Nothing has been changed",
        "running - an export stops it and everything running in it",
        "A scheduled run waits up to 30 minutes",
        "A run you start yourself exports it now",
        "between 55s and 2m 17s",
        "8.6 GB",
    ] {
        assert!(plan.stdout.contains(expected), "missing {expected}:\n{}", plan.stdout);
    }
    let plan = run(&harness, &["wsl", "plan", "ubuntu", "--json"]);
    assert_clean_json(&plan);
    assert_eq!(plan.data()["would_stop"], true);
    assert_eq!(plan.data()["distro"], "Ubuntu");

    let edited = run(
        &harness,
        &[
            "job",
            "edit",
            "ubuntu",
            "--when-running",
            "wait",
            "--wait-minutes",
            "5",
            "--start-again",
            "false",
        ],
    );
    assert_eq!(edited.code, exit::OK, "{}", edited.stderr);
    assert!(edited.stdout.contains("wait up to 5 minutes"), "{}", edited.stdout);
    assert!(edited.stdout.contains("left stopped after the export"), "{}", edited.stdout);
    let job = run(&harness, &["job", "show", "ubuntu", "--json"]).data();
    assert_eq!(job["wsl"]["when_running"], "wait_then_skip");
    assert_eq!(job["wsl"]["wait_minutes"], 5);
    assert_eq!(job["wsl"]["start_again"], false);
}

/// A job is one kind of thing. Every way of asking for a mixture, or of
/// giving one kind's option to another, is refused before anything is sent.
#[test]
fn a_job_is_folders_or_containers_or_a_distribution_and_never_a_mixture() {
    let harness = Harness::start("ct-mix");
    add_job(&harness, "docs", None);
    let source = temp_path("src");

    // The parser refuses a job with nothing to back up, and two kinds at
    // once.
    {
        use clap::Parser;
        for argv in [
            vec!["superbackup", "job", "add", "--name", "x"],
            vec!["superbackup", "job", "add", "--name", "x", "--source", "p", "--container", "db"],
            vec!["superbackup", "job", "add", "--name", "x", "--source", "p", "--wsl", "Ubuntu"],
            vec!["superbackup", "job", "add", "--name", "x", "--source", "p", "--all-containers"],
            vec!["superbackup", "job", "add", "--name", "x", "--wsl", "Ubuntu", "--all-containers"],
            vec![
                "superbackup",
                "job",
                "add",
                "--name",
                "x",
                "--wsl",
                "U",
                "--compose-project",
                "p",
            ],
            vec![
                "superbackup",
                "job",
                "add",
                "--name",
                "x",
                "--container",
                "db",
                "--images",
                "all",
            ],
        ] {
            assert!(crate::cli::Cli::try_parse_from(&argv).is_err(), "{argv:?} was accepted");
        }
        // And accepts each kind on its own.
        for argv in [
            vec!["superbackup", "job", "add", "--name", "x", "--source", "p"],
            vec!["superbackup", "job", "add", "--name", "x", "--container", "db"],
            vec!["superbackup", "job", "add", "--name", "x", "--compose-service", "shop/db"],
            vec!["superbackup", "job", "add", "--name", "x", "--all-containers", "--engine", "e"],
            vec!["superbackup", "job", "add", "--name", "x", "--wsl", "Ubuntu"],
        ] {
            if let Err(e) = crate::cli::Cli::try_parse_from(&argv) {
                panic!("{argv:?} was refused: {e}");
            }
        }
    }

    for argv in [
        // One kind's options on another.
        vec!["job", "add", "--name", "x", "--source", &source, "--images", "full"],
        vec!["job", "add", "--name", "x", "--source", &source, "--engine", "mock"],
        vec!["job", "add", "--name", "x", "--source", &source, "--when-running", "skip"],
        vec!["job", "add", "--name", "x", "--wsl", "Ubuntu", "--volumes", "none"],
        vec!["job", "add", "--name", "x", "--container", "db", "--start-again", "false"],
        vec!["job", "add", "--name", "x", "--container", "db", "--exclude", "*.log"],
        // Things that are not what they claim to be.
        vec!["job", "add", "--name", "x", "--compose-service", "no-slash"],
        vec!["job", "add", "--name", "x", "--container", "db", "--engine", "nowhere"],
        vec!["job", "edit", "docs", "--add-container", "db"],
        vec!["job", "edit", "docs", "--while-copying", "live"],
        vec!["job", "edit", "docs", "--when-running", "export"],
    ] {
        let result = run(&harness, &argv);
        assert_eq!(result.code, exit::USAGE, "{argv:?}\n{}{}", result.stdout, result.stderr);
    }
    let jobs = run(&harness, &["job", "list", "--json"]).data();
    assert_eq!(jobs.as_array().map(Vec::len), Some(1), "a refused job was created: {jobs}");
    assert_eq!(harness.handler.calls("job.create"), 1, "a refused job reached the daemon");

    // And a containers job has no folders to add.
    let made = run(&harness, &["job", "add", "--name", "shop", "--all-containers"]);
    assert_eq!(made.code, exit::OK, "{}", made.stderr);
    let refused = run(&harness, &["job", "edit", "shop", "--add-source", &source]);
    assert_eq!(refused.code, exit::USAGE);
    assert!(refused.stderr.contains("shop is a containers backup"), "{}", refused.stderr);

    let wrong =
        run(&harness, &["job", "add", "--name", "y", "--container", "db", "--engine", "nowhere"]);
    assert!(wrong.stderr.contains("superbackup containers engines"), "{}", wrong.stderr);
}

/// Settings > Containers & WSL are ordinary settings, under `containers.`.
#[test]
fn the_container_settings_are_read_and_written_like_any_other() {
    let harness = Harness::start("ct-config");
    let read = run(&harness, &["config", "get", "containers.stop_timeout_secs"]);
    assert_eq!(read.code, exit::OK, "{}", read.stderr);
    assert_eq!(read.stdout.trim(), "30");

    let written = run(&harness, &["config", "set", "containers.wsl_when_running", "skip"]);
    assert_eq!(written.code, exit::OK, "{}", written.stderr);
    assert!(written.stdout.contains("wait_then_skip -> skip"), "{}", written.stdout);

    // A job made afterwards starts from what was set.
    let made = run(&harness, &["job", "add", "--name", "ubuntu", "--wsl", "Ubuntu"]);
    assert_eq!(made.code, exit::OK, "{}", made.stderr);
    let job = run(&harness, &["job", "show", "ubuntu", "--json"]).data();
    assert_eq!(job["wsl"]["when_running"], "skip");

    let wrong = run(&harness, &["config", "set", "containers.images", "everything"]);
    assert_eq!(wrong.code, exit::USAGE, "{}", wrong.stderr);
}

// ---------------------------------------------------------------------------
// Restoring containers and a WSL distribution
// ---------------------------------------------------------------------------

/// A containers job called `shop` and a WSL job called `ubuntu`, each with a
/// repository to read from.
fn restore_fixture(tag: &str) -> Harness {
    let harness = Harness::start(tag);
    add_destination(&harness, "local-ssd");
    for argv in [
        ["job", "add", "--name", "shop", "--compose-project", "shop", "-d", "local-ssd"],
        ["job", "add", "--name", "ubuntu", "--wsl", "Ubuntu", "-d", "local-ssd"],
    ] {
        let made = run(&harness, &argv);
        assert_eq!(made.code, exit::OK, "{}{}", made.stdout, made.stderr);
    }
    add_job(&harness, "documents", Some("local-ssd"));
    harness
}

/// The plan is printed in the style of `containers plan`, says a taken name
/// gets a suffix, and offers what gets past each thing in the way as the
/// option a person would type.
#[test]
fn a_containers_restore_is_planned_from_a_terminal_and_changes_nothing() {
    let harness = restore_fixture("ct-restore-plan");

    let plan = run(&harness, &["containers", "restore-plan", "shop"]);
    assert_eq!(plan.code, exit::OK, "{}", plan.stderr);
    for expected in [
        "shop: its backup, onto Docker Desktop",
        "Nothing has been changed",
        "the same engine",
        "shop-db-1-restored",
        "shop_db-restored",
        "created stopped",
        "In this order",
        "Checked",
        "A container named shop-db-1 already exists, so this one is restored as",
        "--replace: Replace what is there instead",
        "--port OLD:NEW: Publish it on another port",
        "leave out --start: Create it and leave it stopped",
    ] {
        assert!(plan.stdout.contains(expected), "missing {expected}:\n{}", plan.stdout);
    }
    // Nothing would be removed, so nothing says so.
    assert!(!plan.stdout.contains("Removed first"), "{}", plan.stdout);
    assert!(!plan.stderr.contains("removes"), "{}", plan.stderr);
    assert_eq!(harness.handler.calls("containers.restore_plan"), 1);
    assert_eq!(harness.handler.calls("containers.restore"), 0, "a plan restores nothing");

    // With the option that removes, the plan says what, in red on a terminal
    // and under its own heading everywhere — and still restores nothing.
    let plan = run(&harness, &["containers", "restore-plan", "shop", "--replace"]);
    assert_eq!(plan.code, exit::OK, "{}", plan.stderr);
    for expected in ["Removed first, and not recoverable", "shop-db-1", "shop_db"] {
        assert!(plan.stdout.contains(expected), "missing {expected}:\n{}", plan.stdout);
    }
    assert_eq!(harness.handler.calls("containers.restore"), 0);

    let plan = run(&harness, &["containers", "restore-plan", "shop", "--json"]);
    assert_clean_json(&plan);
    let data = plan.data();
    assert_eq!(data["choice"], "as_new");
    assert_eq!(data["replaces"], serde_json::json!([]));
    assert!(data["refusal"].is_null());
    assert!(data["items"].as_array().is_some_and(|items| !items.is_empty()));

    // The options are the request's, spelled for a terminal.
    let plan = run(
        &harness,
        &["containers", "restore-plan", "shop", "--port", "5432:5433", "--start", "--json"],
    );
    assert_clean_json(&plan);
    assert_eq!(plan.data()["starts"], serde_json::json!(["shop-db-1-restored"]));

    // What cannot be meant is refused before anything is asked.
    let asked = harness.handler.calls("containers.restore_plan");
    for (argv, said) in [
        (vec!["containers", "restore-plan", "shop", "--port", "5432"], "not two port numbers"),
        (vec!["containers", "restore-plan", "shop", "--suffix", "a b"], "1 to 32 letters"),
        (vec!["containers", "restore-plan", "documents"], "backs up files"),
        (vec!["containers", "restore-plan", "ubuntu"], "backs up WSL distribution"),
    ] {
        let refused = run(&harness, &argv);
        assert_eq!(refused.code, exit::USAGE, "{argv:?}: {}", refused.stderr);
        assert!(refused.stderr.contains(said), "{argv:?}: {}", refused.stderr);
    }
    assert_eq!(harness.handler.calls("containers.restore_plan"), asked);

    // And what contradicts itself does not parse at all.
    use clap::Parser;
    for argv in [
        vec!["superbackup", "containers", "restore", "shop", "--replace", "--volumes-only"],
        vec!["superbackup", "containers", "restore", "shop", "--replace-volumes"],
        vec!["superbackup", "containers", "restore", "shop", "--extract", "x", "--replace"],
        vec!["superbackup", "containers", "restore", "shop", "--extract", "x", "--start"],
        vec!["superbackup", "wsl", "restore", "ubuntu", "--no-safety-copy"],
        vec!["superbackup", "wsl", "restore", "ubuntu", "--save", "x.tar", "--replace"],
        vec!["superbackup", "wsl", "restore", "ubuntu", "--save", "x.tar", "--as", "New"],
    ] {
        assert!(crate::cli::Cli::try_parse_from(&argv).is_err(), "{argv:?} must not parse");
    }
}

/// Beside what is there: the plan is printed, then the restore is sent with
/// nothing named as removable, followed to its end, and what it made is
/// printed.
#[test]
fn a_containers_restore_beside_what_is_there_names_nothing_to_remove() {
    let harness = restore_fixture("ct-restore");

    let done = run(&harness, &["containers", "restore", "shop"]);
    assert_eq!(done.code, exit::OK, "{}{}", done.stdout, done.stderr);
    // The plan first, then the outcome.
    let plan_at = done.stdout.find("Nothing has been changed").expect("the plan");
    let done_at = done.stdout.find("The mock restored the containers backup.").expect("the end");
    assert!(plan_at < done_at, "{}", done.stdout);
    for expected in ["MADE", "container", "shop-db-1-restored", "333333333333", "shop_db-restored"]
    {
        assert!(done.stdout[done_at..].contains(expected), "missing {expected}:\n{}", done.stdout);
    }
    assert!(done.stderr.contains("Waiting for the restore of shop"), "{}", done.stderr);
    assert!(!done.stderr.contains("removes"), "nothing is removed: {}", done.stderr);
    assert!(!done.stderr.contains("copied to a file"), "nothing is deleted: {}", done.stderr);
    // What the container would be allowed is said before the restore is sent.
    let allowed = done
        .stderr
        .find(
            "This restore creates containers that are allowed more than an ordinary container is:",
        )
        .unwrap_or_else(|| panic!("what a container is allowed was not said: {}", done.stderr));
    let waiting = done.stderr.find("Waiting for the restore").expect("the wait");
    assert!(allowed < waiting, "it is said before the restore is sent: {}", done.stderr);
    assert!(
        done.stderr[allowed..waiting].contains(
            "shop-db-1-restored mounts the folder /srv/shop/conf of the computer the engine runs on"
        ),
        "{}",
        done.stderr
    );
    // A note the plan carried is not said a second time when it is done.
    assert_eq!(done.stderr.matches("Nothing is started.").count(), 1, "{}", done.stderr);
    assert_eq!(
        harness.handler.restores_asked(),
        vec![("containers.restore".to_string(), Vec::<String>::new())]
    );

    let done = run(&harness, &["containers", "restore", "shop", "--only", "shop-db-1", "--json"]);
    assert_clean_json(&done);
    let data = done.data();
    assert!(data["run_id"].is_string());
    assert_eq!(data["plan"]["choice"], "as_new");
    assert_eq!(data["result"]["made"][0]["name"], "shop_db-restored");
    assert_eq!(data["result"]["removed"], serde_json::json!([]));

    // A name the backup does not hold is the daemon's to refuse, and nothing
    // is sent to be restored.
    let before = harness.handler.calls("containers.restore");
    let refused = run(&harness, &["containers", "restore", "shop", "--only", "never-there"]);
    assert_ne!(refused.code, exit::OK);
    assert!(refused.stderr.contains("never-there"), "{}", refused.stderr);
    assert_eq!(harness.handler.calls("containers.restore"), before);

    // Neither `--quiet` nor `--json` silences what a container is allowed.
    for extra in ["--quiet", "--json"] {
        let done = run(&harness, &["containers", "restore", "shop", extra]);
        assert_eq!(done.code, exit::OK, "{extra}: {}", done.stderr);
        assert!(done.stderr.contains("allowed more than an ordinary container"), "{extra}");
        assert!(done.stderr.contains("mounts the folder /srv/shop/conf"), "{extra}");
    }
}

/// Replacing: said on the command line, printed before anything is sent, and
/// sent back as the plan's own keys. Without the option nothing can be
/// named, because the plan lists nothing.
#[test]
fn replacing_containers_is_said_before_it_is_done_and_sent_as_the_plan_showed_it() {
    let harness = restore_fixture("ct-restore-replace");

    let done = run(&harness, &["containers", "restore", "shop", "--replace"]);
    assert_eq!(done.code, exit::OK, "{}{}", done.stdout, done.stderr);
    let said = done
        .stderr
        .find("This restore removes, and what is removed cannot be brought back:")
        .unwrap_or_else(|| panic!("what is removed was not said: {}", done.stderr));
    let waiting = done.stderr.find("Waiting for the restore").expect("the wait");
    assert!(said < waiting, "it is said before the restore is sent: {}", done.stderr);
    for expected in ["shop-db-1", "shop_db"] {
        assert!(done.stderr[said..waiting].contains(expected), "{expected}: {}", done.stderr);
    }
    assert!(done.stdout.contains("Removed"), "{}", done.stdout);
    assert_eq!(
        harness.handler.restores_asked(),
        vec![(
            "containers.restore".to_string(),
            vec!["container:shop-db-1".to_string(), "volume:shop_db".to_string()]
        )],
        "the request names exactly what the plan showed"
    );

    // Where the volume is copied first is said with it, and what the copy is.
    let file = "shop_db-before-restore-20261201-020007.tar";
    let kept = done
        .stderr
        .find("Each volume is copied to a file first. The file is not encrypted, and superbackup never deletes it:")
        .unwrap_or_else(|| panic!("the copy was not said: {}", done.stderr));
    assert!(said < kept && kept < waiting, "{}", done.stderr);
    assert!(done.stderr[kept..waiting].contains(file), "{}", done.stderr);
    // The plan shows the copy as a step, before anything is removed.
    let copy_at = done.stdout.find("Copy the volume shop_db as it is now to").expect("the step");
    let remove_at = done.stdout.find("Remove the container shop-db-1").expect("the removal");
    assert!(copy_at < remove_at, "{}", done.stdout);
    // And the outcome says where the copy is.
    let done_at = done.stdout.find("The mock restored the containers backup.").expect("the end");
    assert!(done.stdout[done_at..].contains("Safety copy"), "{}", done.stdout);
    assert!(done.stdout[done_at..].contains(file), "{}", done.stdout);
    assert!(
        done.stderr[waiting..].contains("A safety copy is not encrypted, and superbackup never"),
        "{}",
        done.stderr
    );

    // `--quiet` and `--json` do not silence the lines that matter.
    for extra in ["--quiet", "--json"] {
        let done = run(&harness, &["containers", "restore", "shop", "--replace", extra]);
        assert_eq!(done.code, exit::OK, "{extra}: {}", done.stderr);
        assert!(done.stderr.contains("This restore removes"), "{extra}: {}", done.stderr);
        assert!(done.stderr.contains("shop_db"), "{extra}: {}", done.stderr);
        assert!(done.stderr.contains("copied to a file first"), "{extra}: {}", done.stderr);
        assert!(done.stderr.contains(file), "{extra}: {}", done.stderr);
    }
    let done = run(&harness, &["containers", "restore", "shop", "--replace", "--json"]);
    assert_clean_json(&done);
    let data = done.data();
    assert_eq!(data["plan"]["safety_copies"][0]["volume"], "shop_db");
    assert_eq!(data["result"]["safety_copies"][0]["volume"], "shop_db");
    assert!(data["result"]["safety_copies"][0]["file"].as_str().is_some_and(|f| f.ends_with(file)));

    // Told to keep no copy: none is planned, none is made, and that is said
    // where what is removed is said.
    let bare = run(
        &harness,
        &["containers", "restore", "shop", "--replace", "--no-safety-copy", "--json"],
    );
    assert_clean_json(&bare);
    let data = bare.data();
    assert_eq!(data["plan"]["safety_copies"], serde_json::json!([]));
    assert_eq!(data["result"]["safety_copies"], serde_json::json!([]));
    assert!(
        bare.stderr.contains("No copy of a deleted volume is kept (--no-safety-copy)"),
        "{}",
        bare.stderr
    );
    assert!(!bare.stderr.contains("copied to a file first"), "{}", bare.stderr);
    let plan =
        run(&harness, &["containers", "restore-plan", "shop", "--replace", "--no-safety-copy"]);
    assert_eq!(plan.code, exit::OK, "{}", plan.stderr);
    assert!(!plan.stdout.contains("Copy the volume"), "{}", plan.stdout);
    assert!(
        plan.stdout.contains("this backup is the only copy of what was there")
            || plan.stderr.contains("this backup is the only copy of what was there"),
        "{}{}",
        plan.stdout,
        plan.stderr
    );
    // The plan that keeps a copy says what the copy is.
    let plan = run(&harness, &["containers", "restore-plan", "shop", "--replace"]);
    assert!(plan.stdout.contains(", unencrypted"), "{}", plan.stdout);
    assert!(
        format!("{}{}", plan.stdout, plan.stderr)
            .contains("That file is not encrypted, and superbackup never deletes it"),
        "{}{}",
        plan.stdout,
        plan.stderr
    );

    // The option means nothing where no volume is deleted.
    let before = harness.handler.calls("containers.restore_plan");
    let refused = run(&harness, &["containers", "restore", "shop", "--no-safety-copy"]);
    assert_eq!(refused.code, exit::USAGE, "{}", refused.stderr);
    assert!(
        refused.stderr.contains("--no-safety-copy goes with --replace or --replace-volumes"),
        "{}",
        refused.stderr
    );
    assert_eq!(harness.handler.calls("containers.restore_plan"), before);

    // A plan that says it would refuse is not sent to be refused.
    let before = harness.handler.calls("containers.restore");
    let refused =
        run(&harness, &["containers", "restore", "shop", "--volumes-only", "--replace-volumes"]);
    assert_eq!(refused.code, exit::USAGE, "{}", refused.stderr);
    assert!(refused.stderr.contains("in use by the container shop-db-1"), "{}", refused.stderr);
    assert!(refused.stderr.contains("Nothing was sent"), "{}", refused.stderr);
    assert_eq!(refused.stderr.matches("in use by the container").count(), 1, "said once");
    assert!(!refused.stderr.contains("This restore removes"), "{}", refused.stderr);
    assert_eq!(harness.handler.calls("containers.restore"), before);
}

/// Extracting touches no engine, and says what the folder now holds.
#[test]
fn extracting_a_containers_backup_says_what_the_folder_holds() {
    let harness = restore_fixture("ct-restore-extract");
    let folder = temp_path("extract");

    let plan = run(&harness, &["containers", "restore-plan", "shop", "--extract", &folder]);
    assert_eq!(plan.code, exit::OK, "{}", plan.stderr);
    assert!(plan.stdout.contains("written into a folder"), "{}", plan.stdout);
    assert!(!plan.stdout.contains("On the engine"), "{}", plan.stdout);

    let done = run(&harness, &["containers", "restore", "shop", "--extract", &folder]);
    assert_eq!(done.code, exit::OK, "{}{}", done.stdout, done.stderr);
    for expected in ["The mock wrote the containers backup into a folder.", "shop_db", "1204"] {
        assert!(done.stdout.contains(expected), "missing {expected}:\n{}", done.stdout);
    }
    assert!(done.stdout.contains("3 entries (links, devices, pipes)"), "{}", done.stdout);
    // What the folder holds is said, and said once.
    assert_eq!(
        done.stderr.matches("which is where its passwords are").count(),
        1,
        "{}",
        done.stderr
    );

    let done = run(&harness, &["containers", "restore", "shop", "--extract", &folder, "--json"]);
    assert_clean_json(&done);
    let data = done.data();
    assert_eq!(data["extracted"]["volumes"][0]["files"], 1204);
    assert!(data.get("result").is_none());
    assert!(!std::path::Path::new(&folder).exists(), "the client writes nothing itself");
}

/// A restore that breaks half-way: the exit code says it failed, what it
/// left is said, and `--json` carries it by name.
#[test]
fn a_restore_that_did_not_finish_says_what_it_left() {
    let harness = restore_fixture("ct-restore-failed");
    harness.handler.fail_restores(true);

    let failed = run(&harness, &["containers", "restore", "shop"]);
    assert_eq!(failed.code, exit::FAILED, "{}{}", failed.stdout, failed.stderr);
    assert!(
        failed.stdout.contains(
            "The restore did not finish. The engine stopped answering while the volume was \
             being filled."
        ),
        "{}",
        failed.stdout
    );
    assert!(failed.stderr.contains("It made the volume"), "{}", failed.stderr);
    assert!(failed.stderr.contains("which is still there"), "{}", failed.stderr);
    // Said once: the failure is not also a warning.
    assert_eq!(failed.stderr.matches("stopped answering").count(), 0, "{}", failed.stderr);

    let failed = run(&harness, &["containers", "restore", "shop", "--json"]);
    assert_eq!(failed.code, exit::FAILED);
    assert_clean_json(&failed);
    let data = failed.data();
    assert_eq!(data["cancelled"], false);
    assert_eq!(data["left"]["made"][0]["name"], "shop_db-restored");
    assert!(data["failed"].as_str().is_some_and(|text| text.contains("stopped answering")));
}

/// A WSL backup: a new name by default, a taken name refused, replacing only
/// with the option and said first, an engine's own distribution never, and a
/// name that is not one refused before a request exists.
#[test]
fn a_wsl_backup_is_imported_under_a_new_name_and_replaces_only_when_told() {
    let harness = restore_fixture("wsl-restore");

    let plan = run(&harness, &["wsl", "restore-plan", "ubuntu"]);
    assert_eq!(plan.code, exit::OK, "{}", plan.stderr);
    for expected in [
        "ubuntu: the backup of Ubuntu, as a new distribution Ubuntu-restored",
        "Nothing has been changed",
        "Registered as   Ubuntu-restored",
        "Opens as        ada",
        "an export of 3.2 GB",
        "Import it as Ubuntu-restored",
        "No distribution is called Ubuntu-restored.",
    ] {
        assert!(plan.stdout.contains(expected), "missing {expected}:\n{}", plan.stdout);
    }
    assert_eq!(harness.handler.calls("wsl.restore"), 0);

    // `restore` wants the name said.
    let unnamed = run(&harness, &["wsl", "restore", "ubuntu"]);
    assert_eq!(unnamed.code, exit::USAGE, "{}", unnamed.stderr);
    assert!(unnamed.stderr.contains("--as NEWNAME"), "{}", unnamed.stderr);
    assert_eq!(harness.handler.calls("wsl.restore_plan"), 1, "nothing was even asked");

    let done = run(&harness, &["wsl", "restore", "ubuntu", "--as", "Ubuntu-2"]);
    assert_eq!(done.code, exit::OK, "{}{}", done.stdout, done.stderr);
    for expected in ["The mock imported the distribution.", "Registered as   Ubuntu-2", "ada"] {
        assert!(done.stdout.contains(expected), "missing {expected}:\n{}", done.stdout);
    }
    assert!(!done.stderr.contains("removes"), "{}", done.stderr);
    assert_eq!(
        harness.handler.restores_asked(),
        vec![("wsl.restore".to_string(), Vec::<String>::new())]
    );

    // A name that is taken is refused, with the two ways past it, and
    // nothing is sent.
    let taken = run(&harness, &["wsl", "restore", "ubuntu", "--as", "Ubuntu"]);
    assert_eq!(taken.code, exit::USAGE, "{}", taken.stderr);
    assert!(taken.stderr.contains("already registered. It is not touched"), "{}", taken.stderr);
    assert!(
        taken.stdout.contains("--as NEWNAME: Import it under another name"),
        "{}",
        taken.stdout
    );
    assert!(taken.stdout.contains("--replace: Replace Ubuntu"), "{}", taken.stdout);
    assert_eq!(harness.handler.calls("wsl.restore"), 1);

    // Replacing: the option, the line that says what goes, and the key.
    let replaced = run(&harness, &["wsl", "restore", "ubuntu", "--replace"]);
    assert_eq!(replaced.code, exit::OK, "{}{}", replaced.stdout, replaced.stderr);
    let said = replaced.stderr.find("This restore removes").expect("what goes is said");
    let waiting = replaced.stderr.find("Waiting for the restore").expect("the wait");
    assert!(said < waiting, "{}", replaced.stderr);
    assert!(
        replaced.stderr[said..waiting]
            .contains("The distribution Ubuntu is unregistered and its disk deleted."),
        "{}",
        replaced.stderr
    );
    assert!(replaced.stdout.contains("Safety copy"), "{}", replaced.stdout);
    assert!(replaced.stdout.contains("Ubuntu-before-restore.tar"), "{}", replaced.stdout);
    assert_eq!(
        harness.handler.restores_asked().last(),
        Some(&("wsl.restore".to_string(), vec!["distro:Ubuntu".to_string()]))
    );

    // An engine's own distribution is never replaced, whatever is said.
    let sent = harness.handler.calls("wsl.restore");
    let engine =
        run(&harness, &["wsl", "restore", "ubuntu", "--as", "docker-desktop", "--replace"]);
    assert_eq!(engine.code, exit::USAGE, "{}", engine.stderr);
    assert!(engine.stderr.contains("Docker Desktop"), "{}", engine.stderr);
    assert_eq!(harness.handler.calls("wsl.restore"), sent);

    // A name that is not a name never becomes a request.
    let asked = harness.handler.calls("wsl.restore_plan");
    for bad in ["--version", "..", "has space", "semi;colon", "Legacy"] {
        let refused = run(&harness, &["wsl", "restore", "ubuntu", &format!("--as={bad}")]);
        assert_eq!(refused.code, exit::USAGE, "{bad}: {}", refused.stderr);
    }
    assert_eq!(harness.handler.calls("wsl.restore_plan"), asked, "nothing was asked");
    assert_eq!(harness.handler.calls("wsl.restore"), sent);

    // Saving the export imports nothing and needs no name.
    let file = temp_path("export.tar");
    let saved = run(&harness, &["wsl", "restore", "ubuntu", "--save", &file, "--json"]);
    assert_clean_json(&saved);
    assert_eq!(saved.data()["plan"]["choice"], "save_export");
    assert!(!std::path::Path::new(&file).exists(), "the client writes nothing itself");
}

/// `stop` reaches a restore by the id `restore` prints: a restore is not in
/// the list of runs, and its id is not a job's.
#[test]
fn stop_takes_the_id_of_a_restore() {
    let harness = restore_fixture("restore-stop");
    let id = uuid::Uuid::new_v4().to_string();
    let stopped = run(&harness, &["stop", &id, "--json"]);
    assert_clean_json(&stopped);
    assert_eq!(stopped.data()["stopped"], serde_json::json!([id]));
    assert_eq!(harness.handler.calls("job.stop"), 1);

    // Something that is neither a job nor an id is still an unknown job.
    let unknown = run(&harness, &["stop", "never-there"]);
    assert_eq!(unknown.code, exit::USAGE, "{}", unknown.stderr);
    assert_eq!(harness.handler.calls("job.stop"), 1);
}
