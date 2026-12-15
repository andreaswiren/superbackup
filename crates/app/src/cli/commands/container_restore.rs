//! Putting a containers or a WSL backup back, from the command line.
//!
//! Four commands and two rules.
//!
//! **The plan is always asked for first, and always shown.** `restore-plan`
//! prints it and stops. `restore` asks for the very same plan, prints it, and
//! only then sends the restore — so what was printed is what the daemon was
//! told to do, not something worked out a second time here.
//!
//! **Removing is said twice, and both times by the person.** A plan lists
//! what it would remove only when the command line carried the option that
//! says to (`--replace`, `--replace-volumes`). `restore` prints that list to
//! the terminal before it sends anything, and sends the list's own keys back
//! with the request; the daemon refuses a restore that would remove
//! something its request did not name. There is no question to answer here:
//! a script cannot answer one, and a question a script answers with `yes |`
//! protects nothing. The option is the consent.
//!
//! Nothing in a reply can hold the value of an environment variable or a
//! label, so nothing here can print one. What the daemon does say — names
//! chosen by whoever made the container — is printed as text: control
//! characters are replaced before they reach a terminal.

use std::collections::BTreeSet;
use std::time::Duration;

use superbackup_core::containers::restore::{
    ContainerRestoreOptions, PlanCheck, ReplaceRow, RestoreChoice, RestorePlanReply, RestoreStepRow,
};
use superbackup_core::containers::wsl::DistroName;
use superbackup_core::containers::wsl_restore::{
    WslRestoreChoice, WslRestoreOptions, WslRestorePlanReply,
};
use superbackup_core::error::ErrorCode;
use superbackup_core::ipc::protocol::{Reply, Request};
use superbackup_core::ipc::{StreamItem, Topic};
use superbackup_core::model::{Job, JobContent};
use superbackup_core::state::{Event, Severity};
use uuid::Uuid;

use crate::cli::args::{ContainersRestoreArgs, WhichBackupArgs, WslRestoreArgs};
use crate::cli::client::{reply, Daemon};
use crate::cli::context::Ctx;
use crate::cli::format::{self, Cell, Colour, Column, Table};
use crate::cli::output::{CliError, CliResult, Outcome};

/// How long the client waits for a plan.
///
/// A plan fetches the backup's description from the repository, and a
/// repository can be on the other side of a slow line.
pub(super) const PLAN_WAIT_SECS: u64 = 180;

/// What an engine or a backup says, as text a terminal only prints.
fn plain(text: &str) -> String {
    text.chars().map(|c| if c.is_control() && c != '\t' { ' ' } else { c }).collect()
}

fn short(id: &str) -> String {
    id.chars().take(12).collect()
}

// ---------------------------------------------------------------------------
// What was asked for
// ---------------------------------------------------------------------------

/// The job a backup belongs to and the destination to read it from.
fn which(
    daemon: &Daemon,
    backup: &WhichBackupArgs,
    wanted: JobContent,
    family: &str,
) -> CliResult<(Job, Option<String>)> {
    let job = super::resolve_job(daemon, &backup.job)?;
    if job.content != wanted {
        return Err(CliError::usage(format!(
            "{} backs up {}, so there is no {} backup of it to restore",
            job.name,
            job.content.noun(),
            wanted.noun()
        ))
        .with_hint(if job.content == JobContent::Files {
            format!("Files are restored with `superbackup restore {} --to DIR`.", job.name)
        } else {
            format!("`superbackup {family} restore-plan --help` says what this restores.")
        }));
    }
    let destination = match &backup.destination {
        Some(name) => Some(super::resolve_destination(daemon, name)?.id.to_string()),
        None => None,
    };
    Ok((job, destination))
}

/// `OLD:NEW`, both ports.
fn port_pair(text: &str) -> CliResult<(u16, u16)> {
    let refused = || {
        CliError::usage(format!("`--port {text}` is not two port numbers"))
            .with_hint("Write it as OLD:NEW, for example `--port 5432:5433`.")
    };
    let (old, new) = text.split_once(':').ok_or_else(refused)?;
    let port = |p: &str| p.trim().parse::<u16>().ok().filter(|p| *p != 0);
    match (port(old), port(new)) {
        (Some(old), Some(new)) => Ok((old, new)),
        _ => Err(refused()),
    }
}

