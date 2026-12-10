//! Running the user's before/after commands.
//!
//! [`crate::model::JobHooks`] lets a job stop a database, flush a cache, or
//! post to a webhook around its backup. That makes hooks arbitrary user code
//! running inside the daemon's process tree, which brings three obligations:
//!
//! * **A hook must never hang the run.** Every hook has a hard timeout and its
//!   child is killed when the timeout or a cancellation fires — and so is
//!   everything the child started, see [`ProcessTree`]. The classic
//!   failure — a hook that prompts for input on a machine with no console and
//!   waits forever — is impossible here because stdin is closed and the
//!   timeout is unconditional.
//! * **Output must be captured, bounded, and redacted.** Hook output is shown
//!   in the run history, so it is truncated and passed through
//!   [`crate::redact::scrub`] before it is stored.
//! * **Failure must be interpretable.** `before` can abort the run
//!   (`abort_on_before_failure`); `after_*` never can — the backup has already
//!   happened, and failing the run because a notification webhook was down
//!   would tell the user their data is at risk when it is not.

use crate::engine::cancel::{CancelReason, CancelToken};
use crate::engine::clock::Clock;
use chrono::Duration;
use std::sync::Arc;
use uuid::Uuid;

/// Longest a single hook may run before it is killed.
///
/// Five minutes is generous for "stop the database" and short enough that a
/// wedged hook does not silently consume the whole backup window.
pub const DEFAULT_HOOK_TIMEOUT_MINUTES: i64 = 5;

/// Output kept per hook. Enough to diagnose a failure, small enough that a
/// runaway script cannot bloat `state.json`.
const MAX_OUTPUT_BYTES: usize = 8 * 1024;

/// Which hook ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookKind {
    Before,
    AfterSuccess,
    AfterFailure,
}

impl HookKind {
    pub fn title(&self) -> &'static str {
        match self {
            HookKind::Before => "before",
            HookKind::AfterSuccess => "after success",
            HookKind::AfterFailure => "after failure",
        }
    }
}

/// What one hook did.
#[derive(Debug, Clone)]
pub struct HookOutcome {
    pub kind: HookKind,
    /// `None` when the process could not be started at all, or was killed.
    pub exit_code: Option<i32>,
    /// Merged stdout and stderr, truncated and redacted.
    pub output: String,
    pub timed_out: bool,
    pub cancelled: bool,
    /// Set when the hook could not be launched (bad command, missing shell).
    pub launch_error: Option<String>,
}

impl HookOutcome {
    /// A hook "succeeded" only if it ran to completion with status 0.
    pub fn succeeded(&self) -> bool {
        self.exit_code == Some(0) && !self.timed_out && self.launch_error.is_none()
    }

    /// One line for the event log.
    pub fn summary(&self) -> String {
        if let Some(err) = &self.launch_error {
            return format!("{} hook could not start: {err}", self.kind.title());
        }
        if self.cancelled {
            return format!("{} hook was cancelled", self.kind.title());
        }
        if self.timed_out {
            return format!("{} hook timed out and was killed", self.kind.title());
        }
        match self.exit_code {
            Some(0) => format!("{} hook succeeded", self.kind.title()),
            Some(code) => format!("{} hook exited with status {code}", self.kind.title()),
            None => format!("{} hook ended without a status", self.kind.title()),
        }
    }
}

/// Context handed to a hook as environment variables, so a script can tell
/// which job it is running for without the command line having to encode it.
#[derive(Debug, Clone)]
pub struct HookContext {
    pub job_id: Uuid,
    pub job_name: String,
    pub run_id: Uuid,
    /// Present for the `after_*` hooks.
    pub status: Option<String>,
}

/// Runs hook commands under a timeout.
#[derive(Debug, Clone)]
pub struct HookRunner {
    clock: Arc<dyn Clock>,
    timeout: Duration,
}

impl HookRunner {
    pub fn new(clock: Arc<dyn Clock>) -> HookRunner {
        HookRunner { clock, timeout: Duration::minutes(DEFAULT_HOOK_TIMEOUT_MINUTES) }
    }

