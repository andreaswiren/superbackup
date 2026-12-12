//! Docker containers and WSL distributions, from the command line.
//!
//! Like every other command this is a thin client: the running instance
//! talks to the engine, and what it is prepared to pass on is decided there
//! (`superbackup_core::containers::view`), not here. So there is no flag in
//! this file that could print an environment variable's value — the reply
//! has nowhere to carry one.
//!
//! Two things are this file's own to get right:
//!
//! * **A container is named by its id.** `start`, `stop` and `restart` take
//!   exactly one, checked here before anything is sent and checked again by
//!   the daemon. A name can pass to a different container between `list`
//!   and `stop`; an id cannot. There is no "all".
//! * **What an engine says is printed as text.** Names, statuses and above
//!   all log lines come from whatever is running in the container. Control
//!   characters are replaced before they reach a terminal, so a log cannot
//!   retitle the window or repaint the line above it. `--json` needs no such
//!   care: JSON escapes them.

use std::time::Duration;

use superbackup_core::containers::manifest::VolumeConsistency;
use superbackup_core::containers::view::{
    ContainerRow, DistroKind, DistroRunState, EngineStatus, LogStreamKind, PortRow, WslAvailability,
};
use superbackup_core::ipc::protocol::{
    ContainerActionReply, ContainerVerb, Request, TerminalReply,
};
use superbackup_core::model::{
    Consistency, ContainerSettings, ContainerSource, EngineRef, ImageMode, Selector, VolumeMode,
    WhenRunning, WslSource,
};

use crate::cli::args::{
    BackupPlanArgs, ConsistencyChoice, ContainerHowArgs, ContainerIdArgs, ContainerLogsArgs,
    ContainerSelectArgs, ContainerStopArgs, ContainersCommand, ContainersListArgs,
    ContainersSizesArgs, EngineArg, ImagesChoice, VolumesChoice, WhenRunningChoice, WslCommand,
    WslHowArgs, WslTerminalArgs,
};
use crate::cli::client::{reply, Daemon, Start};
use crate::cli::context::Ctx;
use crate::cli::format::{self, Cell, Colour, Column, Table};
use crate::cli::output::{CliError, CliResult, Outcome};

/// How long the client waits for a start, stop or restart.
///
/// The daemon gives the engine a hundred seconds; a stop with a long grace
/// period really does take most of a minute. The default thirty-second wait
/// would report "the daemon did not answer" about a stop that then succeeds.
const LIFECYCLE_WAIT_SECS: u64 = 110;

/// How long the client waits for a log tail. The daemon gives up at 45 s.
const LOG_WAIT_SECS: u64 = 60;

/// How long `sizes --wait` polls before saying it is still measuring.
const SIZES_WAIT: Duration = Duration::from_secs(300);

pub fn containers(ctx: &mut Ctx, command: ContainersCommand) -> CliResult<Outcome> {
    // Checked before a connection is even opened: a mistyped id should not
    // need a daemon to be told it is one.
    match &command {
        ContainersCommand::Inspect(args)
        | ContainersCommand::Start(args)
        | ContainersCommand::Terminal(args) => container_id(&args.id)?,
        ContainersCommand::Stop(args) | ContainersCommand::Restart(args) => container_id(&args.id)?,
        ContainersCommand::Logs(args) => container_id(&args.id)?,
        _ => {}
    }
    match &command {
        ContainersCommand::Start(_)
        | ContainersCommand::Stop(_)
        | ContainersCommand::Restart(_) => {
            ctx.global.timeout = ctx.global.timeout.max(LIFECYCLE_WAIT_SECS);
        }
        ContainersCommand::Logs(_) => {
            ctx.global.timeout = ctx.global.timeout.max(LOG_WAIT_SECS);
        }
        ContainersCommand::RestorePlan(_) | ContainersCommand::Restore(_) => {
            ctx.global.timeout = ctx.global.timeout.max(super::container_restore::PLAN_WAIT_SECS);
        }
        _ => {}
    }

    // A restore is what somebody runs on a machine they are rebuilding, so
    // it starts the background instance as `superbackup restore` does. The
    // rest only look at an engine, and say so when nothing is running.
    let start = match &command {
        ContainersCommand::RestorePlan(_) | ContainersCommand::Restore(_) => Start::IfNeeded,
        _ => Start::Never,
    };
    let daemon = Daemon::connect(ctx, start)?;
    match command {
        ContainersCommand::Engines => engines(ctx, &daemon),
        ContainersCommand::List(args) => list(ctx, &daemon, args),
        ContainersCommand::Projects(args) => projects(ctx, &daemon, args),
        ContainersCommand::Inspect(args) => inspect(ctx, &daemon, args),
        ContainersCommand::Volumes(args) => volumes(ctx, &daemon, args),
        ContainersCommand::Images(args) => images(ctx, &daemon, args),
        ContainersCommand::Networks(args) => networks(ctx, &daemon, args),
        ContainersCommand::Sizes(args) => sizes(ctx, &daemon, args),
        ContainersCommand::Start(args) => {
            let request = Request::ContainersStart { engine: args.engine.engine, id: args.id };
            act(ctx, &daemon, request)
        }
        ContainersCommand::Stop(ContainerStopArgs { id, engine, grace }) => {
            let request =
                Request::ContainersStop { engine: engine.engine, id, timeout_secs: grace };
            act(ctx, &daemon, request)
        }
        ContainersCommand::Restart(ContainerStopArgs { id, engine, grace }) => {
            let request =
                Request::ContainersRestart { engine: engine.engine, id, timeout_secs: grace };
            act(ctx, &daemon, request)
        }
        ContainersCommand::Logs(args) => logs(ctx, &daemon, args),
        ContainersCommand::Terminal(args) => {
            let request = Request::ContainersTerminal { engine: args.engine.engine, id: args.id };
            terminal(ctx, reply!(daemon, request, Terminal)?)
        }
        ContainersCommand::Plan(args) => containers_plan(ctx, &daemon, args),
        ContainersCommand::RestorePlan(args) => {
            super::container_restore::containers_plan(ctx, &daemon, args)
        }
        ContainersCommand::Restore(args) => {
            super::container_restore::containers_restore(ctx, &daemon, args)
        }
    }
}