fn container_options(args: &ContainersRestoreArgs) -> CliResult<ContainerRestoreOptions> {
    let mut options = ContainerRestoreOptions {
        choice: if args.replace {
            RestoreChoice::Replace
        } else if args.volumes_only {
            RestoreChoice::VolumesOnly
        } else if args.image_only {
            RestoreChoice::ImagesOnly
        } else if args.extract.is_some() {
            RestoreChoice::Extract
        } else {
            RestoreChoice::AsNew
        },
        start: args.start,
        replace_volumes: args.replace_volumes,
        pull: args.pull,
        target: args.extract.as_deref().map(super::objects::absolute),
        safety_copy: !args.no_safety_copy,
        ..ContainerRestoreOptions::default()
    };
    if args.no_safety_copy && !options.replaces_existing() {
        return Err(CliError::usage(
            "--no-safety-copy goes with --replace or --replace-volumes: nothing else deletes a \
             volume",
        ));
    }
    if let Some(suffix) = &args.suffix {
        options.container_suffix = suffix.clone();
        options.volume_suffix = suffix.clone();
    }
    for pair in &args.ports {
        let (old, new) = port_pair(pair)?;
        if options.ports.insert(old, new).is_some() {
            return Err(CliError::usage(format!("port {old} is given a new port twice")));
        }
    }
    options.validate().map_err(CliError::usage)?;
    Ok(options)
}

fn wsl_options(args: &WslRestoreArgs) -> CliResult<WslRestoreOptions> {
    // A name reaches `wsl.exe` as an argument. The daemon holds it to WSL's
    // own rule before it builds one; saying so here costs no round trip.
    if let Some(name) = &args.name {
        DistroName::parse(name).map_err(|e| CliError::usage(e.to_string()))?;
    }
    Ok(WslRestoreOptions {
        choice: if args.save.is_some() {
            WslRestoreChoice::SaveExport
        } else if args.replace {
            WslRestoreChoice::Replace
        } else {
            WslRestoreChoice::AsNew
        },
        name: args.name.clone(),
        location: args.to.as_deref().map(super::objects::absolute),
        default_user: !args.as_root,
        start: args.start,
        safety_copy: !args.no_safety_copy,
        target: args.save.as_deref().map(super::objects::absolute),
    })
}

// ---------------------------------------------------------------------------
// Printing a plan
// ---------------------------------------------------------------------------

/// The command-line spelling of a choice a plan offers.
///
/// A plan names its choices the way a request spells them, because the
/// window sends requests. A person at a terminal types options.
fn flag_for(option: &str) -> &str {
    match option {
        "choice=replace" => "--replace",
        "choice=as_new" => "leave out --replace",
        "choice=volumes_only" => "--volumes-only",
        "safety_copy=false" => "--no-safety-copy",
        "ports" => "--port OLD:NEW",
        "start=false" => "leave out --start",
        "pull=true" => "--pull",
        "name" => "--as NEWNAME",
        other => other,
    }
}

fn free_text(free: Option<u64>) -> String {
    match free {
        Some(free) => format!("{} is free there", format::bytes(free)),
        None => "how much is free there could not be read".to_string(),
    }
}

fn print_steps(ctx: &mut Ctx, steps: &[RestoreStepRow]) {
    if steps.is_empty() {
        return;
    }
    ctx.ui.blank();
    ctx.ui.heading("In this order");
    for (n, step) in steps.iter().enumerate() {
        ctx.ui.line(format!("  {:>2}. {}", n + 1, plain(&step.text)));
    }
}

fn print_checks(ctx: &mut Ctx, checks: &[PlanCheck]) {
    if checks.is_empty() {
        return;
    }
    ctx.ui.blank();
    ctx.ui.heading("Checked");
    // Lines, not a table: a table shortens what does not fit, and a
    // sentence that says why a restore is blocked is not to be shortened.
    for check in checks {
        let (word, colour) = match check.level.as_str() {
            "ok" => ("ok", None),
            "info" => ("note", None),
            "warning" => ("warning", Some(Colour::Yellow)),
            "destructive" => ("REMOVES", Some(Colour::Red)),
            "blocked" => ("BLOCKED", Some(Colour::Red)),
            other => (other, None),
        };
        let line = format!("  {:<8} {}", plain(word), plain(&check.text));
        match colour {
            Some(colour) => ctx.ui.coloured(colour, &line),
            None => ctx.ui.line(line),
        }
        for choice in &check.choices {
            ctx.ui.line(format!(
                "  {:<8}   {}: {}",
                "",
                flag_for(&choice.option),
                plain(&choice.text)
            ));
        }
    }
}

fn print_replaces(ctx: &mut Ctx, replaces: &[ReplaceRow]) {
    if replaces.is_empty() {
        return;
    }
    ctx.ui.blank();
    ctx.ui.heading("Removed first, and not recoverable");
    for row in replaces {
        ctx.ui.coloured(Colour::Red, &format!("  - {}", plain(&row.text)));
    }
}

fn print_the_rest(ctx: &mut Ctx, notes: &[String], warnings: &[String], refusal: Option<&str>) {
    for note in notes {
        ctx.ui.note(plain(note));
    }
    for warning in warnings {
        ctx.ui.warn(plain(warning));
    }
    if let Some(refusal) = refusal {
        ctx.ui.warn(format!(
            "a restore started now would stop before touching anything: {}",
            plain(refusal)
        ));
    }
}