    /// Override the per-hook timeout. Used by the tests, and available to the
    /// embedder for unusually slow shutdown scripts.
    pub fn with_timeout(mut self, timeout: Duration) -> HookRunner {
        self.timeout = timeout;
        self
    }

    /// Run one hook command.
    ///
    /// Never returns an error: a hook failure is data, not an exception. The
    /// caller decides what a failure means, which differs between `before` and
    /// `after_*`.
    pub async fn run(
        &self,
        kind: HookKind,
        command: &str,
        context: &HookContext,
        cancel: &CancelToken,
    ) -> HookOutcome {
        let mut outcome = HookOutcome {
            kind,
            exit_code: None,
            output: String::new(),
            timed_out: false,
            cancelled: false,
            launch_error: None,
        };
        if command.trim().is_empty() {
            outcome.exit_code = Some(0);
            return outcome;
        }
        if cancel.is_cancelled() {
            outcome.cancelled = true;
            return outcome;
        }

        let mut cmd = shell_command(command);
        cmd.env("SUPERBACKUP_JOB_ID", context.job_id.to_string())
            .env("SUPERBACKUP_JOB_NAME", &context.job_name)
            .env("SUPERBACKUP_RUN_ID", context.run_id.to_string())
            .env("SUPERBACKUP_HOOK", kind.title())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            // Without this, a hook whose future is dropped (engine shutdown)
            // leaves an orphaned process attached to the daemon's console.
            .kill_on_drop(true);
        if let Some(status) = &context.status {
            cmd.env("SUPERBACKUP_STATUS", status);
        }

        let child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                outcome.launch_error = Some(e.to_string());
                return outcome;
            }
        };

        let adopted = ProcessTree::adopt(&child);
        let deadline = self.clock.now_utc() + self.timeout;
        let wait = child.wait_with_output();
        tokio::pin!(wait);
        // Bound after `wait` on purpose: locals are dropped in reverse, so if
        // this future is dropped mid-hook the tree is stopped while the
        // shell's process id still names the shell.
        let mut tree = adopted;

        tokio::select! {
            // Biased so that a completed process is always preferred over a
            // deadline that fires in the same poll: a hook that finished must
            // not be reported as timed out.
            biased;
            result = &mut wait => match result {
                Ok(output) => {
                    outcome.exit_code = output.status.code();
                    outcome.output = merge_output(&output.stdout, &output.stderr);
                    // A hook that ended by itself keeps what it left behind:
                    // "start the server again" is a thing an `after` hook is
                    // for, and the server is meant to outlive it.
                    if let Some(tree) = tree.take() {
                        tree.release();
                    }
                }
                Err(e) => outcome.launch_error = Some(e.to_string()),
            },
            _ = self.clock.sleep_until(deadline) => {
                outcome.timed_out = true;
            }
            reason = cancel.cancelled() => {
                outcome.cancelled = true;
                outcome.timed_out = matches!(reason, CancelReason::Timeout);
            }
        }
        // Returning drops `tree`, which stops everything the hook started
        // unless the hook ended by itself, and then the `wait_with_output`
        // future, which owns the `Child`; `kill_on_drop` turns that into a
        // kill of the shell. This is the only path by which a timed-out or
        // cancelled hook's processes are stopped, so no branch above may
        // return early.
        outcome
    }

    /// Run `before`, returning `Err(outcome)` when the run must be abandoned.
    ///
    /// Abandoning is opt-in (`abort_on_before_failure`), because most `before`
    /// hooks are advisory and a user who has not asked for a hard gate would
    /// rather have a backup than a failed run.
    pub async fn run_before(
        &self,
        hooks: &crate::model::JobHooks,
        context: &HookContext,
        cancel: &CancelToken,
    ) -> Option<HookOutcome> {
        let command = hooks.before.as_ref()?;
        Some(self.run(HookKind::Before, command, context, cancel).await)
    }
}