pub fn wsl(ctx: &mut Ctx, command: WslCommand) -> CliResult<Outcome> {
    let start = match &command {
        WslCommand::RestorePlan(_) | WslCommand::Restore(_) => {
            ctx.global.timeout = ctx.global.timeout.max(super::container_restore::PLAN_WAIT_SECS);
            Start::IfNeeded
        }
        _ => Start::Never,
    };
    let daemon = Daemon::connect(ctx, start)?;
    match command {
        WslCommand::RestorePlan(args) => super::container_restore::wsl_plan(ctx, &daemon, args),
        WslCommand::Restore(args) => super::container_restore::wsl_restore(ctx, &daemon, args),
        WslCommand::List => wsl_list(ctx, &daemon),
        WslCommand::Terminal(WslTerminalArgs { name, user }) => {
            terminal(ctx, reply!(daemon, Request::WslTerminal { name, user }, Terminal)?)
        }
        WslCommand::Plan(args) => wsl_plan(ctx, &daemon, args),
    }
}

// ---------------------------------------------------------------------------
// The two rules
// ---------------------------------------------------------------------------

/// Refuse anything that is not one container id.
///
/// The same rule the daemon applies. Said here as a usage error, with the
/// command that shows the ids, because the commonest mistake is a name.
fn container_id(id: &str) -> CliResult<()> {
    let id = id.trim();
    if (12..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Ok(());
    }
    Err(CliError::usage(format!(
        "`{}` is not a container id: an id is 12 to 64 hex digits",
        plain(&id.chars().take(80).collect::<String>())
    ))
    .with_hint(
        "`superbackup containers list` prints the id of every container. A container is \
         named by its id and never by its name, and one at a time.",
    ))
}

/// Text from an engine, made safe to print: every control character becomes
/// a space, except a tab, which stays.
fn plain(text: &str) -> String {
    text.chars().map(|c| if c.is_control() && c != '\t' { ' ' } else { c }).collect()
}

fn short(id: &str) -> String {
    let id = id.strip_prefix("sha256:").unwrap_or(id);
    plain(&id.chars().take(12).collect::<String>())
}

fn dash(text: Option<&str>) -> String {
    match text {
        Some(text) if !text.is_empty() => plain(text),
        _ => format::MISSING.to_string(),
    }
}

fn joined(items: &[String]) -> String {
    if items.is_empty() {
        format::MISSING.to_string()
    } else {
        plain(&items.join(", "))
    }
}

fn truncated_warning(ctx: &mut Ctx, truncated: bool, what: &str) {
    if truncated {
        ctx.ui.warn(format!(
            "there were more {what} than fit in one answer, so this list is not all of them"
        ));
    }
}

// ---------------------------------------------------------------------------
// Engines
// ---------------------------------------------------------------------------

fn engines(ctx: &mut Ctx, daemon: &Daemon) -> CliResult<Outcome> {
    let found = reply!(daemon, Request::ContainersEngines {}, ContainerEngines)?;

    let mut table = Table::new(vec![
        Column::new(""),
        Column::new("engine").flex(),
        Column::new("product"),
        Column::new("status"),
        Column::new("version"),
        Column::new("api"),
        Column::new("address").path(),
    ])
    .empty_note(if found.service_account {
        "No Docker engine was found from the service account superbackup is running under."
    } else {
        "No Docker engine was found on this machine."
    });
    for engine in &found.engines {
        let (status, colour) = match engine.status {
            EngineStatus::Ok => ("running", Colour::Green),
            EngineStatus::NotRunning => ("not running", Colour::Dim),
            EngineStatus::PermissionDenied => ("no access", Colour::Yellow),
            EngineStatus::Unsupported => ("unsupported", Colour::Yellow),
            EngineStatus::Error => ("error", Colour::Red),
        };
        table.push(vec![
            Cell::new(if engine.current { "*" } else { "" }),
            Cell::new(plain(&engine.label)),
            Cell::new(plain(&engine.product_label)),
            Cell::coloured(status, colour),
            Cell::new(dash(engine.version.as_deref())),
            Cell::new(dash(engine.api_version.as_deref())),
            Cell::new(plain(&engine.endpoint)),
        ]);
    }
    ctx.ui.table(&table);
    if found.engines.iter().any(|e| e.current) {
        ctx.ui.note("* the engine the `docker` command uses, and the default here.");
    }
    for engine in &found.engines {
        // "Not running" explains itself. The others need their reason.
        if !matches!(engine.status, EngineStatus::Ok | EngineStatus::NotRunning) {
            if let Some(reason) = &engine.reason {
                ctx.ui.line(format!("{}: {}", plain(&engine.label), plain(reason)));
            }
        }
    }
    for engine in &found.engines {
        if let Some(other) = &engine.same_as {
            ctx.ui.note(format!(
                "{} is the same engine as the one at {}, reached at another address.",
                plain(&engine.label),
                plain(other)
            ));
        }
    }
    for note in &found.notes {
        ctx.ui.note(plain(note));
    }
    if found.service_account {
        ctx.ui.warn(
            "superbackup is running as a service account, which has no Docker contexts of its \
             own: only engines at the usual addresses are found from there.",
        );
    }
    Outcome::data(found)
}

// ---------------------------------------------------------------------------
// Listings
// ---------------------------------------------------------------------------