/// `refusal_too`: say the plan's refusal as a warning. `restore-plan` does;
/// `restore` does not, because there it is the error the command ends with.
fn print_container_plan(ctx: &mut Ctx, job: &Job, plan: &RestorePlanReply, refusal_too: bool) {
    let pad = 14;
    let extracting = plan.choice == RestoreChoice::Extract;
    let onto = plan.restoring_to.as_ref().map(|e| plain(&e.label));
    ctx.ui.heading(&match (&onto, extracting) {
        (_, true) => format!("{}: its backup, written into a folder", job.name),
        (Some(onto), false) => format!("{}: its backup, onto {onto}", job.name),
        (None, false) => format!("{}: its backup", job.name),
    });
    ctx.ui.line("  What a restore started now would do. Nothing has been changed.");
    ctx.ui.blank();

    ctx.ui.field(
        "Backup",
        format!("{} taken {}", short(&plan.snapshot), plain(&plan.taken_at)),
        pad,
    );
    if !plan.summary.is_empty() {
        ctx.ui.field("Holds", plain(&plan.summary), pad);
    }
    let engine = |e: &superbackup_core::containers::restore::EngineNote| {
        format!("{} ({}/{}, version {})", plain(&e.label), plain(&e.os), plain(&e.arch), {
            if e.version.is_empty() {
                "unknown".to_string()
            } else {
                plain(&e.version)
            }
        })
    };
    ctx.ui.field("Made on", engine(&plan.backed_up_on), pad);
    if let Some(to) = &plan.restoring_to {
        ctx.ui.field(
            "Restoring to",
            if plan.same_engine { "the same engine".to_string() } else { engine(to) },
            pad,
        );
    }
    ctx.ui.field(
        "Local disk",
        format!(
            "{} needed in {} to fetch the backup; {}",
            format::bytes(plan.staging_bytes),
            plain(&plan.staging_dir),
            free_text(plan.staging_free_bytes)
        ),
        pad,
    );
    if !extracting {
        ctx.ui.field(
            "On the engine",
            format!(
                "{}{} written",
                if plan.unknown_sizes > 0 { "at least " } else { "about " },
                format::bytes(plan.engine_bytes)
            ),
            pad,
        );
    }

    ctx.ui.blank();
    let mut table = Table::new(vec![
        Column::new(""),
        Column::new("what"),
        Column::new("name").flex(),
        Column::new("in the backup").flex(),
        Column::new("size").right(),
        Column::new("what happens").flex(),
    ])
    .empty_note("Nothing would be created: everything this restore needs is already there.");
    for item in &plan.items {
        let removed = item.sign == "-";
        let cell = |text: String| {
            if removed {
                Cell::coloured(text, Colour::Red)
            } else {
                Cell::new(text)
            }
        };
        table.push(vec![
            cell(plain(&item.sign)),
            cell(plain(&item.kind)),
            cell(plain(&item.name)),
            Cell::new(match &item.from {
                Some(from) if *from != item.name => plain(from),
                _ => String::new(),
            }),
            Cell::new(item.bytes.map(format::bytes).unwrap_or_default()),
            cell(plain(&item.detail)),
        ]);
    }
    ctx.ui.table(&table);

    print_steps(ctx, &plan.steps);
    print_checks(ctx, &plan.checks);
    print_replaces(ctx, &plan.replaces);
    if !plan.starts.is_empty() || !plan.left_stopped.is_empty() {
        ctx.ui.blank();
        if !plan.starts.is_empty() {
            let names: Vec<String> = plan.starts.iter().map(|n| plain(n)).collect();
            ctx.ui.field("Started", names.join(", "), pad);
        }
        if !plan.left_stopped.is_empty() {
            let names: Vec<String> = plan.left_stopped.iter().map(|n| plain(n)).collect();
            ctx.ui.field("Left stopped", names.join(", "), pad);
        }
    }
    let refusal = plan.refusal.as_deref().filter(|_| refusal_too);
    print_the_rest(ctx, &plan.notes, &plan.warnings, refusal);
}

