//! Shared scaffolding for the daemon integration tests.
//!
//! `crates/app` has no library target, so an integration test cannot `use`
//! the binary's modules. The daemon and tray trees are therefore included by
//! path — the same arrangement the GUI workstream's `gui_app.rs` uses — with a
//! stub for the two items in `crate::cli` that `daemon::mod` names. Nothing is
//! mocked below that line: the real `Runtime`, the real `KopiaExecutor`, the
//! real engine and the real IPC server are what these tests drive.
//!
//! ## Two things the tests have to work around, and why
//!
//! **The IPC endpoint is chosen explicitly.** `Paths::ipc_endpoint()` derives
//! its name from the configuration root, so private homes already do not
//! collide — but a test must not depend on a core detail it does not own, and
//! must never be reachable by the developer's own tray. `daemon::Hooks::endpoint`
//! pins it to a name unique to this process and this test; production never
//! sets it.
//!
//! **kopia is a real subprocess.** These tests use the scriptable fake from
//! `crates/core/tests/kopia_support`, which `rustc` compiles at test time, and
//! point `Settings::kopia_path` straight at it. That exercises the *whole*
//! path — argv construction, the environment, stderr progress parsing,
//! cancellation, child reaping — with no kopia installed.

#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use superbackup_core::config::Store;
use superbackup_core::ipc::protocol::Request;
use superbackup_core::ipc::{Client, Reply};
use superbackup_core::model::{
    Config, Destination, DestinationKind, EncryptionSettings, Job, PassphraseSource, SecretRef,
    Source,
};
use superbackup_core::paths::Paths;
use superbackup_core::secret::Secret;
use uuid::Uuid;

/// The master passphrase every fixture uses. Long enough to satisfy
/// `estimate_strength`, which `vault.change_passphrase` enforces.
pub const PASSPHRASE: &str = "correct-horse-battery-staple-42";

/// A running daemon, its private home, and its fake kopia.
pub struct Harness {
    pub root: PathBuf,
    pub paths: Paths,
    pub endpoint: String,
    pub runtime: Arc<crate::daemon::runtime::Runtime>,
    /// Where the fake kopia lives, so a test can rescript it mid-flight.
    pub kopia_dir: PathBuf,
    pub kopia_exe: PathBuf,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    joined: Option<std::thread::JoinHandle<superbackup_core::Result<()>>>,
}