fn ports(ports: &[PortRow]) -> String {
    let shown: Vec<String> = ports
        .iter()
        .map(|p| match p.host_port {
            Some(host) if p.ip.is_empty() => {
                format!("{host}->{}/{}", p.container_port, plain(&p.protocol))
            }
            Some(host) => {
                format!("{}:{host}->{}/{}", plain(&p.ip), p.container_port, plain(&p.protocol))
            }
            None => format!("{}/{}", p.container_port, plain(&p.protocol)),
        })
        .collect();
    if shown.is_empty() {
        format::MISSING.to_string()
    } else {
        shown.join(", ")
    }
}

fn state_cell(state: &str) -> Cell {
    let colour = match state {
        "running" => Colour::Green,
        "exited" | "created" => Colour::Dim,
        "dead" => Colour::Red,
        _ => Colour::Yellow,
    };
    Cell::coloured(plain(state), colour)
}

fn list(ctx: &mut Ctx, daemon: &Daemon, args: ContainersListArgs) -> CliResult<Outcome> {
    let mut found =
        reply!(daemon, Request::ContainersList { engine: args.engine.engine }, Containers)?;
    let wanted = |c: &ContainerRow| {
        (!args.running || c.state == "running")
            && args.project.as_ref().is_none_or(|p| c.project.as_deref() == Some(p.as_str()))
    };
    found.containers.retain(wanted);
    if let Some(project) = &args.project {
        found.projects.retain(|p| &p.name == project);
    }

    let mut table = Table::new(vec![
        Column::new("id"),
        Column::new("name").flex(),
        Column::new("image").flex(),
        Column::new("state"),
        Column::new("status").flex(),
        Column::new("project").flex(),
        Column::new("ports").flex(),
    ])
    .empty_note(if args.running || args.project.is_some() {
        "No container matches."
    } else {
        "This engine has no containers."
    });
    for c in &found.containers {
        table.push(vec![
            Cell::new(short(&c.id)),
            Cell::new(plain(&c.name)),
            Cell::new(plain(&c.image)),
            state_cell(&c.state),
            Cell::new(plain(&c.status)),
            Cell::new(dash(c.project.as_deref())),
            Cell::new(ports(&c.ports)),
        ]);
    }
    ctx.ui.table(&table);
    truncated_warning(ctx, found.truncated, "containers");
    Outcome::data(found)
}

fn projects(ctx: &mut Ctx, daemon: &Daemon, args: EngineArg) -> CliResult<Outcome> {
    let found = reply!(daemon, Request::ContainersList { engine: args.engine }, Containers)?;

    let mut table = Table::new(vec![
        Column::new("project").flex(),
        Column::new("running"),
        Column::new("services").flex(),
        Column::new("folder").path(),
    ])
    .empty_note("No container on this engine belongs to a Compose project.");
    for p in &found.projects {
        table.push(vec![
            Cell::new(plain(&p.name)),
            Cell::new(format!("{}/{}", p.running, p.container_ids.len())),
            Cell::new(joined(&p.services)),
            Cell::new(dash(p.working_dir.as_deref())),
        ]);
    }
    ctx.ui.table(&table);
    truncated_warning(ctx, found.truncated, "containers");
    Outcome::data(serde_json::json!({
        "engine": found.engine,
        "projects": found.projects,
        "truncated": found.truncated,
    }))
}

fn inspect(ctx: &mut Ctx, daemon: &Daemon, args: ContainerIdArgs) -> CliResult<Outcome> {
    let found = reply!(
        daemon,
        Request::ContainersInspect { engine: args.engine.engine, id: args.id },
        Container
    )?;
    let c = &found.container;
    let pad = 12;

    ctx.ui.heading(&plain(&c.name));
    ctx.ui.field("Id", plain(&c.id), pad);
    ctx.ui.field("Image", plain(&c.image), pad);
    ctx.ui.field("Command", plain(&c.command), pad);
    ctx.ui.field(
        "State",
        match (&c.started_at, c.running) {
            (Some(at), true) => format!("{}, since {}", plain(&c.state), plain(at)),
            _ => plain(&c.state),
        },
        pad,
    );
    ctx.ui.field("Restart", dash(c.restart_policy.as_deref()), pad);
    if c.auto_remove {
        ctx.ui.field("Removal", "the engine removes it when it stops (--rm)", pad);
    }
    if let Some(project) = &c.project {
        ctx.ui.field(
            "Project",
            match &c.service {
                Some(service) => format!("{}, service {}", plain(project), plain(service)),
                None => plain(project),
            },
            pad,
        );
    }
    ctx.ui.field("Ports", ports(&c.ports), pad);
    let networks: Vec<String> = c
        .networks
        .iter()
        .map(|n| match &n.ip_address {
            Some(ip) if !ip.is_empty() => format!("{} ({})", plain(&n.name), plain(ip)),
            _ => plain(&n.name),
        })
        .collect();
    ctx.ui.field("Networks", joined(&networks), pad);

    if !c.mounts.is_empty() {
        ctx.ui.blank();
        ctx.ui.line("Mounts");
        for m in &c.mounts {
            let from = match (&m.name, &m.source) {
                (Some(name), _) => format!("volume {}", plain(name)),
                (None, Some(source)) => plain(source),
                (None, None) => plain(&m.kind),
            };
            ctx.ui.line(format!(
                "  {from} -> {}{}",
                plain(&m.destination),
                if m.rw { "" } else { " (read-only)" }
            ));
        }
    }
    if !c.env.is_empty() {
        ctx.ui.blank();
        ctx.ui.line("Environment (names only)");
        for variable in &c.env {
            ctx.ui.line(format!(
                "  {}{}",
                plain(&variable.name),
                if variable.secret_like { "  (looks like a secret)" } else { "" }
            ));
        }
    }
    if !c.label_keys.is_empty() {
        ctx.ui.blank();
        ctx.ui.line("Labels (keys only)");
        for key in &c.label_keys {
            ctx.ui.line(format!("  {}", plain(key)));
        }
    }
    ctx.ui.note(
        "The values of environment variables and labels are never read out of the engine by \
         superbackup, so they are not shown here or anywhere else.",
    );
    Outcome::data(found)
}