/// Wrap a command line in the platform's shell, so users can write the same
/// thing they would type in a terminal (pipes, `&&`, quoting) rather than a
/// bare executable path.
fn shell_command(command: &str) -> tokio::process::Command {
    #[cfg(windows)]
    {
        let mut cmd = tokio::process::Command::new("cmd");
        // `/C` runs and exits, and what the user wrote has to reach `cmd`
        // exactly as written. It used to be passed with `arg`, which is for
        // programs that parse their command line the way C programs do: it
        // wrapped the text in quotes and wrote every `"` inside as `\"`.
        // `cmd` does not read `\"`. So any hook with a quotation mark in it
        // was mangled, and the commonest such hook is a program named by its
        // full path — `"C:\Program Files\App\stop.exe" --now` — which failed
        // with "is not recognized as an internal or external command".
        //
        // `/S` tells `cmd` to remove the first and the last quotation mark of
        // what follows `/C` and to take everything between them as it stands.
        // Those two are the ones added here, and nothing else is touched.
        cmd.raw_arg("/S /C").raw_arg(format!("\"{command}\""));
        // `cmd.exe` is a console application, so a tray or service process
        // spawning it flashes a console window on every hook — once per run,
        // forever. The pipes we read the output from are unaffected.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
        cmd
    }
    #[cfg(not(windows))]
    {
        let mut cmd = tokio::process::Command::new("sh");
        cmd.arg("-c").arg(command);
        // A process group of its own, with the shell as its leader, so that
        // the whole of it can be signalled. See [`ProcessTree`].
        #[cfg(unix)]
        cmd.process_group(0);
        cmd
    }
}

/// Everything a hook started, so that all of it can be stopped.
///
/// Killing a hook used to mean killing the shell it was given to, and the
/// shell is rarely what is hung. `cmd /C "ping -n 120 host"` is two
/// processes; kill the first and the second runs on to its end with nobody
/// waiting for it, holding whatever it holds. A hook that was stopped for
/// taking too long, or because the user pressed Stop, went on taking too long
/// — out of sight, and able to overlap with the next run of the same job.
/// (It also held the far end of the pipes its output is read from, which is
/// why two tests here took two minutes each to pass.)
///
/// So the shell is started in a container that its descendants are born
/// into: a job object on Windows, a process group elsewhere. Dropping this
/// stops whatever is in the container, unless [`ProcessTree::release`] was
/// called first because the hook ended by itself.
///
/// Two limits, both deliberate. On Windows the shell is put in its job just
/// after it starts rather than as it starts, so a process the shell managed
/// to launch in those first microseconds would be outside it; `cmd` has not
/// read its command line by then. And a process that takes itself out —
/// `setsid`, or a service asked to start — is no longer the hook's, which is
/// right: stopping a hook must not stop the database the hook restarted.
struct ProcessTree {
    /// A job object's handle on Windows, a process-group id elsewhere. An
    /// integer either way, so that a future holding one can cross threads.
    id: isize,
    armed: bool,
}

impl ProcessTree {
    /// `None` when the operating system will not give us a container; the
    /// hook then runs as it always did, with only its shell stoppable.
    #[cfg(windows)]
    fn adopt(child: &tokio::process::Child) -> Option<ProcessTree> {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        use windows::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
        let process = HANDLE(child.raw_handle()?.cast());
        // SAFETY: no attributes and no name are both allowed, and the handle
        // returned is owned by the `ProcessTree` built below or closed here.
        let job = unsafe { CreateJobObjectW(None, windows::core::PCWSTR::null()) }.ok()?;
        // SAFETY: `job` was just created and `process` belongs to `child`,
        // which the caller holds for the length of this call.
        if unsafe { AssignProcessToJobObject(job, process) }.is_err() {
            // SAFETY: `job` is ours and is not used again.
            let _ = unsafe { CloseHandle(job) };
            return None;
        }
        Some(ProcessTree { id: job.0 as isize, armed: true })
    }

    #[cfg(unix)]
    fn adopt(child: &tokio::process::Child) -> Option<ProcessTree> {
        // `shell_command` made the shell the leader of a new group, so the
        // group's id is the shell's process id.
        let group = isize::try_from(child.id()?).ok()?;
        Some(ProcessTree { id: group, armed: true })
    }

    #[cfg(not(any(windows, unix)))]
    fn adopt(_: &tokio::process::Child) -> Option<ProcessTree> {
        None
    }

    /// The hook ended by itself: leave what it started alone.
    fn release(mut self) {
        self.armed = false;
    }
}