fn print_wsl_plan(ctx: &mut Ctx, job: &Job, plan: &WslRestorePlanReply, refusal_too: bool) {
    let pad = 14;
    let distro = plain(&plan.distro);
    let name = plain(&plan.name);
    ctx.ui.heading(&match plan.choice {
        WslRestoreChoice::SaveExport => {
            format!("{}: the export of {distro}, written to a file", job.name)
        }
        WslRestoreChoice::Replace => {
            format!("{}: the backup of {distro}, in place of the distribution {name}", job.name)
        }
        WslRestoreChoice::AsNew => {
            format!("{}: the backup of {distro}, as a new distribution {name}", job.name)
        }
    });
    ctx.ui.line("  What a restore started now would do. Nothing has been changed.");
    ctx.ui.blank();

    ctx.ui.field(
        "Backup",
        format!("{} taken {}", short(&plan.snapshot), plain(&plan.taken_at)),
        pad,
    );
    let size = match (plan.archive_bytes, plan.disk_bytes) {
        (Some(archive), Some(disk)) => format!(
            "an export of {}; its disk was {} when it was backed up",
            format::bytes(archive),
            format::bytes(disk)
        ),
        (Some(archive), None) => format!("an export of {}", format::bytes(archive)),
        (None, _) => "its size was not recorded".to_string(),
    };
    ctx.ui.field("Holds", size, pad);
    if plan.choice == WslRestoreChoice::SaveExport {
        ctx.ui.field("Written to", plain(&plan.location), pad);
    } else {
        ctx.ui.field("Registered as", &name, pad);
        if !plan.location.is_empty() {
            ctx.ui.field("Its disk", format!("in {}", plain(&plan.location)), pad);
        }
        ctx.ui.field(
            "Opens as",
            match &plan.opens_as {
                Some(user) => plain(user),
                None => "root, as every import does".to_string(),
            },
            pad,
        );
        if let (Some(then), Some(now)) = (&plan.wsl_then, &plan.wsl_now) {
            if then != now {
                ctx.ui.field(
                    "WSL",
                    format!("{} when it was backed up, {} here", plain(then), plain(now)),
                    pad,
                );
            }
        }
    }
    ctx.ui.field(
        "Local disk",
        match plan.staging_bytes {
            Some(bytes) => format!(
                "{} needed in {} to fetch the backup; {}",
                format::bytes(bytes),
                plain(&plan.staging_dir),
                free_text(plan.staging_free_bytes)
            ),
            None => format!(
                "the export's size is not known, so neither is what {} needs; {}",
                plain(&plan.staging_dir),
                free_text(plan.staging_free_bytes)
            ),
        },
        pad,
    );
    if let Some(bytes) = plan.location_bytes {
        ctx.ui.field(
            "Room for it",
            format!(
                "about {} needed; {}",
                format::bytes(bytes),
                free_text(plan.location_free_bytes)
            ),
            pad,
        );
    }
    if let Some(copy) = &plan.safety_copy {
        ctx.ui.field("Safety copy", plain(copy), pad);
    }

    print_steps(ctx, &plan.steps);
    print_checks(ctx, &plan.checks);
    print_replaces(ctx, &plan.replaces);
    let refusal = plan.refusal.as_deref().filter(|_| refusal_too);
    print_the_rest(ctx, &plan.notes, &plan.warnings, refusal);
}

// ---------------------------------------------------------------------------
// The four commands
// ---------------------------------------------------------------------------

fn container_plan(
    daemon: &Daemon,
    job: &Job,
    destination: Option<String>,
    args: &ContainersRestoreArgs,
    options: &ContainerRestoreOptions,
) -> CliResult<RestorePlanReply> {
    reply!(
        daemon,
        Request::ContainersRestorePlan {
            job: Some(job.id.to_string()),
            destination,
            snapshot: args.backup.snapshot.clone(),
            engine: args.engine.clone(),
            only: (!args.only.is_empty()).then(|| args.only.clone()),
            options: Some(Box::new(options.clone())),
        },
        ContainerRestorePlan
    )
}

pub(super) fn containers_plan(
    ctx: &mut Ctx,
    daemon: &Daemon,
    args: ContainersRestoreArgs,
) -> CliResult<Outcome> {
    let options = container_options(&args)?;
    let (job, destination) = which(daemon, &args.backup, JobContent::Containers, "containers")?;
    let plan = container_plan(daemon, &job, destination, &args, &options)?;
    print_container_plan(ctx, &job, &plan, true);
    Outcome::data(plan)
}

pub(super) fn containers_restore(
    ctx: &mut Ctx,
    daemon: &Daemon,
    args: ContainersRestoreArgs,
) -> CliResult<Outcome> {
    let options = container_options(&args)?;
    let (job, destination) = which(daemon, &args.backup, JobContent::Containers, "containers")?;
    let plan = container_plan(daemon, &job, destination.clone(), &args, &options)?;
    print_container_plan(ctx, &job, &plan, false);
    refuse_if_refused(plan.refusal.as_deref(), "containers", &job)?;
    say_what_it_allows(ctx, &plan.checks);
    let replaces = say_what_goes(ctx, &plan.replaces);
    say_what_is_kept(ctx, &plan);

    let request = Request::ContainersRestore {
        job: Some(job.id.to_string()),
        destination,
        snapshot: Some(plan.snapshot.clone()),
        engine: args.engine.clone(),
        only: (!args.only.is_empty()).then(|| args.only.clone()),
        options: Some(Box::new(options)),
        replaces: (!replaces.is_empty()).then_some(replaces),
    };
    let what = format!("the restore of {}", job.name);
    let (run_id, mut ended) = start_and_follow(ctx, daemon, request, &what)?;
    ended.said_already = plan.notes.clone();
    report(ctx, run_id, serde_json::to_value(&plan).unwrap_or_default(), ended, print_restored)
}

pub(super) fn wsl_plan(ctx: &mut Ctx, daemon: &Daemon, args: WslRestoreArgs) -> CliResult<Outcome> {
    let options = wsl_options(&args)?;
    let (job, destination) = which(daemon, &args.backup, JobContent::Wsl, "wsl")?;
    let plan = wsl_plan_of(daemon, &job, destination, &args, &options)?;
    print_wsl_plan(ctx, &job, &plan, true);
    Outcome::data(plan)
}