fn volumes(ctx: &mut Ctx, daemon: &Daemon, args: EngineArg) -> CliResult<Outcome> {
    let found =
        reply!(daemon, Request::ContainersVolumes { engine: args.engine }, ContainerVolumes)?;

    let mut table = Table::new(vec![
        Column::new("volume").flex(),
        Column::new("driver"),
        Column::new("size").right(),
        Column::new("project").flex(),
        Column::new("used by").flex(),
    ])
    .empty_note("This engine has no volumes.");
    for v in &found.volumes {
        table.push(vec![
            Cell::new(if v.anonymous {
                format!("{} (anonymous)", short(&v.name))
            } else {
                plain(&v.name)
            }),
            Cell::new(plain(&v.driver)),
            Cell::new(format::opt_bytes(v.size)),
            Cell::new(dash(v.project.as_deref())),
            Cell::new(joined(&v.used_by)),
        ]);
    }
    ctx.ui.table(&table);
    if !found.volumes.is_empty() && found.sizes_measured_at.is_none() {
        ctx.ui.note(
            "Sizes have not been measured yet. `superbackup containers sizes --wait` measures \
             them.",
        );
    }
    truncated_warning(ctx, found.truncated, "volumes");
    Outcome::data(found)
}

fn images(ctx: &mut Ctx, daemon: &Daemon, args: EngineArg) -> CliResult<Outcome> {
    let found = reply!(daemon, Request::ContainersImages { engine: args.engine }, ContainerImages)?;

    let mut table = Table::new(vec![
        Column::new("id"),
        Column::new("image").flex(),
        Column::new("size").right(),
        Column::new("from"),
        Column::new("used by").flex(),
    ])
    .empty_note("This engine has no images.");
    for i in &found.images {
        table.push(vec![
            Cell::new(short(&i.id)),
            Cell::new(if i.refs.is_empty() { "<none>".to_string() } else { joined(&i.refs) }),
            Cell::new(format::bytes(i.size)),
            // Whether a registry could supply it again is the thing a backup
            // cares about: an image built here exists nowhere else.
            Cell::new(if i.pullable { "a registry" } else { "this machine" }),
            Cell::new(joined(&i.used_by)),
        ]);
    }
    ctx.ui.table(&table);
    truncated_warning(ctx, found.truncated, "images");
    Outcome::data(found)
}

fn networks(ctx: &mut Ctx, daemon: &Daemon, args: EngineArg) -> CliResult<Outcome> {
    let found =
        reply!(daemon, Request::ContainersNetworks { engine: args.engine }, ContainerNetworks)?;

    let mut table = Table::new(vec![
        Column::new("network").flex(),
        Column::new("driver"),
        Column::new("subnets").flex(),
        Column::new("project").flex(),
        Column::new("containers").flex(),
    ])
    .empty_note("This engine has no networks.");
    for n in &found.networks {
        table.push(vec![
            Cell::new(if n.builtin {
                format!("{} (built in)", plain(&n.name))
            } else {
                plain(&n.name)
            }),
            Cell::new(plain(&n.driver)),
            Cell::new(joined(&n.subnets)),
            Cell::new(dash(n.project.as_deref())),
            Cell::new(joined(&n.containers)),
        ]);
    }
    ctx.ui.table(&table);
    truncated_warning(ctx, found.truncated, "networks");
    Outcome::data(found)
}

fn sizes(ctx: &mut Ctx, daemon: &Daemon, args: ContainersSizesArgs) -> CliResult<Outcome> {
    let ask = |refresh: bool| {
        reply!(
            daemon,
            Request::ContainersSizes { engine: args.engine.engine.clone(), refresh: Some(refresh) },
            ContainerSizes
        )
    };
    let mut found = ask(args.refresh)?;
    if args.wait {
        let deadline = std::time::Instant::now() + SIZES_WAIT;
        while found.measuring && std::time::Instant::now() < deadline {
            ctx.ui.transient("Measuring…");
            daemon.block_on(tokio::time::sleep(Duration::from_millis(500)));
            found = ask(false)?;
        }
        ctx.ui.clear_transient();
    }

    if let Some(error) = &found.error {
        ctx.ui.warn(format!("the last measurement failed: {}", plain(error)));
    }
    match &found.sizes {
        None if found.measuring => {
            ctx.ui.line(
                "Measuring. That can take a while on a large engine; run this again, or use \
                 --wait.",
            );
        }
        None => ctx.ui.line("Nothing has been measured."),
        Some(sizes) => {
            let mut table =
                Table::new(vec![Column::new("volume").flex(), Column::new("size").right()])
                    .empty_note("This engine has no volumes.");
            for v in &sizes.volumes {
                table.push(vec![Cell::new(plain(&v.name)), Cell::new(format::opt_bytes(v.size))]);
            }
            ctx.ui.table(&table);
            ctx.ui.blank();
            ctx.ui.field("Images", format::opt_bytes(sizes.layers_size), 10);
            if let Some(at) = found.measured_at {
                ctx.ui.field("Measured", format::relative(at, chrono::Utc::now()), 10);
            }
            if found.measuring {
                ctx.ui.note("A new measurement is running; these are the previous figures.");
            }
        }
    }
    truncated_warning(ctx, found.truncated, "rows");
    Outcome::data(found)
}

// ---------------------------------------------------------------------------
// One container
// ---------------------------------------------------------------------------

fn act(ctx: &mut Ctx, daemon: &Daemon, request: Request) -> CliResult<Outcome> {
    let done = reply!(daemon, request, ContainerAction)?;
    ctx.ui.line(sentence(&done));
    Outcome::data(done)
}