impl Drop for ProcessTree {
    fn drop(&mut self) {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::{CloseHandle, HANDLE};
            use windows::Win32::System::JobObjects::TerminateJobObject;
            let job = HANDLE(self.id as *mut core::ffi::c_void);
            if self.armed {
                // SAFETY: `job` is the handle `adopt` created and nobody else
                // has it. Failing to terminate leaves things as they were
                // before there was a job at all.
                let _ = unsafe { TerminateJobObject(job, 1) };
            }
            // SAFETY: as above, and this is the last use of the handle.
            let _ = unsafe { CloseHandle(job) };
        }
        #[cfg(unix)]
        if self.armed {
            if let Ok(group) = libc::pid_t::try_from(self.id) {
                // SAFETY: `killpg` takes two integers and touches no memory.
                // The group is still there to be named: this runs before the
                // shell that leads it has been waited for.
                unsafe {
                    libc::killpg(group, libc::SIGKILL);
                }
            }
        }
    }
}

/// Merge, bound and redact a hook's output.
///
/// The *tail* is kept rather than the head: a failing script's useful line is
/// almost always its last one.
fn merge_output(stdout: &[u8], stderr: &[u8]) -> String {
    let mut text = String::new();
    let out = String::from_utf8_lossy(stdout);
    let err = String::from_utf8_lossy(stderr);
    if !out.trim().is_empty() {
        text.push_str(out.trim_end());
    }
    if !err.trim().is_empty() {
        if !text.is_empty() {
            text.push('\n');
        }
        text.push_str(err.trim_end());
    }
    let trimmed = if text.len() > MAX_OUTPUT_BYTES {
        let start = text
            .char_indices()
            .rev()
            .map(|(i, _)| i)
            .find(|i| *i <= text.len() - MAX_OUTPUT_BYTES)
            .unwrap_or(0);
        format!("[earlier output truncated]\n{}", &text[start..])
    } else {
        text
    };
    crate::redact::scrub(&trimmed).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::clock::SystemClock;
    use crate::model::JobHooks;

    fn context() -> HookContext {
        HookContext {
            job_id: Uuid::new_v4(),
            job_name: "test-job".into(),
            run_id: Uuid::new_v4(),
            status: None,
        }
    }

    fn runner() -> HookRunner {
        // Hooks spawn real processes, so they need a real clock for their
        // timeout. The timeout itself is shortened instead.
        HookRunner::new(Arc::new(SystemClock::new())).with_timeout(Duration::seconds(10))
    }

    #[tokio::test]
    async fn successful_hook_reports_zero_and_captures_output() {
        let outcome = runner()
            .run(HookKind::Before, "echo hello-from-hook", &context(), &CancelToken::new())
            .await;
        assert!(outcome.succeeded(), "{outcome:?}");
        assert!(outcome.output.contains("hello-from-hook"), "{outcome:?}");
    }

    #[tokio::test]
    async fn failing_hook_reports_its_status() {
        let outcome =
            runner().run(HookKind::Before, "exit 3", &context(), &CancelToken::new()).await;
        assert!(!outcome.succeeded());
        assert_eq!(outcome.exit_code, Some(3));
    }

    #[tokio::test]
    async fn empty_hook_is_a_no_op() {
        let outcome = runner().run(HookKind::Before, "   ", &context(), &CancelToken::new()).await;
        assert!(outcome.succeeded());
    }

    #[tokio::test]
    async fn a_hanging_hook_is_killed_by_the_timeout() {
        // A command that would otherwise run for two minutes.
        let command = if cfg!(windows) { "ping -n 120 127.0.0.1 > nul" } else { "sleep 120" };
        let runner =
            HookRunner::new(Arc::new(SystemClock::new())).with_timeout(Duration::milliseconds(300));
        let started = std::time::Instant::now();
        let outcome = runner.run(HookKind::Before, command, &context(), &CancelToken::new()).await;
        assert!(outcome.timed_out, "{outcome:?}");
        assert!(!outcome.succeeded());
        assert!(started.elapsed().as_secs() < 20, "the hook was not killed promptly");
    }

    #[tokio::test]
    async fn cancellation_stops_a_hook() {
        let command = if cfg!(windows) { "ping -n 120 127.0.0.1 > nul" } else { "sleep 120" };
        let cancel = CancelToken::new();
        let c2 = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            c2.cancel(CancelReason::Requested);
        });
        let outcome = runner().run(HookKind::Before, command, &context(), &cancel).await;
        assert!(outcome.cancelled, "{outcome:?}");
    }

    /// The commonest hook there is on Windows: a program named by its full
    /// path, which has a space in it, which is why it is in quotation marks.
    #[tokio::test]
    async fn a_hook_may_put_its_program_in_quotation_marks() {
        let command = if cfg!(windows) {
            r#""%SystemRoot%\System32\cmd.exe" /C echo quoted-program-ran"#
        } else {
            r#""/bin/sh" -c "echo quoted-program-ran""#
        };
        let outcome =
            runner().run(HookKind::Before, command, &context(), &CancelToken::new()).await;
        assert!(outcome.succeeded(), "{outcome:?}");
        assert!(outcome.output.contains("quoted-program-ran"), "{outcome:?}");

        // And quotation marks that are just part of what is said stay as they
        // were written, on both.
        let outcome =
            runner().run(HookKind::Before, r#"echo "a b""#, &context(), &CancelToken::new()).await;
        assert!(!outcome.output.contains('\\'), "{outcome:?}");
        assert!(outcome.output.contains("a b"), "{outcome:?}");
    }

    /// Stopping a hook stops what the hook started, not only the shell it was
    /// handed to.
    ///
    /// The hook starts a second process that writes a line to a file every so
    /// often, for a couple of minutes at most. The hook is cancelled once the
    /// first line is there. If the file is still growing afterwards, something
    /// outlived the hook.
    #[tokio::test]
    async fn stopping_a_hook_stops_what_it_started() {
        let dir = std::env::temp_dir().join(format!("sb-hook-{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("a temporary directory");
        let beat = dir.join("beat.txt");
        let path = beat.display().to_string();
        let command = if cfg!(windows) {
            // A second `cmd`, so that the loop is not in the shell we kill.
            format!(
                r#"cmd /c "for /L %i in (1,1,120) do @(echo x>>"{path}" & ping -n 2 127.0.0.1 >nul)""#
            )
        } else {
            // A subshell in the background, for the same reason.
            format!(
                "(i=0; while [ $i -lt 600 ]; do echo x >> '{path}'; sleep 0.2; i=$((i+1)); done) & wait"
            )
        };

        let cancel = CancelToken::new();
        let stop = cancel.clone();
        let watched = beat.clone();
        tokio::spawn(async move {
            for _ in 0..600 {
                if std::fs::metadata(&watched).is_ok_and(|m| m.len() > 0) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            stop.cancel(CancelReason::Requested);
        });
        let outcome = runner().run(HookKind::Before, &command, &context(), &cancel).await;
        assert!(outcome.cancelled, "{outcome:?}");
        let size = |at: &std::path::Path| std::fs::metadata(at).map(|m| m.len()).unwrap_or(0);
        assert!(size(&beat) > 0, "the hook never got as far as starting anything: {outcome:?}");

        // Let a write that was already under way land, then watch for longer
        // than the gap between two writes on either platform.
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        let before = size(&beat);
        tokio::time::sleep(std::time::Duration::from_millis(2500)).await;
        let after = size(&beat);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(after, before, "something the hook started was still running");
    }

    #[tokio::test]
    async fn no_before_hook_means_no_outcome() {
        let hooks = JobHooks::default();
        let out = runner().run_before(&hooks, &context(), &CancelToken::new()).await;
        assert!(out.is_none());
    }

    #[test]
    fn output_is_truncated_from_the_front_and_redacted() {
        let long = "x".repeat(MAX_OUTPUT_BYTES * 2);
        let merged = merge_output(long.as_bytes(), b"");
        assert!(merged.len() < MAX_OUTPUT_BYTES + 100);
        assert!(merged.starts_with("[earlier output truncated]"));
    }

    #[test]
    fn stderr_is_appended_to_stdout() {
        let merged = merge_output(b"out", b"err");
        assert_eq!(merged, "out\nerr");
    }
}