impl Harness {
    /// Build a home with a vault, a fake kopia, and the supplied
    /// configuration, then start the daemon on a private endpoint.
    ///
    /// `configure` is handed the private root as well as the configuration, so
    /// a fixture can put its sources, repositories and mirrors inside the home
    /// that `Drop` will clean up.
    pub async fn start(
        name: &str,
        configure: impl FnOnce(&mut Config, &std::path::Path),
    ) -> Harness {
        let (root, paths) = fresh_home(name);
        let (kopia_dir, kopia_exe) = install_fake_kopia(&root);

        // The vault is created before the daemon starts, because `Store::open`
        // deliberately refuses to create one — a first run needs a human.
        // A vault with deliberately cheap Argon2 parameters.
        //
        // The real ones are 64 MiB and three passes, by design, and every test
        // here derives the key several times: creating the vault, unlocking,
        // and — where the test rotates the passphrase — verifying the old one
        // and sealing under the new. `rotating_the_passphrase_invalidates_the_cache`
        // took thirty-three seconds on a fast machine and tripped libtest's
        // sixty-second warning on CI, which reads exactly like a hang.
        //
        // Nothing here is *about* the key-derivation cost. That the shipped
        // parameters meet the documented floor is asserted directly, in
        // `crypto::kdf`, where it belongs and where it costs one derivation
        // rather than dozens. A rotation keeps whatever parameters the vault
        // already carries, so the cheap ones hold for the whole test.
        let cheap = superbackup_core::crypto::Vault::create_unchecked(
            &Secret::from_str(PASSPHRASE),
            superbackup_core::crypto::KdfParams::insecure_for_tests().expect("test kdf parameters"),
        )
        .expect("build the test vault");
        let mut store = Store::initialise_with(paths.clone(), cheap).expect("initialise the store");
        let mut config = store.config().clone();
        config.settings.kopia_path = Some(kopia_exe.clone());
        // Nothing in these tests wants a scheduled run firing underneath it.
        config.settings.run_missed_on_start = false;
        config.settings.max_parallel_jobs = 2;
        // Off, whatever the shipped default is.
        //
        // The setting is on by default for real installations, so that a
        // machine backs up unattended. In a test it means every harness
        // start-up reads and writes the *developer's own* credential store,
        // which is not this suite's to touch — and with several test binaries
        // running at once they contend on one entry and fail intermittently.
        // The tests that are about the keychain switch it back on themselves.
        config.settings.use_os_keychain = false;
        configure(&mut config, &root);
        store.set_config(config).expect("save the fixture configuration");
        drop(store);

        let endpoint = private_endpoint(name);
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
        let hooks = crate::daemon::Hooks {
            ready: Some(ready_tx),
            external_stop: Some(stop_rx),
            endpoint: Some(endpoint.clone()),
        };
        // Run on its own thread with its own runtime, exactly as
        // `run_foreground` does — and not on this one, because
        // `platform::single_instance::InstanceGuard` holds a raw Windows
        // `HANDLE` and is therefore `!Send`, so the daemon's future cannot be
        // handed to `tokio::spawn`. Production never notices (it `block_on`s),
        // and doing the same here means the test drives the real entry path
        // rather than a rearranged one.
        let thread_paths = paths.clone();
        let joined = std::thread::Builder::new()
            .name(format!("sb-test-daemon-{name}"))
            .spawn(move || {
                // Quiet by default so a passing suite is readable; set
                // `SB_TEST_LOG=1` (with `RUST_LOG` and `--nocapture`) to watch
                // a failing daemon narrate itself.
                let quiet = std::env::var_os("SB_TEST_LOG").is_none();
                let control = crate::daemon::logging::init(&thread_paths, quiet);
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .enable_all()
                    .build()
                    .expect("a runtime for the test daemon");
                rt.block_on(crate::daemon::run(
                    thread_paths,
                    crate::daemon::Surface::Headless,
                    control,
                    0,
                    Some(hooks),
                ))
            })
            .expect("spawn the test daemon thread");

        let runtime = tokio::time::timeout(Duration::from_secs(30), ready_rx)
            .await
            .expect("the daemon started within thirty seconds")
            .expect("the daemon signalled ready");

        // The kopia setup task runs in the background on purpose (a first run
        // downloads a binary), so a test that needs kopia waits for it here
        // rather than racing it.
        wait_for(Duration::from_secs(20), || runtime.kopia().is_some()).await;

        Harness {
            root,
            paths,
            endpoint,
            runtime,
            kopia_dir,
            kopia_exe,
            stop: Some(stop_tx),
            joined: Some(joined),
        }
    }

    /// A connected IPC client.
    pub async fn client(&self) -> Client {
        Client::connect(&self.endpoint).await.expect("connect to the daemon")
    }

    /// Send a request and unwrap the reply, panicking with the daemon's own
    /// message when it refuses — which is far more useful in a test failure
    /// than `Err(..)`.
    pub async fn call(&self, client: &Client, request: Request) -> Reply {
        let name = request.command();
        client.request(request).await.unwrap_or_else(|e| panic!("`{name}` failed: {e}"))
    }

    /// Rewrite the fake kopia's script.
    pub fn script(&self, entries: &[(&str, &str)]) {
        script_in(&self.kopia_dir, entries);
    }

    /// Every argv the fake kopia has been invoked with.
    pub fn invocations(&self) -> Vec<Vec<String>> {
        let text = std::fs::read_to_string(self.kopia_dir.join("record.txt")).unwrap_or_default();
        text.split("--- INVOCATION ---")
            .skip(1)
            .map(|block| {
                block
                    .lines()
                    .filter_map(|l| l.strip_prefix("ARG\t").map(|a| a.to_string()))
                    .collect()
            })
            .collect()
    }