/// What happened, in a sentence. "Nothing, it already was" is an answer and
/// not an error: the container is in the state that was asked for.
fn sentence(done: &ContainerActionReply) -> String {
    let who = format!("{} ({})", plain(&done.name), short(&done.id));
    match (done.action, done.changed, done.state.as_str()) {
        (ContainerVerb::Stop, true, "removed") => {
            format!("Stopped {who}. Its engine then removed it, as it was created to be (--rm).")
        }
        (ContainerVerb::Start, true, _) => format!("Started {who}."),
        (ContainerVerb::Stop, true, _) => format!("Stopped {who}."),
        (ContainerVerb::Restart, _, _) => format!("Restarted {who}."),
        (ContainerVerb::Start, false, _) => format!("{who} was already running."),
        (ContainerVerb::Stop, false, _) => format!("{who} was not running."),
    }
}

fn logs(ctx: &mut Ctx, daemon: &Daemon, args: ContainerLogsArgs) -> CliResult<Outcome> {
    let found = reply!(
        daemon,
        Request::ContainersLogs {
            engine: args.engine.engine,
            id: args.id,
            tail: Some(args.tail),
            timestamps: Some(args.timestamps),
        },
        ContainerLogs
    )?;

    for line in &found.lines {
        let text = plain(&line.text);
        let text = match &line.time {
            Some(time) => format!("{} {text}", plain(time)),
            None => text,
        };
        // Standard error is marked by colour alone, so that the text of a
        // line is exactly what the container printed.
        match line.stream {
            LogStreamKind::Stderr => ctx.ui.coloured(Colour::Yellow, &text),
            LogStreamKind::Stdout | LogStreamKind::Terminal => ctx.ui.line(text),
        }
    }
    if found.lines.is_empty() {
        ctx.ui.note(format!("{} has printed nothing.", plain(&found.name)));
    }
    if found.truncated {
        ctx.ui.warn(
            "the log was cut to fit: some lines were dropped or shortened. Ask for fewer with \
             --tail.",
        );
    }
    Outcome::data(found)
}

/// Print a command for somebody else to run.
fn terminal(ctx: &mut Ctx, found: TerminalReply) -> CliResult<Outcome> {
    ctx.ui.note(format!(
        "{}: run these arguments as they stand, with no shell in between.",
        plain(&found.title)
    ));
    for argument in &found.argv {
        ctx.ui.line(plain(argument));
    }
    Outcome::data(found)
}

// ---------------------------------------------------------------------------
// WSL
// ---------------------------------------------------------------------------

fn wsl_list(ctx: &mut Ctx, daemon: &Daemon) -> CliResult<Outcome> {
    let found = reply!(daemon, Request::WslList {}, WslDistros)?;

    if found.availability != WslAvailability::Ok {
        let reason = found
            .reason
            .as_deref()
            .map(plain)
            .unwrap_or_else(|| "WSL could not be asked for its distributions.".to_string());
        match found.availability {
            // Not knowing is not the same as there being none, and must not
            // read like it.
            WslAvailability::ServiceAccount | WslAvailability::Failed => ctx.ui.warn(reason),
            _ => ctx.ui.line(reason),
        }
        return Outcome::data(found);
    }

    let mut table = Table::new(vec![
        Column::new(""),
        Column::new("distribution").flex(),
        Column::new("state"),
        Column::new("wsl"),
        Column::new("disk").right(),
        Column::new("notes").flex(),
    ])
    .empty_note("WSL is installed and has no distributions.");
    for d in &found.distros {
        let (state, colour) = match d.state {
            DistroRunState::Running => ("running", Colour::Green),
            DistroRunState::Stopped => ("stopped", Colour::Dim),
            DistroRunState::Busy => ("busy", Colour::Yellow),
            DistroRunState::Unknown => ("unknown", Colour::Yellow),
        };
        let mut notes: Vec<String> = Vec::new();
        if d.kind == DistroKind::Engine {
            notes.push(match &d.managed_by {
                Some(owner) => format!("belongs to {}", plain(owner)),
                None => "belongs to a container engine".to_string(),
            });
        }
        if !d.name_usable {
            notes.push("its name cannot be used on a command line".to_string());
        }
        table.push(vec![
            Cell::new(if d.default { "*" } else { "" }),
            Cell::new(plain(&d.name)),
            Cell::coloured(state, colour),
            Cell::new(
                d.version.map(|v| v.to_string()).unwrap_or_else(|| format::MISSING.to_string()),
            ),
            Cell::new(format::opt_bytes(d.disk_bytes)),
            Cell::new(if notes.is_empty() {
                format::MISSING.to_string()
            } else {
                notes.join("; ")
            }),
        ]);
    }
    ctx.ui.table(&table);
    if found.distros.iter().any(|d| d.default) {
        ctx.ui.note("* the default distribution.");
    }
    match (&found.version, &found.kernel) {
        (Some(version), Some(kernel)) => {
            ctx.ui.note(format!("WSL {}, kernel {}.", plain(version), plain(kernel)));
        }
        (Some(version), None) => ctx.ui.note(format!("WSL {}.", plain(version))),
        (None, _) => ctx.ui.note(
            "This is the WSL that came with Windows, which reports no version. `wsl --update` \
             installs the current one.",
        ),
    }
    truncated_warning(ctx, found.truncated, "distributions");
    Outcome::data(found)
}

// ---------------------------------------------------------------------------
// Backup jobs: what one selects, and what running it would do
// ---------------------------------------------------------------------------

/// Whether `job add` was asked for a containers job.
pub(super) fn selects_containers(select: &ContainerSelectArgs) -> bool {
    select.all_containers
        || !select.compose_projects.is_empty()
        || !select.compose_services.is_empty()
        || !select.containers.is_empty()
}

/// The first of the containers-only options that was given, for refusing it
/// on a job it means nothing to.
pub(super) fn given_container_option(how: &ContainerHowArgs) -> Option<&'static str> {
    if how.volumes.is_some() {
        Some("--volumes")
    } else if how.images.is_some() {
        Some("--images")
    } else if how.while_copying.is_some() {
        Some("--while-copying")
    } else if how.stop_timeout.is_some() {
        Some("--stop-timeout")
    } else {
        None
    }
}