fn wsl_plan_of(
    daemon: &Daemon,
    job: &Job,
    destination: Option<String>,
    args: &WslRestoreArgs,
    options: &WslRestoreOptions,
) -> CliResult<WslRestorePlanReply> {
    reply!(
        daemon,
        Request::WslRestorePlan {
            job: Some(job.id.to_string()),
            destination,
            snapshot: args.backup.snapshot.clone(),
            distro: args.distro.clone(),
            options: Some(Box::new(options.clone())),
        },
        WslRestorePlan
    )
}

pub(super) fn wsl_restore(
    ctx: &mut Ctx,
    daemon: &Daemon,
    args: WslRestoreArgs,
) -> CliResult<Outcome> {
    let options = wsl_options(&args)?;
    if args.name.is_none() && !args.replace && args.save.is_none() {
        return Err(CliError::usage(
            "say what to call the imported distribution with `--as NEWNAME`",
        )
        .with_hint(format!(
            "`superbackup wsl restore-plan {}` proposes a name. To take the place of the \
             existing distribution instead, that is `--replace`.",
            args.backup.job
        )));
    }
    let (job, destination) = which(daemon, &args.backup, JobContent::Wsl, "wsl")?;
    let plan = wsl_plan_of(daemon, &job, destination.clone(), &args, &options)?;
    print_wsl_plan(ctx, &job, &plan, false);
    refuse_if_refused(plan.refusal.as_deref(), "wsl", &job)?;
    let replaces = say_what_goes(ctx, &plan.replaces);

    let request = Request::WslRestore {
        job: Some(job.id.to_string()),
        destination,
        snapshot: Some(plan.snapshot.clone()),
        distro: args.distro.clone(),
        options: Some(Box::new(options)),
        replaces: (!replaces.is_empty()).then_some(replaces),
    };
    let what = format!("the restore of {}", job.name);
    let (run_id, mut ended) = start_and_follow(ctx, daemon, request, &what)?;
    ended.said_already = plan.notes.clone();
    report(ctx, run_id, serde_json::to_value(&plan).unwrap_or_default(), ended, print_imported)
}

/// A plan that says it would refuse is not sent to be refused.
fn refuse_if_refused(refusal: Option<&str>, family: &str, job: &Job) -> CliResult<()> {
    match refusal {
        None => Ok(()),
        Some(refusal) => Err(CliError::usage(plain(refusal)).with_hint(format!(
            "Nothing was sent. `superbackup {family} restore-plan {}` with the same options \
             shows what stands in the way and what gets past it.",
            job.name
        ))),
    }
}

/// Print what is about to be removed, and give back the keys that name it.
///
/// On stderr, and not silenced by `--quiet` or `--json`: this is the line a
/// person must be able to find afterwards in whatever captured the run.
fn say_what_goes(ctx: &mut Ctx, replaces: &[ReplaceRow]) -> Vec<String> {
    if replaces.is_empty() {
        return Vec::new();
    }
    ctx.ui.announce("This restore removes, and what is removed cannot be brought back:");
    for row in replaces {
        ctx.ui.announce(format!("  - {}", plain(&row.text)));
    }
    replaces.iter().map(|row| row.key.clone()).collect()
}

/// Print what the containers about to be created are allowed that an
/// ordinary container is not: the plan's `privilege` checks.
///
/// On stderr, and not silenced by `--quiet` or `--json`, as what is removed
/// is: a container that is handed the engine's socket is as much to be found
/// afterwards as a volume that was deleted.
fn say_what_it_allows(ctx: &mut Ctx, checks: &[PlanCheck]) {
    let powers: Vec<&PlanCheck> = checks.iter().filter(|c| c.code == "privilege").collect();
    if powers.is_empty() {
        return;
    }
    ctx.ui.announce(
        "This restore creates containers that are allowed more than an ordinary container is:",
    );
    for check in powers {
        ctx.ui.announce(format!("  - {}", plain(&check.text)));
    }
}

/// Print where each volume about to be deleted is copied first, or that it
/// is not. On stderr, with what is removed.
fn say_what_is_kept(ctx: &mut Ctx, plan: &RestorePlanReply) {
    let deleted = plan.replaces.iter().any(|row| row.key.starts_with("volume:"));
    if !deleted {
        return;
    }
    if plan.safety_copies.is_empty() {
        ctx.ui.announce(
            "No copy of a deleted volume is kept (--no-safety-copy): this backup is then the \
             only copy of what was in it.",
        );
        return;
    }
    ctx.ui.announce(
        "Each volume is copied to a file first. The file is not encrypted, and superbackup \
         never deletes it:",
    );
    for copy in &plan.safety_copies {
        ctx.ui.announce(format!("  - {} -> {}", plain(&copy.volume), plain(&copy.file)));
    }
}