    /// Stop the daemon and wait for it to unwind.
    ///
    /// Takes `&mut self` rather than `self` so the private home survives the
    /// call: several tests assert on what shutdown *left behind* — the run
    /// history it flushed, the single-instance lock it released — and a
    /// consuming signature would delete all of it before they could look.
    /// `Drop` still cleans up at the end of the test.
    pub async fn shutdown(&mut self) -> superbackup_core::Result<()> {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        let Some(handle) = self.joined.take() else { return Ok(()) };
        // Joining an OS thread blocks, so it happens off the runtime's
        // workers; a shutdown that hangs shows up as a test timeout rather
        // than as a deadlocked runtime.
        tokio::task::spawn_blocking(move || handle.join())
            .await
            .expect("the join task did not panic")
            .expect("the daemon thread did not panic")
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        // Best effort: on Windows a still-running child keeps the fake kopia
        // locked, and failing here would mask the real assertion.
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A fresh, private `SUPERBACKUP_HOME`.
pub fn fresh_home(name: &str) -> (PathBuf, Paths) {
    let root = std::env::temp_dir().join(format!(
        "sb-daemon-{name}-{}-{}",
        std::process::id(),
        Uuid::new_v4().simple()
    ));
    let paths = Paths::rooted_at(&root, false);
    paths.ensure().expect("create the private home");
    (root, paths)
}

/// An endpoint no other test — and no developer's daemon — will collide with.
pub fn private_endpoint(name: &str) -> String {
    #[cfg(windows)]
    {
        let unique = format!("{name}-{}-{}", std::process::id(), Uuid::new_v4().simple());
        format!(r"\\.\pipe\sb-test-{unique}")
    }
    #[cfg(not(windows))]
    {
        let _ = name;
        short_socket_path("sbt")
    }
}

/// A short unique socket path that fits in `sockaddr_un`.
///
/// # The limit nobody sees on Windows or Linux
///
/// A Unix socket path lives in `sun_path`, which is **104 bytes on macOS** and
/// 108 on Linux — a limit in the kernel struct, not the filesystem. `bind` on
/// a longer path fails, with an error that says nothing about length.
///
/// On Linux `std::env::temp_dir()` is `/tmp`, five characters, so a generous
/// name fits and nobody notices. On macOS it is
/// `/var/folders/xx/<28 characters>/T/`, about fifty — and a name built from a
/// pid, a test tag and a full UUID took the total past 104. Every test that
/// binds an endpoint failed there, and only there, which is how this survived
/// while Windows and Linux looked fine.
///
/// The unique part is now short, and the result is checked: a panic naming the
/// length is worth a great deal more than sixty tests failing with "invalid
/// argument".
#[cfg(not(windows))]
fn short_socket_path(prefix: &str) -> String {
    // A private directory of our own, with a short name.
    //
    // The directory is not incidental: `Server::bind` restricts the socket's
    // *parent* to 0700, which is the control that keeps another local user out
    // of the endpoint. Putting the socket straight in the system temp folder
    // to save characters made bind try to chmod `/tmp`, which is not ours.
    // Short *and* private, not short instead of private.
    let unique = &Uuid::new_v4().simple().to_string()[..8];
    let dir = std::env::temp_dir().join(format!("{prefix}{unique}"));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("s");
    let shown = path.display().to_string();
    assert!(
        shown.len() < 100,
        "the socket path is {} bytes, and sun_path holds 104 on macOS: {shown}",
        shown.len()
    );
    shown
}

// ---------------------------------------------------------------------------
// The fake kopia
// ---------------------------------------------------------------------------

/// Compile the scriptable fake kopia once per test binary.
///
/// The source is `crates/core/tests/kopia_support`'s, included by path so the
/// two suites cannot drift; only the plumbing around it is local, because the
/// daemon needs the binary inside its own home rather than in a `Scenario`.
pub fn fake_kopia_template() -> Option<PathBuf> {
    static BUILT: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    BUILT
        .get_or_init(|| {
            let dir = std::env::temp_dir().join("superbackup-fake-kopia-daemon");
            std::fs::create_dir_all(&dir).ok()?;
            let src = dir.join("fake_kopia.rs");
            std::fs::write(&src, crate::kopia_support::FAKE_KOPIA_SRC).ok()?;
            let exe = dir.join(exe_name(&format!("kopia-template-{}", std::process::id())));
            if exe.is_file() {
                return Some(exe);
            }
            let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string());
            let out = std::process::Command::new(&rustc)
                .args(["--edition", "2021", "-O", "-o"])
                .arg(&exe)
                .arg(&src)
                .output()
                .ok()?;
            if !out.status.success() {
                eprintln!(
                    "compiling the fake kopia failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
                return None;
            }
            Some(exe)
        })
        .clone()
}

/// Copy the fake into a home's own `bin` directory and script it to succeed.
pub fn install_fake_kopia(root: &std::path::Path) -> (PathBuf, PathBuf) {
    let dir = root.join("kopia-bin");
    std::fs::create_dir_all(&dir).expect("kopia bin dir");
    let exe = dir.join(exe_name("kopia"));
    match fake_kopia_template() {
        Some(template) => {
            std::fs::copy(&template, &exe).expect("copy the fake kopia");
        }
        None => eprintln!("SKIPPED SETUP: rustc is unavailable, so kopia calls will fail"),
    }
    script_in(&dir, &[("mode", "ok")]);
    (dir, exe)
}

pub fn script_in(dir: &std::path::Path, entries: &[(&str, &str)]) {
    let body: String = entries.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    std::fs::create_dir_all(dir).expect("control dir");
    std::fs::write(dir.join("control.txt"), body).expect("write control.txt");
}

pub fn exe_name(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_string()
    }
}

/// True when the fake kopia could be built. Tests that need a subprocess skip
/// loudly rather than silently when `rustc` is unavailable.
pub fn kopia_available() -> bool {
    fake_kopia_template().is_some()
}

/// A `snapshot create --json` manifest the driver will parse, with real stats
/// so the run history has numbers in it.
pub fn manifest_json(files: u64, bytes: u64) -> String {
    format!(
        r#"{{"id":"k{:016x}","source":{{"host":"pc","userName":"me","path":"C:\\src"}},
           "description":"superbackup","startTime":"2026-01-01T00:00:00Z",
           "endTime":"2026-01-01T00:01:00Z",
           "stats":{{"totalSize":{bytes},"fileCount":{files},"errorCount":0,
                     "ignoredErrorCount":0,"dirCount":3,"cachedFiles":0,
                     "nonCachedFiles":{files}}},
           "rootEntry":{{"name":"src","type":"d","obj":"kdeadbeef"}},
           "tags":{{}}}}"#,
        bytes
    )
}

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// A local kopia repository destination whose passphrase is stored in the
/// vault under a handle the daemon will generate on demand.
pub fn repository(name: &str, path: PathBuf) -> Destination {
    let id = Uuid::new_v4();
    Destination {
        shared: false,
        id,
        name: name.to_string(),
        kind: DestinationKind::LocalRepository { path },
        encryption: Some(EncryptionSettings {
            passphrase_source: PassphraseSource::Generated,
            ..EncryptionSettings::default()
        }),
        passphrase_ref: Some(SecretRef::new("repo-passphrase", &id)),
        retention: Default::default(),
        enabled: true,
        auto_discovered: false,
        bandwidth: None,
        replicate_from: None,
        created_at: chrono::Utc::now(),
        last_verified_at: None,
    }
}