/// The same for the WSL-only options.
pub(super) fn given_wsl_option(how: &WslHowArgs) -> Option<&'static str> {
    if how.when_running.is_some() {
        Some("--when-running")
    } else if how.wait_minutes.is_some() {
        Some("--wait-minutes")
    } else if how.start_again.is_some() {
        Some("--start-again")
    } else {
        None
    }
}

/// The engine a new job is about: the one named, else the one `docker` uses.
///
/// Chosen here from what the daemon found, and stored by address. A name
/// that matches nothing is a mistake to report now, not a job that skips
/// every night.
fn engine_for_job(daemon: &Daemon, wanted: Option<&str>) -> CliResult<EngineRef> {
    let found = reply!(daemon, Request::ContainersEngines {}, ContainerEngines)?;
    let chosen = match wanted {
        Some(wanted) => found.engines.iter().find(|e| {
            e.endpoint == wanted || e.context.as_deref() == Some(wanted) || e.label == wanted
        }),
        None => found
            .engines
            .iter()
            .find(|e| e.current)
            .or_else(|| (found.engines.len() == 1).then(|| &found.engines[0])),
    };
    let hint = "`superbackup containers engines` lists the engines found on this machine.";
    match (chosen, wanted) {
        (Some(engine), _) => Ok(EngineRef {
            endpoint: engine.endpoint.clone(),
            context: engine.context.clone(),
            label: engine.label.clone(),
        }),
        (None, Some(wanted)) => Err(CliError::usage(format!(
            "no Docker engine called `{}` was found on this machine",
            plain(&wanted.chars().take(120).collect::<String>())
        ))
        .with_hint(hint)),
        (None, None) if found.engines.is_empty() => Err(CliError::usage(
            "no Docker engine was found on this machine, so there is nothing a containers job \
             could back up",
        )
        .with_hint(hint)),
        (None, None) => Err(CliError::usage(
            "more than one Docker engine was found and none of them is the one `docker` uses; \
             say which with --engine",
        )
        .with_hint(hint)),
    }
}

/// The settings a new job starts from: Settings > Containers & WSL.
fn container_defaults(daemon: &Daemon) -> CliResult<ContainerSettings> {
    Ok(reply!(daemon, Request::SettingsGet {}, Settings)?.settings.containers)
}

/// What `job add` was asked to select, as the job stores it.
pub(super) fn container_source(
    daemon: &Daemon,
    select: &ContainerSelectArgs,
    how: &ContainerHowArgs,
) -> CliResult<ContainerSource> {
    let engine = engine_for_job(daemon, select.engine.as_deref())?;
    let mut source = ContainerSource::with_defaults(engine, &container_defaults(daemon)?);
    if select.all_containers {
        source.select.push(Selector::All);
    }
    for project in &select.compose_projects {
        source.select.push(Selector::ComposeProject(project.clone()));
    }
    for service in &select.compose_services {
        let Some((project, service)) =
            service.split_once('/').filter(|(p, s)| !p.is_empty() && !s.is_empty())
        else {
            return Err(CliError::usage(format!(
                "`{}` is not a Compose service: it is written PROJECT/SERVICE",
                plain(service)
            ))
            .with_hint("`superbackup containers projects` lists each project and its services."));
        };
        source
            .select
            .push(Selector::ComposeService { project: project.into(), service: service.into() });
    }
    for name in &select.containers {
        source.select.push(Selector::Container(name.clone()));
    }
    apply_container_options(&mut source, how, &mut Vec::new());
    Ok(source)
}

/// Apply the "how" options that were given, and say what each changed.
pub(super) fn apply_container_options(
    source: &mut ContainerSource,
    how: &ContainerHowArgs,
    changes: &mut Vec<String>,
) {
    if let Some(volumes) = how.volumes {
        source.volumes = match volumes {
            VolumesChoice::All => VolumeMode::All,
            VolumesChoice::None => VolumeMode::None,
        };
        changes.push(format!("volumes: {}", volumes_text(&source.volumes)));
    }
    if let Some(images) = how.images {
        source.images = match images {
            ImagesChoice::Full => ImageMode::Full,
            ImagesChoice::Reference => ImageMode::ReferenceOnly,
            ImagesChoice::None => ImageMode::None,
        };
        changes.push(format!("images: {}", images_text(source.images)));
    }
    if let Some(consistency) = how.while_copying {
        source.consistency = match consistency {
            ConsistencyChoice::Stop => Consistency::Stop,
            ConsistencyChoice::Pause => Consistency::Pause,
            ConsistencyChoice::Live => Consistency::Live,
        };
        changes.push(format!("while copying: {}", consistency_text(source)));
    }
    if let Some(seconds) = how.stop_timeout {
        source.stop_timeout_secs = seconds;
        changes.push(format!("a container gets {seconds} seconds to stop"));
    }
}

/// What `job add --wsl` was asked for, as the job stores it.
pub(super) fn wsl_source(daemon: &Daemon, distro: &str, how: &WslHowArgs) -> CliResult<WslSource> {
    let mut source = WslSource::with_defaults(distro, &container_defaults(daemon)?);
    apply_wsl_options(&mut source, how, &mut Vec::new());
    Ok(source)
}

pub(super) fn apply_wsl_options(
    source: &mut WslSource,
    how: &WslHowArgs,
    changes: &mut Vec<String>,
) {
    if let Some(when) = how.when_running {
        source.when_running = match when {
            WhenRunningChoice::Wait => WhenRunning::WaitThenSkip,
            WhenRunningChoice::Skip => WhenRunning::Skip,
            WhenRunningChoice::Export => WhenRunning::ExportAnyway,
        };
    }
    if let Some(minutes) = how.wait_minutes {
        source.wait_minutes = minutes;
    }
    if how.when_running.is_some() || how.wait_minutes.is_some() {
        changes.push(format!("on a schedule, when it is running: {}", when_running_text(source)));
    }
    if let Some(start_again) = how.start_again {
        source.start_again = start_again;
        changes.push(start_again_text(source).to_string());
    }
}