// ---------------------------------------------------------------------------
// Following a restore
// ---------------------------------------------------------------------------

/// How a restore ended, read from its events.
///
/// A restore is not a run of a job: it is not in `status`'s list of runs and
/// leaves no row in the history, exactly as a restore of files does not. Its
/// record is the activity log, so that is what is followed.
#[derive(Debug, Default)]
struct Ended {
    finished: bool,
    failed: Option<String>,
    cancelled: bool,
    /// The sentence the daemon wrote when it was done.
    said: Option<String>,
    /// What was made, as `containers.restored` or `wsl.restored` carried it.
    result: Option<serde_json::Value>,
    /// What an extract wrote.
    extracted: Option<serde_json::Value>,
    /// What a restore that did not finish left on the engine.
    left: Option<serde_json::Value>,
    seen: BTreeSet<Uuid>,
    /// Notes the plan carried, which were printed with it.
    said_already: Vec<String>,
}

impl Ended {
    fn over(&self) -> bool {
        self.finished || self.failed.is_some()
    }

    /// Take one event of this restore. Returns what should be shown now.
    fn take(&mut self, event: &Event) -> Option<Shown> {
        if !self.seen.insert(event.id) {
            return None;
        }
        match event.kind.as_str() {
            "restore.finished" => {
                self.finished = true;
                None
            }
            "restore.failed" => {
                self.failed = Some(event.message.clone());
                self.cancelled =
                    event.fields.get("cancelled").and_then(|v| v.as_bool()).unwrap_or(false);
                if let Some(left) = event.fields.get("left") {
                    self.left = Some(left.clone());
                }
                None
            }
            "containers.restored" | "wsl.restored" => {
                self.said = Some(event.message.clone());
                self.result = event.fields.get("result").cloned();
                self.extracted = event.fields.get("extracted").cloned();
                None
            }
            "restore.phase" => Some(Shown::Step(event.message.clone())),
            _ if event.severity >= Severity::Warning => Some(Shown::Warning(event.message.clone())),
            _ => None,
        }
    }
}

enum Shown {
    Step(String),
    Warning(String),
}

fn show(ctx: &mut Ctx, shown: Option<Shown>) {
    match shown {
        Some(Shown::Step(text)) => {
            ctx.ui.clear_transient();
            ctx.ui.note(plain(&text));
        }
        Some(Shown::Warning(text)) => {
            ctx.ui.clear_transient();
            ctx.ui.warn(plain(&text));
        }
        None => {}
    }
}

/// Send the restore and wait for it to end.
///
/// The stream is opened before the request is sent, so the first event of
/// the restore cannot be missed; a slow poll of the recent events stands
/// behind it, for a client that was not sent the one that said "finished".
fn start_and_follow(
    ctx: &mut Ctx,
    daemon: &Daemon,
    request: Request,
    what: &str,
) -> CliResult<(Uuid, Ended)> {
    let mut subscription = daemon.subscribe(vec![Topic::Events, Topic::Progress])?;
    let started = reply!(daemon, request, Started)?;
    let run_id = started.run_id;
    if let Some(note) = &started.note {
        ctx.ui.note(plain(note));
    }
    ctx.ui.note(format!("Waiting for {what} to finish. Press Ctrl-C to stop waiting."));

    let mut ended = Ended::default();
    let mut interrupted = false;
    let mut lost = false;
    daemon.block_on(async {
        let mut poll = tokio::time::interval(Duration::from_secs(2));
        poll.tick().await; // the first tick is immediate
        loop {
            if ended.over() {
                return;
            }
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {
                    interrupted = true;
                    return;
                }
                item = subscription.next() => {
                    match item {
                        Some(StreamItem::Event { event }) if event.run_id == Some(run_id) => {
                            let shown = ended.take(&event);
                            show(ctx, shown);
                        }
                        Some(StreamItem::Progress { run_id: id, progress, .. }) if id == run_id => {
                            if let Some(doing) = &progress.current_path {
                                let text = match progress.fraction() {
                                    Some(f) => format!(
                                        "{}  {} {}",
                                        plain(doing),
                                        format::progress_bar(Some(f), 20),
                                        format::percent(f)
                                    ),
                                    None => plain(doing),
                                };
                                ctx.ui.progress_line(&text);
                            }
                        }
                        Some(_) => {}
                        None => {
                            lost = true;
                            return;
                        }
                    }
                }
                _ = poll.tick() => {
                    let Ok(Reply::Status(status)) = daemon.client().request(Request::Status {}).await
                    else {
                        continue;
                    };
                    // Oldest first, so the sentence comes before the end.
                    let mut events: Vec<&Event> = status
                        .snapshot
                        .recent_events
                        .iter()
                        .filter(|e| e.run_id == Some(run_id))
                        .collect();
                    events.sort_by_key(|e| e.at);
                    for event in events {
                        let shown = ended.take(event);
                        show(ctx, shown);
                    }
                }
            }
        }
    });
    ctx.ui.clear_transient();

    if interrupted {
        return Err(CliError::new(
            ErrorCode::JobCancelled,
            format!("stopped waiting for {what}; it continues in the background"),
        )
        .with_hint(format!(
            "Stop it with `superbackup stop {run_id}`. How it ends is written to the activity \
             log."
        )));
    }
    if lost && !ended.over() {
        return Err(CliError::new(
            ErrorCode::Ipc,
            format!("the connection was lost while waiting for {what}"),
        )
        .with_hint(
            "The restore may still be running. How it ends is written to the activity log, and \
             `superbackup doctor` says whether it left anything behind.",
        ));
    }
    Ok((run_id, ended))
}