/// A folder mirror: no repository, no kopia, no secrets.
pub fn mirror(name: &str, path: PathBuf) -> Destination {
    Destination {
        shared: false,
        id: Uuid::new_v4(),
        name: name.to_string(),
        kind: DestinationKind::LocalMirror { path },
        encryption: None,
        passphrase_ref: None,
        retention: Default::default(),
        enabled: true,
        auto_discovered: false,
        bandwidth: None,
        replicate_from: None,
        created_at: chrono::Utc::now(),
        last_verified_at: None,
    }
}

/// A manual job over one source, writing to the given destinations.
pub fn job(name: &str, source: PathBuf, destinations: Vec<Uuid>) -> Job {
    Job {
        content: superbackup_core::model::JobContent::Files,
        containers: None,
        wsl: None,
        id: Uuid::new_v4(),
        name: name.to_string(),
        project_id: None,
        description: String::new(),
        sources: vec![Source::new(source)],
        destination_ids: destinations,
        schedule: superbackup_core::model::Schedule::Manual,
        exclusions: Default::default(),
        retry: Default::default(),
        bandwidth: None,
        retention: None,
        enabled: true,
        timeout_minutes: None,
        hooks: Default::default(),
        continue_on_destination_error: true,
        created_at: chrono::Utc::now(),
        tags: vec![],
    }
}

/// A small tree of real files, so the mirror engine has something to copy.
pub fn seed_tree(root: &std::path::Path, files: usize) -> PathBuf {
    let dir = root.join("sources");
    std::fs::create_dir_all(dir.join("nested")).expect("source tree");
    for i in 0..files {
        std::fs::write(dir.join(format!("file-{i}.txt")), format!("contents {i}"))
            .expect("write a source file");
    }
    std::fs::write(dir.join("nested").join("deep.txt"), b"deep").expect("write a nested file");
    dir
}

// ---------------------------------------------------------------------------
// Waiting
// ---------------------------------------------------------------------------

/// Poll until `condition` holds, or give up. Returns whether it held.
///
/// Polling rather than sleeping a fixed time: a fixed sleep is either flaky on
/// a loaded CI machine or slow on a fast one, and this is neither.
pub async fn wait_for(limit: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        if condition() {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Poll an async condition until it holds.
pub async fn wait_for_async<F, Fut>(limit: Duration, mut condition: F) -> bool
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = tokio::time::Instant::now() + limit;
    loop {
        if condition().await {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