fn volumes_text(volumes: &VolumeMode) -> String {
    match volumes {
        VolumeMode::All => "every named volume the chosen containers use".into(),
        VolumeMode::Only(names) => format!("only {}", joined(names)),
        VolumeMode::None => "none - how each container is made, and nothing it stored".into(),
    }
}

fn images_text(images: ImageMode) -> &'static str {
    match images {
        ImageMode::Full => "the image itself, so a restore needs no network",
        ImageMode::ReferenceOnly => {
            "name and digest only, so a restore pulls it; an image no registry has is kept whole"
        }
        ImageMode::None => "not kept",
    }
}

fn consistency_text(source: &ContainerSource) -> String {
    let base = match source.consistency {
        Consistency::Stop => "stopped, then started again",
        Consistency::Pause => "paused, then resumed",
        Consistency::Live => "left running - the copy may not open",
    };
    if source.always_stop_databases && source.consistency != Consistency::Stop {
        format!("{base}; a recognised database is stopped regardless")
    } else {
        base.to_string()
    }
}

fn when_running_text(source: &WslSource) -> String {
    match source.when_running {
        WhenRunning::WaitThenSkip => format!(
            "wait up to {} for it to stop, then skip the run",
            format::plural(source.wait_minutes as usize, "minute", "minutes")
        ),
        WhenRunning::Skip => "skip the run".into(),
        WhenRunning::ExportAnyway => "export it anyway, closing everything running in it".into(),
    }
}

fn start_again_text(source: &WslSource) -> &'static str {
    if source.start_again {
        "started again after the export, if it was running"
    } else {
        "left stopped after the export"
    }
}

/// What a containers job backs up, as fields.
pub(super) fn describe_container_source(ctx: &mut Ctx, source: &ContainerSource, pad: usize) {
    ctx.ui.field("Containers", plain(&source.subject()), pad);
    ctx.ui.field(
        "Engine",
        format!("{} ({})", plain(source.engine.display()), plain(&source.engine.endpoint)),
        pad,
    );
    ctx.ui.field("Volumes", volumes_text(&source.volumes), pad);
    if !source.extra_volumes.is_empty() {
        ctx.ui.field("Also volumes", joined(&source.extra_volumes), pad);
    }
    ctx.ui.field("Images", images_text(source.images), pad);
    ctx.ui.field("While copying", consistency_text(source), pad);
    ctx.ui.field(
        "Time to stop",
        format!("{} seconds, unless a container declares its own", source.stop_timeout_secs),
        pad,
    );
}

/// What a WSL job backs up, as fields.
pub(super) fn describe_wsl_source(ctx: &mut Ctx, source: &WslSource, pad: usize) {
    ctx.ui.field("Distribution", plain(&source.distro), pad);
    ctx.ui.field("Captured", "whole, by export - which stops it while it is exported", pad);
    ctx.ui.field("On a schedule", format!("if it is running: {}", when_running_text(source)), pad);
    ctx.ui.field("By hand", "it is exported whether it is running or not", pad);
    ctx.ui.field("Afterwards", start_again_text(source), pad);
}

fn seconds_range(low: u64, high: u64) -> String {
    let text = |s: u64| format::duration_secs(i64::try_from(s).unwrap_or(i64::MAX));
    if low == high {
        format!("about {}", text(low))
    } else {
        format!("between {} and {}", text(low), text(high))
    }
}

fn free_text(free: Option<u64>) -> String {
    match free {
        Some(free) => format!("{} is free there", format::bytes(free)),
        None => "how much is free there could not be read".to_string(),
    }
}