/// Say how it ended, and build the one document `--json` prints.
fn report(
    ctx: &mut Ctx,
    run_id: Uuid,
    plan: serde_json::Value,
    ended: Ended,
    print: fn(&mut Ctx, &Ended),
) -> CliResult<Outcome> {
    if let Some(failed) = &ended.failed {
        ctx.ui.coloured(
            Colour::Red,
            &if ended.cancelled {
                format!("The restore was stopped. {}", plain(failed))
            } else {
                format!("The restore did not finish. {}", plain(failed))
            },
        );
        return Outcome::negative(serde_json::json!({
            "run_id": run_id,
            "plan": plan,
            "failed": failed,
            "cancelled": ended.cancelled,
            "left": ended.left,
        }));
    }
    print(ctx, &ended);
    let mut data = serde_json::Map::new();
    data.insert("run_id".into(), serde_json::json!(run_id));
    data.insert("plan".into(), plan);
    match (&ended.result, &ended.extracted) {
        (_, Some(extracted)) => data.insert("extracted".into(), extracted.clone()),
        (result, None) => {
            data.insert("result".into(), result.clone().unwrap_or(serde_json::Value::Null))
        }
    };
    Outcome::data(serde_json::Value::Object(data))
}

fn texts(value: &serde_json::Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(|v| v.as_array())
        .map(|items| items.iter().filter_map(|v| v.as_str()).map(plain).collect())
        .unwrap_or_default()
}

fn text_of(value: &serde_json::Value, key: &str) -> String {
    value.get(key).and_then(|v| v.as_str()).map(plain).unwrap_or_default()
}

fn rows<'a>(value: &'a serde_json::Value, key: &str) -> &'a [serde_json::Value] {
    value.get(key).and_then(|v| v.as_array()).map(Vec::as_slice).unwrap_or_default()
}

fn print_notes(ctx: &mut Ctx, ended: &Ended, value: &serde_json::Value) {
    let said: Vec<String> = ended.said_already.iter().map(|n| plain(n)).collect();
    for note in texts(value, "notes") {
        if !said.contains(&note) {
            ctx.ui.note(note);
        }
    }
    // Warnings were shown as they happened, from the events that carried
    // them; `--json` has them in the document.
}

/// What a restore onto an engine, or an extract, did.
fn print_restored(ctx: &mut Ctx, ended: &Ended) {
    ctx.ui.line(plain(ended.said.as_deref().unwrap_or("The restore finished.")));

    if let Some(extracted) = &ended.extracted {
        let volumes = rows(extracted, "volumes");
        if !volumes.is_empty() {
            ctx.ui.blank();
            let mut table = Table::new(vec![
                Column::new("volume").flex(),
                Column::new("in").flex(),
                Column::new("files").right(),
                Column::new("size").right(),
                Column::new("not written").flex(),
            ]);
            for v in volumes {
                let number = |key: &str| v.get(key).and_then(|n| n.as_u64()).unwrap_or(0);
                let mut left_out = Vec::new();
                if number("skipped") > 0 {
                    left_out.push(format!(
                        "{} (links, devices, pipes)",
                        format::plural(number("skipped") as usize, "entry", "entries")
                    ));
                }
                if number("unusable_names") > 0 {
                    left_out.push(format!(
                        "{} this computer cannot hold",
                        format::plural(number("unusable_names") as usize, "name", "names")
                    ));
                }
                table.push(vec![
                    Cell::new(text_of(v, "name")),
                    Cell::new(text_of(v, "path")),
                    Cell::new(number("files").to_string()),
                    Cell::new(format::bytes(number("bytes"))),
                    if left_out.is_empty() {
                        Cell::new("")
                    } else {
                        Cell::coloured(left_out.join("; "), Colour::Yellow)
                    },
                ]);
            }
            ctx.ui.table(&table);
        }
        return;
    }

    let Some(result) = &ended.result else { return };
    let made = rows(result, "made");
    if !made.is_empty() {
        ctx.ui.blank();
        let mut table = Table::new(vec![
            Column::new("made"),
            Column::new("name").flex(),
            Column::new("id"),
            Column::new("in the backup").flex(),
        ]);
        for thing in made {
            let name = text_of(thing, "name");
            let from = text_of(thing, "from");
            table.push(vec![
                Cell::new(text_of(thing, "kind")),
                Cell::new(name.clone()),
                Cell::new(short(&text_of(thing, "id"))),
                Cell::new(if from == name { String::new() } else { from }),
            ]);
        }
        ctx.ui.table(&table);
    }
    let pad = 14;
    let images = texts(result, "images");
    if !images.is_empty() {
        ctx.ui.field("Images loaded", images.join(", "), pad);
    }
    for thing in rows(result, "removed") {
        ctx.ui.field(
            "Removed",
            format!("the {} {}", text_of(thing, "kind"), text_of(thing, "name")),
            pad,
        );
    }
    let started = texts(result, "started");
    if !started.is_empty() {
        ctx.ui.field("Started", started.join(", "), pad);
    }
    for row in rows(result, "not_started") {
        ctx.ui.field(
            "Not started",
            format!("{}: {}", text_of(row, "name"), text_of(row, "reason")),
            pad,
        );
    }
    let copies = rows(result, "safety_copies");
    for copy in copies {
        ctx.ui.field(
            "Safety copy",
            format!("the volume {} as it was: {}", text_of(copy, "volume"), text_of(copy, "file")),
            pad,
        );
    }
    if !copies.is_empty() {
        ctx.ui.note(
            "A safety copy is not encrypted, and superbackup never deletes it. Delete it \
             yourself once you are sure of the restore.",
        );
    }
    print_notes(ctx, ended, result);
}