fn containers_plan(ctx: &mut Ctx, daemon: &Daemon, args: BackupPlanArgs) -> CliResult<Outcome> {
    let job = super::resolve_job(daemon, &args.job)?;
    let plan = reply!(
        daemon,
        Request::ContainersBackupPlan { job: Some(job.id.to_string()), source: None },
        ContainerBackupPlan
    )?;
    let pad = 14;

    ctx.ui.heading(&format!("{} on {}", job.name, plain(&plan.engine_label)));
    ctx.ui.line("  What a run started now would do. Nothing has been changed.");
    ctx.ui.blank();

    if plan.containers.iter().any(|c| c.order.is_some()) {
        ctx.ui.field(
            "Down for",
            format!(
                "{}, while {} copied to this computer's disk",
                seconds_range(plan.downtime_low_secs, plan.downtime_high_secs),
                if plan.volumes.len() == 1 { "the volume is" } else { "the volumes are" }
            ),
            pad,
        );
        ctx.ui.field("", "The upload comes afterwards, with everything running again.", pad);
    } else {
        ctx.ui.field("Down for", "nothing would be stopped or paused", pad);
    }
    ctx.ui.field(
        "Local disk",
        format!(
            "{}{} needed in {}; {}",
            if plan.unknown_sizes > 0 { "at least " } else { "" },
            format::bytes(plan.staging_bytes),
            plain(&plan.staging_dir),
            free_text(plan.staging_free_bytes)
        ),
        pad,
    );
    ctx.ui.field(
        "Repository",
        format!(
            "at most {} on a first run; later runs add what changed",
            format::bytes(plan.repository_bytes_estimate)
        ),
        pad,
    );

    ctx.ui.blank();
    let mut table = Table::new(vec![
        Column::new("order").right(),
        Column::new("container").flex(),
        Column::new("id"),
        Column::new("what happens").flex(),
    ])
    .empty_note("Nothing of this job's selection is on the engine now.");
    for c in &plan.containers {
        let what = match (c.action.as_str(), c.stop_timeout_secs) {
            ("stop", Some(secs)) => {
                format!("stopped (up to {secs} s to exit), then started again")
            }
            ("stop", None) => "stopped, then started again".to_string(),
            ("pause", _) => "paused, then resumed".to_string(),
            _ => "left as it is".to_string(),
        };
        table.push(vec![
            Cell::new(c.order.map(|o| o.to_string()).unwrap_or_else(|| format::MISSING.into())),
            Cell::new(plain(&c.name)),
            Cell::new(short(&c.id)),
            Cell::new(what),
        ]);
    }
    ctx.ui.table(&table);

    if !plan.volumes.is_empty() {
        ctx.ui.blank();
        let mut table = Table::new(vec![
            Column::new("volume").flex(),
            Column::new("size").right(),
            Column::new("copied while").flex(),
            Column::new("used by").flex(),
        ]);
        for v in &plan.volumes {
            table.push(vec![
                Cell::new(plain(&v.name)),
                Cell::new(format::opt_bytes(v.bytes)),
                match v.consistency {
                    VolumeConsistency::Stopped => Cell::new("nothing writes to it"),
                    VolumeConsistency::Paused => Cell::new("its containers are paused"),
                    _ => Cell::coloured("something is writing to it", Colour::Yellow),
                },
                Cell::new(joined(&v.used_by)),
            ]);
        }
        ctx.ui.table(&table);
    }

    if !plan.images.is_empty() {
        ctx.ui.blank();
        let mut table = Table::new(vec![
            Column::new("image").flex(),
            Column::new("kept as"),
            Column::new("size").right(),
        ]);
        for i in &plan.images {
            table.push(vec![
                Cell::new(plain(&i.reference)),
                Cell::new(if i.archived { "the image itself" } else { "name and digest" }),
                Cell::new(format::opt_bytes(i.bytes)),
            ]);
        }
        ctx.ui.table(&table);
    }

    if !plan.steps.is_empty() {
        ctx.ui.blank();
        ctx.ui.heading("In this order");
        for (n, step) in plan.steps.iter().enumerate() {
            ctx.ui.line(format!("  {:>2}. {}", n + 1, plain(&step.text)));
        }
    }

    for note in &plan.notes {
        ctx.ui.note(plain(note));
    }
    for warning in &plan.warnings {
        ctx.ui.warn(plain(warning));
    }
    if let Some(refusal) = &plan.refusal {
        ctx.ui.warn(format!(
            "a run started now would stop before touching anything: {}",
            plain(refusal)
        ));
    }
    Outcome::data(plan)
}

fn wsl_plan(ctx: &mut Ctx, daemon: &Daemon, args: BackupPlanArgs) -> CliResult<Outcome> {
    let job = super::resolve_job(daemon, &args.job)?;
    let plan = reply!(
        daemon,
        Request::WslBackupPlan { job: Some(job.id.to_string()), source: None },
        WslBackupPlan
    )?;
    let pad = 14;

    ctx.ui.heading(&format!("{}: the WSL distribution {}", job.name, plain(&plan.distro)));
    ctx.ui.line("  What a run started now would do. Nothing has been changed.");
    ctx.ui.blank();
    ctx.ui.field(
        "Now",
        if plan.would_stop {
            format!("{} - an export stops it and everything running in it", plain(&plan.state))
        } else {
            plain(&plan.state)
        },
        pad,
    );
    ctx.ui.field("On a schedule", plain(&plan.scheduled), pad);
    ctx.ui.field("By hand", plain(&plan.by_hand), pad);
    ctx.ui.field(
        "Afterwards",
        if plan.starts_again {
            "started again, if it was running. What was running inside does not come back."
        } else {
            "left stopped"
        },
        pad,
    );
    if let (Some(low), Some(high)) = (plan.downtime_low_secs, plan.downtime_high_secs) {
        ctx.ui.field(
            "Down for",
            format!("{} - an estimate from its size", seconds_range(low, high)),
            pad,
        );
    }
    ctx.ui.field("Its disk", format::opt_bytes(plan.disk_bytes), pad);
    ctx.ui.field(
        "Local disk",
        match plan.staging_bytes {
            Some(bytes) => format!(
                "{} needed in {}; {}",
                format::bytes(bytes),
                plain(&plan.staging_dir),
                free_text(plan.staging_free_bytes)
            ),
            None => format!(
                "its size is not known, so neither is what {} needs; {}",
                plain(&plan.staging_dir),
                free_text(plan.staging_free_bytes)
            ),
        },
        pad,
    );
    for warning in &plan.warnings {
        ctx.ui.warn(plain(warning));
    }
    if let Some(refusal) = &plan.refusal {
        ctx.ui.warn(format!(
            "a run started now would stop before touching anything: {}",
            plain(refusal)
        ));
    }
    Outcome::data(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_hex_and_nothing_else_is_an_id() {
        for good in ["0123456789ab", &"a".repeat(64), "ABCDEF012345"] {
            assert!(container_id(good).is_ok(), "{good}");
        }
        for bad in [
            "",
            "all",
            "*",
            "shop-db-1",
            "0123456789a",
            &"a".repeat(65),
            "0123456789ab cdef01234567",
        ] {
            let refused = container_id(bad).expect_err(bad);
            assert_eq!(refused.exit_code(), crate::cli::exit::USAGE, "{bad}");
            assert!(refused.hint.is_some());
        }
    }

    #[test]
    fn what_an_engine_says_cannot_drive_the_terminal() {
        assert_eq!(plain("\u{1b}[31mred\u{1b}[0m"), " [31mred [0m");
        assert_eq!(plain("a\tb"), "a\tb");
        assert_eq!(plain("one\r\ntwo\u{7}"), "one  two ");
        // A C1 control is one too: CSI as a single character.
        assert_eq!(plain("\u{9b}2J"), " 2J");
    }
}