/// What a WSL restore did.
fn print_imported(ctx: &mut Ctx, ended: &Ended) {
    ctx.ui.line(plain(ended.said.as_deref().unwrap_or("The restore finished.")));
    let Some(result) = &ended.result else { return };
    let pad = 14;
    let name = text_of(result, "name");
    if !name.is_empty() {
        ctx.ui.field("Registered as", name, pad);
    }
    let location = text_of(result, "location");
    if !location.is_empty() {
        ctx.ui.field("In", location, pad);
    }
    let opens_as = text_of(result, "opens_as");
    if !opens_as.is_empty() {
        ctx.ui.field("Opens as", opens_as, pad);
    }
    let copy = text_of(result, "safety_copy");
    if !copy.is_empty() {
        ctx.ui.field("Safety copy", copy, pad);
    }
    if result.get("started").and_then(|v| v.as_bool()) == Some(true) {
        ctx.ui.field("Started", "once, and it booted", pad);
    }
    print_notes(ctx, ended, result);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_port_pair_is_two_ports_and_nothing_else() {
        assert_eq!(port_pair("5432:5433").ok(), Some((5432, 5433)));
        assert_eq!(port_pair(" 80 : 8080 ").ok(), Some((80, 8080)));
        for bad in ["", "5432", "5432:", ":5433", "0:1", "1:0", "a:b", "70000:1", "1:2:3"] {
            let refused = port_pair(bad).expect_err(bad);
            assert_eq!(refused.exit_code(), crate::cli::exit::USAGE, "{bad}");
        }
    }

    #[test]
    fn every_choice_a_plan_offers_has_a_spelling_a_person_can_type() {
        for (option, flag) in [
            ("choice=replace", "--replace"),
            ("choice=volumes_only", "--volumes-only"),
            ("safety_copy=false", "--no-safety-copy"),
            ("ports", "--port OLD:NEW"),
            ("pull=true", "--pull"),
            ("name", "--as NEWNAME"),
        ] {
            assert_eq!(flag_for(option), flag);
        }
        // One this version has not heard of is shown as it came, not hidden.
        assert_eq!(flag_for("something=new"), "something=new");
    }

    /// The same event twice — once from the stream and once from the poll
    /// behind it — is taken once, and the end is the end.
    #[test]
    fn an_event_seen_twice_is_taken_once() {
        let run = Uuid::new_v4();
        let warned = Event::warn("restore.warning", "something to know").with_run(run);
        let mut ended = Ended::default();
        assert!(matches!(ended.take(&warned), Some(Shown::Warning(_))));
        assert!(ended.take(&warned).is_none());
        assert!(!ended.over());

        let done = Event::info("containers.restored", "It is back.")
            .with_run(run)
            .with_field("result", serde_json::json!({ "made": [] }));
        assert!(ended.take(&done).is_none());
        assert!(!ended.over(), "the sentence is not the end");
        assert!(ended
            .take(&Event::info("restore.finished", "It is back.").with_run(run))
            .is_none());
        assert!(ended.over());
        assert_eq!(ended.said.as_deref(), Some("It is back."));
        assert!(ended.result.is_some() && ended.failed.is_none());

        let mut failed = Ended::default();
        let event = Event::error("restore.failed", "The engine stopped answering.")
            .with_run(run)
            .with_field("cancelled", false)
            .with_field("left", serde_json::json!({ "made": [{ "kind": "volume" }] }));
        assert!(failed.take(&event).is_none(), "said once, at the end, not as a warning too");
        assert!(failed.over() && !failed.cancelled);
        assert!(failed.left.is_some());
    }
}
