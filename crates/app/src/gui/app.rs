//! The window: chrome, routing, keyboard, and the frame loop.
//!
//! `App::frame` is the whole interface. It drains the daemon bridge, installs
//! the palette for this frame, draws the shell — top bar, status bar, sidebar —
//! and on it the content panel with its header, any pinned banners and the
//! current screen, then the toasts and at most one modal, and then decides
//! whether to ask for another frame at all.
//!
//! The shell is one surface (`bg_rail`) with no lines dividing its parts, and
//! the content is a rounded panel floating on it; see [`shell`](super::shell)
//! and `design/redesign/SPEC.md` §1.

// The interface is a library-shaped tree inside a binary crate. Its screens
// and intents are also compiled by `crates/app/tests/gui_app.rs` as a separate
// crate, so items the harness drives look unused from the binary's side.
#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use egui::{Align, Context, Layout, Rect, Sense, Stroke, Vec2};
use uuid::Uuid;

use superbackup_core::ipc::protocol::{ConflictPolicy, Reply, Request, SecretString};
use superbackup_core::model::Job;

use super::appearance;
use super::components;
use super::copy;
use super::copy_appearance;
use super::copy_choosers;
use super::copy_sections as words;
use super::daemon::{self, Bridge, Daemon, Incoming, Intent};
use super::data::{Action, Data, Gate};
use super::engines::Engines;
use super::format;
use super::icons::Icon;
use super::modals::{self, Confirm, ConfirmAction, Modal};
use super::nav::{Group, Nav, Route, Section, SettingsAnchor, SettingsSection};
use super::screens;
use super::sections;
use super::shell;
use super::sidebar;
use super::theme::{self, radius, size, space, Tokens, Type};
use super::toasts::{Toast, ToastKind, Toasts};
use super::validation::OnboardingStep;
use super::widgets::{self, Button};

/// What the user was trying to do when the vault stopped them.
///
/// Kept so that unlocking *performs* the action rather than discarding it —
/// the single most important detail of the locked-vault flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pending {
    RunJob(Uuid),
    PreviewJob(Uuid),
    CheckKey(Uuid),
    RunAll,
    Verify(Uuid),
    CreateRepository(Uuid),
    TestProvider(Uuid),
    RotateKeys(Uuid),
    BrowseSnapshots(Uuid),
    Restore,
}

/// How long "Unlocking…" may stay on screen with nothing coming back.
///
/// Longer than the transport's own 30-second timeout on purpose: when the link
/// is merely slow it is the transport that should give up, because it knows
/// why and says so. This is for the case where the reply is not slow but lost,
/// and there is nothing to wait for at all.
const UNLOCK_DEADLINE: Duration = Duration::from_secs(45);

pub struct App {
    pub data: Data,
    pub nav: Nav,
    pub toasts: Toasts,
    pub bridge: Bridge,
    pub screens: screens::Screens,
    /// The terminal dock. See `gui::terminal`.
    pub terminal: crate::gui::terminal::Panel,
    pub modal: Option<Modal>,
    /// The onboarding flow, when `config.json` did not exist.
    pub onboarding: Option<screens::onboarding::Onboarding>,
    /// The newer version this window has already mentioned.
    ///
    /// A check runs on a timer, and a toast on every poll saying the same
    /// thing is a toast people stop reading — which is how the one that
    /// mattered gets missed.
    pub update_announced: Option<String>,
    /// Whether this window has asked about updates yet.
    pub update_asked: bool,
    /// The action to perform once the vault opens.
    pub pending: Option<Pending>,
    /// The change that was refused for want of a confirmation, to be re-sent
    /// once one is given. See [`App::confirm_then`].
    blocked: Option<Box<Request>>,
    /// Where this instance keeps its configuration, when the window was opened
    /// by the application rather than constructed for a test.
    ///
    /// The window needs this for exactly one thing: creating the vault on a
    /// first run. That cannot be asked of the daemon, because the daemon
    /// refuses to start until the vault exists — so the process that would
    /// answer the request is the process that will not start. It is the same
    /// reason `superbackup init` writes the vault itself.
    pub paths: Option<superbackup_core::paths::Paths>,
    /// The arguments this window would start a daemon with.
    ///
    /// Set by the window's own entry point, which is the only place that knows
    /// whether `--home` was on the command line. Empty for a test window,
    /// which must never start a background process.
    pub launch: Vec<String>,
    /// How the window looks: the mode, the two chosen themes, the accent,
    /// the custom themes, and the palette derived from them.
    ///
    /// This is the window's own, read from `appearance.json` before the first
    /// frame rather than received from the daemon — see
    /// [`appearance`](super::appearance) for why. A window that was not told
    /// its paths (a test, the screenshot harness) has one that reads and
    /// writes nothing.
    pub look: appearance::Look,
    /// What was found of Docker and WSL on this machine: what the optional
    /// sidebar groups, the engine card and Settings › Containers & WSL are
    /// drawn from. Nothing, until the daemon reports it — which is also what
    /// keeps both groups hidden under `Auto`. The gallery and the tests fill
    /// it from [`fixtures`](super::fixtures).
    pub found: sections::Found,
    /// What the daemon has said of the engines, their containers and the
    /// WSL distributions, and what should be asked of it next. `found` is
    /// drawn from this once a frame; the Containers and WSL screens read it
    /// directly.
    pub engines: Engines,
    /// What the shell remembers for this person: which sidebar groups are
    /// folded, whether the sidebar is a strip, whether the optional groups
    /// are shown, and the Containers & WSL choices. Kept in `window.json`
    /// beside `appearance.json`, never in the machine-wide directory.
    pub sections: sections::Store,
    /// The sidebar's `Start Docker Desktop` was pressed. Starting an engine
    /// is the daemon's to do; this is the request, waiting for it.
    pub engine_start_requested: bool,
    /// The choosers may look at this PC — its folders, its disks, the
    /// OneDrive and Google Drive apps — for their found lines. Only the
    /// window that talks to a real daemon may: a test or a screenshot is
    /// told what there is, and reads nothing of the machine it runs on.
    pub(crate) looks_at_this_pc: bool,
    tokens: Tokens,
    style_installed: bool,
    system_dark: bool,
    /// When the unlock in flight stops being worth waiting for.
    ///
    /// See [`App::settle_unlock`]. `None` means no unlock is outstanding.
    unlock_deadline: Option<std::time::Instant>,
    /// Set once the first frame has issued the opening requests.
    opened: bool,
    /// Ticks up whenever the status snapshot should be refetched.
    last_refresh: Option<std::time::Instant>,
}

impl App {
    /// A window talking to a real daemon.
    pub fn new(ctx: &Context, endpoint: String, timeout: Duration) -> App {
        let daemon: Arc<dyn Daemon> = Arc::new(daemon::IpcDaemon::new(endpoint, timeout));
        let mut app = App::new_with_daemon(ctx, daemon);
        app.looks_at_this_pc = true;
        app
    }

    /// The same, told where its configuration lives.
    ///
    /// A window that knows its `Paths` can complete a first run; one that does
    /// not simply never offers to, which is the right behaviour for the mock
    /// windows used by tests and the screenshot harness.
    pub fn with_paths(mut self, paths: superbackup_core::paths::Paths) -> App {
        // A missing vault *is* the first run. Starting the flow here rather
        // than waiting for a daemon reply matters because on a first run there
        // is no daemon to reply: it will not start until this flow has done
        // its work. Before this, `begin_onboarding` was reachable only from
        // the screenshot harness, so a fresh install opened a window with
        // nothing in it and no way forward.
        if !superbackup_core::config::is_initialised(&paths) {
            self.begin_onboarding();
        }
        // -- terminal dock: its preferences, and leave to start real shells.
        self.terminal.attach(&paths.data_dir);
        // Read here, synchronously, and not when the daemon first answers:
        // the first frame is drawn before any reply can arrive, onboarding
        // and the lock screen are drawn with no reply at all, and a window
        // that paints one frame in the wrong theme has flashed.
        self.look = appearance::Look::open(&paths);
        // The same directory, for the same reason: a folded group is a
        // property of this person's window, not of the machine's backups.
        self.sections = match appearance::home_for(&paths) {
            Some(home) => sections::Store::open_at(home),
            None => sections::Store::unsaved(),
        };
        self.paths = Some(paths);
        self
    }

    /// A window talking to whatever transport is handed in — a real daemon, or
    /// `MockHandler` for development and tests.
    pub fn new_with_daemon(ctx: &Context, daemon: Arc<dyn Daemon>) -> App {
        // Fonts must be installed before the first pass: `set_fonts` takes
        // effect when the next pass begins, and the named weight families are
        // referenced by the type scale from the very first widget.
        ctx.set_fonts(theme::fonts());
        let system_dark = ctx.style().visuals.dark_mode;
        let mut look = appearance::Look::unsaved();
        let tokens = look.refresh(system_dark).unwrap_or(look.current().tokens);
        ctx.set_style(theme::style(&tokens));

        App {
            update_announced: None,
            update_asked: false,
            data: Data::new(),
            nav: Nav::new(),
            toasts: Toasts::default(),
            bridge: Bridge::spawn(daemon, ctx.clone()),
            screens: screens::Screens::default(),
            terminal: crate::gui::terminal::Panel::default(),
            modal: None,
            onboarding: None,
            pending: None,
            blocked: None,
            paths: None,
            launch: Vec::new(),
            look,
            found: sections::Found::default(),
            engines: Engines::new(),
            sections: sections::Store::unsaved(),
            engine_start_requested: false,
            looks_at_this_pc: false,
            tokens,
            style_installed: true,
            system_dark,
            unlock_deadline: None,
            opened: false,
            last_refresh: None,
        }
    }

    // -- routing ------------------------------------------------------------

    pub fn go(&mut self, route: Route) {
        // Opening Activity refetches the history behind it. Without this the
        // screen shows whatever was true when the window opened, which for a
        // long-lived tray session is stale by hours.
        let refresh_history =
            matches!(route, Route::Activity) && !matches!(self.nav.current(), Route::Activity);
        // Going into a folded group unfolds it: the row that is now current
        // must be on screen (`SECTIONS_SPEC.md` §2.6).
        if let Some(group) = route.section().group() {
            self.sections.prefs.set_folded(group, false);
        }
        self.nav.go(route);
        if refresh_history {
            self.ask(Intent::History, Request::JobHistory { job: None, limit: 200 });
        }
    }

    /// Go to a settings card: open its category, and have the page scroll
    /// the card into view and mark it once.
    pub fn go_setting(&mut self, anchor: SettingsAnchor) {
        self.screens.settings.reveal = Some(anchor);
        self.screens.settings.reveal_shown = false;
        self.screens.settings.reveal_probe = None;
        self.screens.settings.reveal_tries = 0;
        self.go(Route::Settings(anchor.section()));
    }

    /// Back and Forward, from the top bar and `Alt+Left` / `Alt+Right`.
    pub fn go_back(&mut self) {
        self.nav.back();
    }

    pub fn go_forward(&mut self) {
        self.nav.forward();
    }

    pub fn route(&self) -> Route {
        self.nav.current().clone()
    }

    pub fn open_modal(&mut self, modal: Modal) {
        self.modal = Some(modal);
    }

    pub fn close_modal(&mut self) {
        self.modal = None;
    }

    pub fn modal_is_unlock(&self) -> bool {
        matches!(self.modal, Some(Modal::Unlock(_)))
    }

    /// For screenshots and render tests: keep whatever has been put into
    /// `data` rather than replacing it with the daemon's first replies.
    pub fn preview_mode(&mut self) {
        self.opened = true;
        self.data.loading = false;
        self.data.link_up = true;
        // The machine is what a fixture says it is, or nothing.
        self.engines.freeze();
        // A screenshot or a render test must never start a browser.
        self.screens.google_setup.dry_browser = true;
        // Nor look at the disks, the user's folders or the Drive app of the
        // machine it runs on: the choosers are told what there is.
        if self.screens.new_job.machine.is_none() {
            self.screens.new_job.machine = Some(Default::default());
        }
        if self.screens.new_destination.machine.is_none() {
            self.screens.new_destination.with_machine(Default::default());
        }
        self.screens.destination_editor.gdrive.get_or_insert_with(Vec::new);
    }

    pub fn begin_onboarding(&mut self) {
        self.onboarding = Some(screens::onboarding::Onboarding::default());
    }

    pub fn onboarding_goto(&mut self, step: OnboardingStep) {
        if self.onboarding.is_none() {
            self.begin_onboarding();
        }
        if let Some(o) = &mut self.onboarding {
            o.step = step;
        }
    }

    // -- talking to the daemon ---------------------------------------------

    pub fn ask(&self, intent: Intent, request: Request) {
        self.bridge.send(intent, request);
    }

    pub fn refresh(&mut self) {
        for (intent, request) in daemon::initial_requests() {
            self.ask(intent, request);
        }
        // The engines are asked by their own store, at the next frame.
        self.engines.refresh_all();
        self.last_refresh = Some(std::time::Instant::now());
    }

    /// Drain everything the worker has posted since the last frame.
    pub fn pump(&mut self) {
        let messages = self.bridge.drain();
        // Run history is fetched once, when the window opens. A run that
        // finishes afterwards therefore never appeared: Activity kept saying
        // "Nothing has run yet" over a backup that had just written 14 GB. A
        // finished run is the event that makes the fetched history stale, so
        // it is the event that refetches it — along with the destinations,
        // whose "last verified" the run has just moved.
        let mut run_finished = false;
        let mut restore_ended: Option<std::result::Result<String, String>> = None;
        for message in messages {
            if let Incoming::Stream(item) = &message {
                if let superbackup_core::ipc::protocol::StreamItem::Event { event } = &**item {
                    if event.kind == "job.finished" {
                        run_finished = true;
                    }
                }
                // A restore reports itself through the same progress stream a
                // backup does, keyed by the run id the request came back with.
                // Nothing was listening, so the dialog sat on "Estimating…"
                // for ever over a restore that had already finished — the
                // daemon logged `restore.finished` while the window span.
                if let superbackup_core::ipc::protocol::StreamItem::Progress {
                    run_id,
                    status,
                    progress,
                    ..
                } = &**item
                {
                    // And so does a restore of containers or of a
                    // distribution, whose page shows the bytes.
                    self.restore_progress(*run_id, progress);
                    if let Some(Modal::RestoreOptions(state)) = &mut self.modal {
                        if state.run_id == Some(*run_id) {
                            state.progress = Some((**progress).clone());
                            restore_ended = match status {
                                superbackup_core::state::RunStatus::Succeeded
                                | superbackup_core::state::RunStatus::SucceededWithWarnings => {
                                    Some(Ok(state.target.clone()))
                                }
                                superbackup_core::state::RunStatus::Failed => {
                                    Some(Err(copy::restore::PROGRESS_FAILED.to_string()))
                                }
                                _ => None,
                            };
                        }
                    }
                }
            }
            if let Incoming::EnginesChanged(engine) = &message {
                self.engines_changed(engine.as_deref());
            }
            self.deliver(&message);
            self.data.apply(message);
        }
        // And an answer that never arrives ends it too. A request whose reply
        // is lost — a daemon killed mid-call, a pipe that accepted the write
        // and then died — produces no message at all, so the loop above cannot
        // be what notices.
        if self.unlock_deadline.is_some_and(|at| std::time::Instant::now() >= at) {
            self.settle_unlock(copy::vault::UNLOCK_NO_ANSWER);
        }
        if let Some(outcome) = restore_ended {
            // Close the dialog and say what happened. Leaving it open over a
            // finished restore is what made the feature look broken.
            self.modal = None;
            match outcome {
                Ok(target) => self.toasts.success(copy::restore_finished_toast(&target)),
                Err(reason) => self.toasts.danger(copy::restore::PROGRESS_FAILED, reason),
            }
            self.ask(Intent::Fire, Request::Status {});
        }
        if run_finished {
            self.ask(Intent::History, Request::JobHistory { job: None, limit: 200 });
            self.ask(Intent::Destinations, Request::DestinationList {});
        }
        // A lagged stream means items were dropped, so the picture on screen is
        // stale: resynchronise from a fresh snapshot rather than guessing.
        if self.data.lagged {
            self.data.lagged = false;
            self.ask(Intent::Status, Request::Status {});
        }

        // Once per window, and never before the daemon has answered anything:
        // asking on the first frame would race the connection and report a
        // failure about a socket that was still being opened.
        //
        // `force: false`, so the daemon applies the weekly interval rather than
        // this window doing it. A machine whose tray is opened ten times a day
        // must not make ten requests, and the interval is a setting that lives
        // with the daemon's configuration, not in a window's memory.
        if !self.update_asked && !self.data.loading && self.data.link_up {
            self.update_asked = true;
            if self.data.settings.self_update.enabled {
                self.ask(Intent::UpdateCheck, Request::AppUpdateCheck { force: false });
            }
        }
    }

    /// One answer from the daemon, dispatched to whoever asked for it.
    ///
    /// Separate from `pump` so that a test can hand the window a single
    /// message — the only practical way to assert what happens when the answer
    /// is a failure, which is the case that historically went unhandled.
    fn deliver(&mut self, message: &Incoming) {
        match message {
            Incoming::Failed(intent, payload, sent) => {
                self.report(intent.clone(), payload.clone(), sent)
            }
            Incoming::Reply(intent, reply) => self.on_reply(intent.clone(), reply),
            _ => {}
        }
        // Whatever the arms above did or did not do with it, an answer to an
        // unlock ends the attempt. See `settle_unlock`.
        match message {
            Incoming::Failed(Intent::Unlock, payload, _) => {
                let note = payload.message.clone();
                self.settle_unlock(&note);
            }
            Incoming::Reply(Intent::Unlock, _) => self.settle_unlock(copy::vault::UNLOCK_REFUSED),
            _ => {}
        }
    }

    fn on_reply(&mut self, intent: Intent, reply: &Reply) {
        if self.engines_reply(&intent, reply) {
            return;
        }
        if self.backup_reply(&intent, reply) {
            return;
        }
        if self.restore_reply(&intent, reply) {
            return;
        }
        match (&intent, reply) {
            // Routed by the reply alone, whatever intent it came back under.
            // A change that needed the passphrase confirmed first is sent
            // again as a plain `Fire` once it has been, and an answer that
            // arrived that way must still reach the setup that is waiting
            // for it — or the browser never opens.
            (_, Reply::GoogleSignIn(reply)) => self.google_sign_in_reply(reply),
            (_, Reply::GoogleFolder(reply)) => self.google_folder_reply(reply),
            (Intent::GoogleAccountTest(id), Reply::Probe(reply)) => {
                self.google_account_tested(*id, reply)
            }
            (Intent::Unlock, Reply::Unlocked(r)) if r.unlocked => {
                self.toasts.success(copy::vault::UNLOCKED_TOAST);
                self.modal = None;
                // The passphrase must not outlive the unlock that used it.
                self.screens.locked.clear();

                // Record the unlock *before* doing what it unblocked.
                //
                // `pump` calls this and then `Data::apply`, which is what
                // normally moves `snapshot.unlocked`. So everything below ran
                // while the window still believed the vault was shut: the
                // remembered action went through `Data::gate`, was told
                // `NeedsUnlock`, and raised a second passphrase prompt on top
                // of the one that had just succeeded. The user typed it, the
                // status reply landed, and they were asked again — with the
                // status strip in the corner already reading "Unlocked".
                //
                // A by-hand unlock grants both tiers, so both are true here.
                // `Data::apply` sets the same values a moment later from the
                // same reply, which costs nothing and keeps one writer honest.
                if let Some(snapshot) = &mut self.data.snapshot {
                    snapshot.unlocked = true;
                    snapshot.confirmed = true;
                }

                self.perform_pending();
                self.perform_blocked();
                self.ask(Intent::Status, Request::Status {});
                // Everything behind the lock screen is stale by however long
                // the vault was shut.
                self.refresh();
            }
            (Intent::Lock, Reply::Unlocked(_)) => {
                self.toasts.info(copy::vault::LOCKED_TOAST);
                self.screens.locked.clear();
                self.ask(Intent::Status, Request::Status {});
            }
            (Intent::RunJob(name), Reply::Started(started)) => {
                if started.started {
                    self.toasts.success(copy::toast_run_started(name));
                } else if let Some(note) = &started.note {
                    self.toasts.info(note.clone());
                }
                self.ask(Intent::Status, Request::Status {});
            }
            (Intent::PreviewFile(name), Reply::Preview(reply)) => {
                // Opening a file hands it to whatever the system associates
                // with it — which for an executable or a script means running
                // it. Restoring something from a backup is not consent to run
                // it, so those are shown in their folder instead.
                let path = std::path::PathBuf::from(&reply.path);
                // Text is read here rather than handed to the system. A README
                // pulled out of a backup opens an editor over a copy in a
                // cache directory otherwise — surprising, and easy to mistake
                // for the real file, which is the mistake a restore tool must
                // not encourage.
                if let Some(text) = reply.text.clone() {
                    self.modal = Some(Modal::Document(crate::gui::modals::DocumentState {
                        title: copy::restore_preview_title(name),
                        path: reply.path.clone(),
                        content: text,
                        truncated: reply.text_truncated,
                        loading: false,
                        error: None,
                    }));
                } else if reply.executable {
                    let shown = path.parent().map(|p| p.to_path_buf()).unwrap_or(path);
                    let _ = open::that_detached(&shown);
                    self.toasts.warning(copy::restore_preview_runnable(name));
                } else if let Err(e) = open::that_detached(&path) {
                    self.toasts.warning(format!("{}: {name}: {e}", copy::restore::PREVIEW_FAILED));
                } else {
                    self.toasts.info(copy::restore_preview_opened(name));
                }
            }
            (Intent::SaveJob(name), Reply::Job(_)) => {
                self.toasts.success(copy::toast_saved(name));
                self.ask(Intent::Jobs, Request::JobList { include_disabled: true });
            }
            (Intent::SaveJobAndRun(name), Reply::Job(reply)) => {
                // The id comes from the daemon's answer. The client never knows
                // it before this point, because the daemon mints it.
                let id = reply.job.id.to_string();
                let name = name.clone();
                self.toasts.success(copy::toast_created(&name));
                self.ask(Intent::RunJob(name), Request::JobRun { job: id, dry_run: false });
                self.ask(Intent::Jobs, Request::JobList { include_disabled: true });
            }
            (Intent::DeleteJob(name), Reply::Ack(_)) => {
                self.toasts.success(copy::toast_deleted(name));
                self.ask(Intent::Jobs, Request::JobList { include_disabled: true });
            }
            (Intent::SaveDestination(name), Reply::Destination(_)) => {
                self.toasts.success(copy::toast_saved(name));
                self.ask(Intent::Destinations, Request::DestinationList {});
            }
            (Intent::CreateDestination(name), Reply::Destination(reply)) => {
                // A destination with no repository verifies as reachable and
                // then refuses every real operation, and the only way to fix
                // that was to already know "Create repository" existed. Adding
                // one is the moment the intent is unambiguous, so it is the
                // moment to ask — and the id to ask about only exists in this
                // reply, because the daemon assigns it.
                let id = reply.destination.id;
                self.toasts.success(copy::toast_created(name));
                self.data.destinations.push((*reply.destination).clone());
                self.ask(Intent::Destinations, Request::DestinationList {});
                self.open_modal(Modal::Confirm(modals::create_repository_confirm(&self.data, id)));
            }
            (Intent::DeleteDestination(name), Reply::Ack(_)) => {
                self.toasts.success(copy::toast_removed(name));
                self.ask(Intent::Destinations, Request::DestinationList {});
            }
            (Intent::SaveProvider(name), Reply::Provider(reply)) => {
                self.toasts.success(copy::toast_saved(name));
                // Before anything else: the access key and secret the editor
                // was holding, written against the id the daemon assigned
                // rather than the one the draft was carrying.
                self.store_provider_credentials(&reply.provider);
                self.ask(Intent::Providers, Request::ProviderList {});
                // Created from inside a destination editor: select it there and
                // go back, so the round trip finishes where it started.
                if self.screens.destination_editor.awaiting_new_provider {
                    self.screens.destination_editor.awaiting_new_provider = false;
                    let provider_id = reply.provider.id;
                    self.data.providers.push((*reply.provider).clone());
                    if let Some(draft) = &mut self.screens.destination_editor.draft {
                        if let superbackup_core::model::DestinationKind::S3 {
                            provider_id: slot,
                            ..
                        } = &mut draft.kind
                        {
                            *slot = provider_id;
                        }
                        let id = draft.id;
                        let is_new = self.data.destination(&id).is_none();
                        self.go(if is_new {
                            Route::DestinationDraft
                        } else {
                            Route::DestinationEditor(id)
                        });
                    }
                }
            }
            (Intent::DeleteProvider(name), Reply::Ack(_)) => {
                self.toasts.success(copy::toast_removed(name));
                self.ask(Intent::Providers, Request::ProviderList {});
            }
            (Intent::TestDestination(id), Reply::Probe(probe)) => {
                let name = self.data.destination_name(id);
                self.screens.destinations.probe(*id, probe.clone());
                // The destinations list renders this result itself, as a
                // banner that stays put and can be read at leisure. Toasting
                // the same sentence on top of it said everything twice —
                // twice over, once per destination, in a stack that covered
                // the list it was describing. The toast is for when the
                // result is *not* already on screen: pressed from an editor,
                // from the dashboard, or from the tray.
                let shown_in_place = matches!(self.nav.current(), Route::Destinations);
                if !shown_in_place {
                    if probe.reachable && probe.writable {
                        // Reachable and writable is a pass even when there is
                        // no repository in it yet: those are separate
                        // questions, and reporting the second as a failure of
                        // the first is what made a working bucket read as
                        // unreachable.
                        match probe.detail.as_deref().filter(|d| !d.is_empty()) {
                            Some(note) => self.toasts.info(format!("{name}: {note}")),
                            None => self.toasts.success(copy::dest_verify_ok_toast(&name)),
                        }
                    } else {
                        self.toasts.danger(
                            name,
                            probe
                                .detail
                                .clone()
                                .unwrap_or_else(|| copy::dest::STATUS_UNREACHABLE.into()),
                        );
                    }
                }
                self.ask(Intent::Destinations, Request::DestinationList {});
            }
            (Intent::TestProvider(id), Reply::Buckets(reply)) => {
                // The outcome is kept on the editor screen, but Test is also on
                // every row of the providers *list* — where nothing rendered it,
                // so pressing it there looked like the button did nothing at
                // all. A toast reaches the user wherever they pressed it.
                //
                // `credentials_ok` without `listed` is a success with a
                // caveat: the key is right and simply may not enumerate
                // buckets. It gets a warning rather than a danger toast,
                // because telling someone their working key is broken is the
                // one answer that is actually wrong.
                let name = self.data.provider_name(id);
                let detail = reply.detail.clone().unwrap_or_default();
                if reply.listed {
                    self.toasts.success(copy::toast_provider_reachable(
                        &name,
                        &copy::prov_test_ok(reply.buckets.len()),
                    ));
                } else if reply.credentials_ok {
                    self.toasts.warning(copy::toast_provider_reachable(&name, &detail));
                } else {
                    self.toasts.warning(copy::toast_provider_unreachable(&name, &detail));
                }
                self.screens.provider_editor.probe(*id, reply);
                self.ask(Intent::Providers, Request::ProviderList {});
            }
            (Intent::ListBuckets(id), Reply::Buckets(reply)) => {
                self.screens.destination_editor.buckets_arrived(*id, reply);
            }
            (Intent::ListObjects(id), Reply::Objects(reply)) => {
                self.screens.destination_editor.objects_arrived(*id, reply);
            }
            (Intent::CreateRepository(id), Reply::Repository(repo)) => {
                let name = self.data.destination_name(id);
                if repo.created || repo.connected {
                    self.toasts.success(copy::toast_repo_created(&name));
                }
                self.screens.destination_editor.repository_done(repo.clone());
                self.ask(Intent::Destinations, Request::DestinationList {});
            }
            (Intent::ClearPreview(id), Reply::Cleared(cleared)) => {
                self.screens.destination_editor.clearing = None;
                let name = self.data.destination(id).map(|d| d.name.clone()).unwrap_or_default();
                if let Some(blocked) = &cleared.blocked {
                    // Object Lock or a retention policy: nobody can delete
                    // these, including us, so the answer is the way round it
                    // rather than a retry.
                    let mut confirm = Confirm::new(
                        copy::dest::CLEAR_BLOCKED_TITLE,
                        blocked.reason.clone(),
                        copy::action::CLOSE,
                    )
                    .safe()
                    .bullet(format!("Use instead: {}", blocked.suggested_location))
                    .bullet(format!("Delete by hand: {}", blocked.delete_by_hand));
                    if let Some(bucket) = &blocked.bucket {
                        confirm = confirm.bullet(format!("Bucket: {bucket}"));
                    }
                    if blocked.reupload_required {
                        confirm = confirm.danger_bullet(copy::dest::CLEAR_REUPLOAD);
                    }
                    self.modal = Some(Modal::Confirm(confirm.action(ConfirmAction::Nothing)));
                } else if cleared.removed == 0 {
                    self.toasts.info(copy::dest::CLEAR_EMPTY);
                } else {
                    // The names the rehearsal found become the bullets, so
                    // what is agreed to is a list of real objects rather than
                    // the idea of a prefix.
                    let mut confirm = Confirm::new(
                        copy::dest::CLEAR_TITLE,
                        copy::dest::CLEAR_BODY,
                        copy::dest::CLEAR_VERB,
                    )
                    .bullet(format!("{} in {}", cleared.removed, cleared.location))
                    .typed_confirmation(name.clone());
                    for object in cleared.sample.iter().take(6) {
                        confirm = confirm.danger_bullet(object.clone());
                    }
                    self.modal = Some(Modal::Confirm(
                        confirm.action(ConfirmAction::ClearRepository { id: *id, name }),
                    ));
                }
            }
            (Intent::ClearRepository(_), Reply::Cleared(cleared)) => {
                self.toasts.success(copy::toast_cleared(cleared.removed, &cleared.location));
                self.ask(Intent::Destinations, Request::DestinationList {});
            }
            (Intent::DestinationStats(id), Reply::StorageStats(stats)) => {
                self.data.destination_stats.insert(*id, (*stats).clone());
            }
            (Intent::GitInit(state), Reply::GitAction(reply)) => {
                if !reply.outcome.ok {
                    if let Some(Modal::GitInit(open)) = &mut self.modal {
                        open.busy = false;
                        open.error = Some(reply.outcome.detail.clone());
                    }
                    return;
                }
                // The second step, only if it was asked for, and only after
                // the first succeeded. Creating something on a forge for a
                // repository that failed to initialise would leave an empty
                // repository on GitHub and nothing pointing at it.
                if state.create_remote {
                    self.ask(
                        Intent::GitCreateRemote,
                        Request::GitCreateRemote {
                            path: state.path.display().to_string(),
                            name: state.remote_name.trim().to_string(),
                            owner: None,
                            private: state.private,
                            description: None,
                            credential: None,
                            client: Some(state.client.to_string()),
                            host: state.host.clone(),
                        },
                    );
                    return;
                }
                self.modal = None;
                self.toasts.success(reply.outcome.detail.clone());
                self.scan_git();
            }
            (Intent::UpdateCheck, Reply::AppUpdate(reply)) => {
                self.screens.about.checking = false;
                self.screens.about.update = Some((*reply).clone());
                // Told once, where it cannot be missed, and only for a version
                // this window has not already mentioned. A tray that says the
                // same thing on every poll is a tray people stop reading.
                if let Some(version) = reply.status.newer_version() {
                    if self.update_announced.as_deref() != Some(version) {
                        self.update_announced = Some(version.to_string());
                        self.toasts.info(copy::update::available(version));
                    }
                }
            }
            (Intent::UpdateInstall, Reply::AppUpdate(reply)) => {
                self.screens.about.installing = false;
                self.screens.about.restart_required = reply.restart_required;
                self.screens.about.update = Some((*reply).clone());
                if reply.restart_required {
                    self.toasts.success(copy::update::RESTART_TITLE);
                }
            }
            (Intent::GitClients, Reply::GitClients(reply)) => {
                if let Some(Modal::GitInit(open)) = &mut self.modal {
                    open.clients = reply.clients.clone();
                    // Land on one that is actually here, rather than on `gh`
                    // and a message saying it is missing.
                    if let Some(first) = reply.clients.iter().find(|c| c.installed) {
                        if !reply.clients.iter().any(|c| c.client == open.client && c.installed) {
                            open.client = first.client.clone();
                        }
                    }
                }
            }
            (Intent::GitCreateRemote, Reply::GitCreated(created)) => {
                let push = matches!(&self.modal, Some(Modal::GitInit(open)) if open.push);
                let path = match &self.modal {
                    Some(Modal::GitInit(open)) => Some(open.path.display().to_string()),
                    _ => None,
                };
                self.modal = None;
                self.toasts.success(copy::git_created(
                    &created.full_name,
                    created.private,
                    created.remote_added,
                ));
                // The push, if it was asked for, and only now: the remote has
                // to exist and be pointed at before anything can be sent to it.
                match (push, path) {
                    (true, Some(path)) => {
                        self.screens.git.acting = true;
                        self.ask(Intent::GitAction, Request::GitPush { path });
                    }
                    _ => self.scan_git(),
                }
            }
            (Intent::AgentStatus, Reply::AgentStatus(reply)) => {
                self.screens.credentials.agent = Some(reply.status.clone());
            }
            (Intent::AgentAdd, Reply::Ack(_)) => {
                // Re-ask rather than assuming: the agent is the authority on
                // what it is holding, and a page that decided for itself would
                // be showing a promise nothing is keeping.
                self.ask(Intent::AgentStatus, Request::CredentialAgentStatus {});
                self.toasts.success(copy::cred::AGENT_ADDED);
            }
            (Intent::InstallGh, Reply::Ack(_)) => {
                // The dialog is still open behind this, with its error still
                // on it. Clearing both is what makes the button look like it
                // did something.
                if let Some(Modal::GitInit(state)) = &mut self.modal {
                    state.installing_gh = false;
                    state.error = None;
                }
                self.toasts.success(copy::git::GH_INSTALLED);
            }
            (Intent::AgentRemove, Reply::Ack(_)) => {
                self.ask(Intent::AgentStatus, Request::CredentialAgentStatus {});
                self.toasts.success(copy::cred::AGENT_REMOVED);
            }
            (Intent::GenerateKey(open_it), Reply::GeneratedKey(made)) => {
                self.modal = None;
                // The public key stays on screen. Pasting it into a forge is
                // the very next thing anybody does, and a toast that scrolls
                // away would mean going to find the file.
                self.screens.credentials.last_public_key = Some(made.public_key.clone());
                // The passphrase is returned exactly once, so this is the only
                // moment it can be put in front of the user. It is in the
                // vault too — but a passphrase reachable only from inside the
                // machine it protects is no use on the day that machine is
                // what has been lost.
                if let Some(passphrase) = made.passphrase.clone() {
                    self.modal = Some(Modal::WriteDown(modals::WriteDownState {
                        purpose: modals::WriteDownPurpose::SshKey,
                        location: made.private_path.clone(),
                        passphrase,
                        acknowledged: false,
                        copied: false,
                    }));
                }
                self.toasts.success(copy::cred_key_made(&made.private_path));
                if *open_it {
                    self.ask(
                        Intent::AgentAdd,
                        Request::CredentialAgentAdd { path: made.private_path.clone() },
                    );
                }
                self.scan_credentials();
            }
            (Intent::Credentials, Reply::Credentials(reply)) => {
                self.screens
                    .credentials
                    .arrived(reply.credentials.clone(), reply.sync_folder.clone());
            }
            (Intent::CredentialRole, Reply::Ack(_)) => {
                // Re-read rather than patching the local copy: the daemon owns
                // which keys are marked, and a list that disagreed with it
                // would be a list of promises nothing is keeping.
                self.scan_credentials();
            }
            (Intent::KeyBundle, Reply::KeyBundle(bundle)) => {
                self.modal = None;
                let summary = match &bundle.from_machine {
                    Some(machine) => {
                        copy::cred_unsealed(bundle.files.len(), machine, bundle.skipped.len())
                    }
                    None => copy::cred_sealed(bundle.files.len(), &bundle.path),
                };
                self.toasts.success(summary.clone());
                self.screens.credentials.last_bundle = Some(summary);
                self.scan_credentials();
            }
            (Intent::GitDocument, Reply::Document(document)) => {
                if let Some(Modal::Document(state)) = &mut self.modal {
                    state.loading = false;
                    state.content = document.content.clone();
                    state.truncated = document.truncated;
                    state.path = document.path.clone();
                }
            }
            (Intent::GitInventory, Reply::GitInventory(reply)) => {
                self.screens.git.arrived((*reply.inventory).clone());
            }
            (Intent::GitAction, Reply::GitAction(reply)) => {
                self.screens.git.action_finished();
                let outcome = &reply.outcome;
                // Inside a "refresh them all" run, each repository is not
                // worth a toast and certainly not worth a rescan: twenty
                // pulls would mean twenty rescans, each spawning three
                // processes per repository. Failures are collected and said
                // once, at the end.
                if self.screens.git.pulling_all() {
                    if !outcome.ok {
                        self.screens.git.pull_failed.push(outcome.detail.clone());
                    }
                    self.pull_next_repository();
                    return;
                }
                if outcome.ok {
                    self.toasts.success(outcome.detail.clone());
                } else {
                    // git ran and declined. Its own words, not a paraphrase:
                    // the user is going to have to act on this in a terminal,
                    // and a rewritten message is one they cannot search for.
                    self.toasts.warning(outcome.detail.clone());
                }
                // The row that was acted on now says something else, and a
                // stale one is worse than a moment's wait.
                self.scan_git();
            }
            (Intent::Snapshots(id), Reply::Snapshots(list)) => {
                self.screens.restore.snapshots_arrived(*id, list.snapshots.clone());
            }
            (Intent::JobSnapshots(_), Reply::Snapshots(list)) => {
                self.screens.job_detail.arrived(list.snapshots.clone());
            }
            (Intent::Browse(id, path), Reply::Listing(listing)) => {
                self.screens.restore.listing_arrived(*id, path.clone(), listing.clone());
            }
            (Intent::Restore, Reply::Started(started)) => {
                self.screens.restore.restore_started();
                // The run the daemon assigned. The dialog needs it to
                // recognise its own progress on the stream, which is the only
                // way it learns the restore has finished.
                if let Some(Modal::RestoreOptions(state)) = &mut self.modal {
                    state.run_id = Some(started.run_id);
                }
            }
            (Intent::Pause, Reply::Pause(pause)) => {
                if pause.pause.paused {
                    match pause.pause.until {
                        Some(until) => self.toasts.info(copy::toast_paused(&format::clock(until))),
                        None => self.toasts.info(copy::set::PAUSE_ACTIVE_FOREVER),
                    }
                } else {
                    self.toasts.info(copy::toast::RESUMED);
                }
                self.ask(Intent::Status, Request::Status {});
            }
            (Intent::Doctor, Reply::Doctor(report)) => {
                self.screens.settings.doctor_arrived(report.clone());
            }
            (Intent::PreviewJob(job_id, name), Reply::Started(started)) => {
                self.screens.preview.accepted(*job_id, started.run_id);
                self.toasts.info(copy::preview_started(name));
                self.ask(Intent::Status, Request::Status {});
            }
            (Intent::KopiaProbe, Reply::KopiaProbe(probe)) => {
                self.screens.settings.kopia_probe_arrived(probe.clone());
            }
            (Intent::CheckKey(id), Reply::KeyCheck(check)) => {
                self.screens.destination_editor.key_check_arrived(*id, check.clone());
                let name = self.data.destination_name(id);
                if check.valid {
                    self.toasts.success(copy::keys::CHECK_OK);
                } else if check.no_repository {
                    self.toasts.info(copy::keys::CHECK_NONE);
                } else {
                    self.toasts.danger(name, copy::keys::CHECK_BAD);
                }
            }
            (Intent::ExportKeys, Reply::KeyExport(export)) => {
                // The document never lands in `Data`: the modal owns it, and
                // closing the modal is what forgets it.
                if let Some(Modal::ExportKeys(state)) = &mut self.modal {
                    state.document_arrived(export.clone());
                }
            }
            (Intent::Service, Reply::Service(_)) => {}
            (Intent::SecretRefs, Reply::SecretRefs(refs)) => {
                self.screens.provider_editor.secret_refs(refs.refs.clone());
            }
            _ => {}
        }
    }

    /// One error, at the place the user can act on it. A failure never becomes
    /// a toast *and* a banner (`UX_SPEC.md` §16.2).
    fn report(
        &mut self,
        intent: Intent,
        payload: superbackup_core::ipc::protocol::ErrorPayload,
        sent: &Request,
    ) {
        use superbackup_core::error::ErrorCode as E;
        // Before anything else, and for every code: a Google request that was
        // refused must stop its spinner, including the refusals the arms
        // below deliberately say nothing about.
        self.google_request_failed(&intent, &payload);
        // And the same for the engines: a listing that failed is said on the
        // screen that wanted it, and a container that would not stop is said
        // at once, whatever the code — a request that timed out is an `Ipc`
        // error, which the arm below says nothing about.
        if self.engines_failed(&intent, &payload) {
            return;
        }
        // A plan that could not be worked out is said where the plan would
        // have been, and a job that could not be made is said on its sheet.
        if self.backup_failed(&intent, &payload) {
            return;
        }
        // And so is a restore plan, and a restore that was not started.
        if self.restore_failed(&intent, &payload) {
            return;
        }
        match payload.code {
            // The banner and the disabled controls already say this.
            E::Locked | E::DaemonUnreachable | E::Ipc | E::KopiaMissing => {}
            // The vault is open — the machine unlocked it at login so backups
            // run — but nobody has proved they know the passphrase, and this
            // was a change. Ask, and then carry it out, rather than reporting
            // a refusal and making the user find the button again.
            //
            // While *locked*, the lock screen is already the whole window and
            // owns the prompt; a second one over the top of it would be two
            // passphrase fields on screen at once.
            E::NeedsConfirmation => {
                if self.data.unlocked() {
                    self.confirm_then(sent.clone());
                }
            }
            E::BadPassphrase => {
                // The lock screen owns the unlock now, so it owns the refusal.
                // A toast would scroll away from the field that caused it.
                if !self.data.unlocked() && self.modal.is_none() {
                    self.screens.locked.fail(copy::err::BAD_PASSPHRASE.to_string());
                } else if let Some(Modal::Unlock(state)) = &mut self.modal {
                    state.fail();
                } else if let Some(Modal::ExportKeys(state)) = &mut self.modal {
                    state.fail(copy::err::BAD_PASSPHRASE.to_string());
                } else {
                    self.toasts.danger(copy::err::BAD_PASSPHRASE, payload.message);
                }
            }
            E::JobNotFound => {
                self.toasts.warning(copy::err::JOB_NOT_FOUND);
                self.ask(Intent::Jobs, Request::JobList { include_disabled: true });
            }
            E::JobRunning => self.toasts.warning(copy::err::JOB_RUNNING),
            E::JobCancelled => {}
            _ => match intent {
                // The git screen shows a failed scan in place, because the
                // whole page is the scan: a toast over an empty table would
                // leave the user looking at a list that says nothing is here.
                Intent::GitInventory => self.screens.git.scan_failed(payload.message),
                Intent::Credentials => self.screens.credentials.failed(payload.message),
                // The agent is optional; a machine without one is not an
                // error state, it just cannot open keys unattended.
                Intent::AgentStatus => self.screens.credentials.agent = None,
                Intent::AgentAdd | Intent::AgentRemove => self.toasts.warning(payload.message),
                Intent::InstallGh => {
                    // Back onto the dialog's own error line, replacing
                    // the "not installed" message with why installing
                    // it did not work — which is where the user is
                    // looking.
                    if let Some(Modal::GitInit(state)) = &mut self.modal {
                        state.installing_gh = false;
                        state.error = Some(payload.message.clone());
                    }
                    self.toasts.warning(payload.message);
                }
                Intent::GenerateKey(_) => {
                    // The dialog stays open with the reason on it: a name that
                    // is already taken should be retyped, not restarted.
                    if let Some(Modal::NewKey(state)) = &mut self.modal {
                        state.busy = false;
                        state.error = Some(payload.message);
                    } else {
                        self.toasts.warning(payload.message);
                    }
                }
                Intent::GitInit(_) | Intent::GitCreateRemote => {
                    // The dialog stays open with the reason on it: the folder
                    // may now be a repository even though the host step
                    // failed, and closing would hide which half worked.
                    if let Some(Modal::GitInit(state)) = &mut self.modal {
                        state.busy = false;
                        state.error = Some(payload.message);
                    } else {
                        self.toasts.warning(payload.message);
                    }
                }
                Intent::KeyBundle => {
                    // The dialog stays open with the reason on the field: a
                    // mistyped passphrase should be retyped, not restarted.
                    if let Some(Modal::KeyBundle(state)) = &mut self.modal {
                        state.busy = false;
                        state.error = Some(payload.message);
                    }
                }
                Intent::GitDocument => {
                    if let Some(Modal::Document(state)) = &mut self.modal {
                        state.loading = false;
                        state.error = Some(payload.message);
                    }
                }
                Intent::GitAction => {
                    self.screens.git.action_finished();
                    if self.screens.git.pulling_all() {
                        // A refusal from the daemon counts the same as a
                        // refusal from git: named at the end, and the run
                        // carries on rather than stopping at the first
                        // repository that would not move.
                        self.screens.git.pull_failed.push(payload.message);
                        self.pull_next_repository();
                        return;
                    }
                    self.toasts.warning(payload.message);
                }
                // Shown in place by the Google setup, which was told above.
                Intent::GoogleSignIn | Intent::GoogleFolder(_) | Intent::GoogleAccountTest(_) => {}
                // Errors that belong to a screen are rendered by that screen.
                Intent::TestProvider(id) => {
                    let name = self.data.provider_name(&id);
                    self.toasts.warning(copy::toast_provider_unreachable(&name, &payload.message));
                    self.screens.provider_editor.probe_failed(id, payload)
                }
                // A picker that could not be filled is not an error the user
                // has to deal with: the manual field is right there. The
                // reason is shown beside it and nothing is blocked.
                Intent::ListBuckets(id) => {
                    self.screens.destination_editor.buckets_unavailable(id, payload.message)
                }
                Intent::ListObjects(id) => {
                    self.screens.destination_editor.objects_unavailable(id, payload.message)
                }
                Intent::TestDestination(id) => self.screens.destinations.probe_failed(id, payload),
                Intent::CreateRepository(_) => {
                    self.screens.destination_editor.repository_failed(payload)
                }
                Intent::Snapshots(_) | Intent::Browse(_, _) => self.screens.restore.failed(payload),
                Intent::JobSnapshots(_) => {
                    self.screens.job_detail.failed(payload.message);
                }
                Intent::PreviewJob(job_id, _) => self.screens.preview.failed(job_id, payload),
                Intent::KopiaProbe => self.screens.settings.kopia_probe_failed(payload),
                Intent::CheckKey(id) => {
                    self.screens.destination_editor.key_check_failed(id, payload)
                }
                Intent::ExportKeys => {
                    if let Some(Modal::ExportKeys(state)) = &mut self.modal {
                        state.fail(payload.message);
                    }
                }
                _ => {
                    let title = payload.message.clone();
                    let body = payload.hint.clone().unwrap_or_default();
                    self.toasts.push(Toast::new(ToastKind::Danger, title).body(body));
                }
            },
        }
    }

    // -- intents that a locked vault can interrupt --------------------------

    fn guard(&mut self, action: Action, pending: Pending) -> bool {
        match self.data.gate(action) {
            Gate::Allowed => true,
            Gate::NeedsUnlock => {
                self.pending = Some(pending);
                self.modal = Some(Modal::Unlock(modals::UnlockState::blocking()));
                false
            }
            Gate::NeedsDaemon => {
                self.toasts
                    .danger(copy::err::DAEMON_UNREACHABLE, copy::err::DAEMON_UNREACHABLE_ACTION);
                false
            }
        }
    }

    /// Pull the next repository in a "refresh them all" run, or finish it.
    ///
    /// Sequential on purpose. `git_act` is single-flight, and twenty
    /// concurrent `git pull` processes against twenty working trees is not a
    /// refresh — it would saturate the disk, the network and the remote's
    /// rate limit at once, and produce a screen where nothing can be told
    /// apart.
    pub fn pull_next_repository(&mut self) {
        let Some(path) = self.screens.git.pull_queue.pop_front() else {
            // Done. One summary, one rescan.
            let total = self.screens.git.pull_total;
            let failed = std::mem::take(&mut self.screens.git.pull_failed);
            self.screens.git.bulk_pull_finished();
            if failed.is_empty() {
                self.toasts.success(copy::git_pulled_all(total));
            } else {
                // The count first, then git's own words for each, because the
                // user has to act on those in a terminal.
                self.toasts.warning(copy::git_pull_all_failed(total, &failed));
            }
            self.scan_git();
            return;
        };
        self.git_act(
            superbackup_core::ipc::protocol::Request::GitPull { path: path.display().to_string() },
            path,
        );
    }

    pub fn request_run(&mut self, job: &Job) {
        if !self.guard(Action::RunJob, Pending::RunJob(job.id)) {
            return;
        }
        self.ask(
            Intent::RunJob(job.name.clone()),
            Request::JobRun { job: job.id.to_string(), dry_run: false },
        );
    }

    /// Rehearse a job: report what it would copy, write nothing.
    ///
    /// Goes to the same `job.run` the real thing does, with `dry_run` set —
    /// the engine is the authority on what a rehearsal means, and a second
    /// code path would eventually disagree with it.
    pub fn request_preview(&mut self, job: &Job) {
        if !self.guard(Action::RunJob, Pending::PreviewJob(job.id)) {
            return;
        }
        self.screens.preview.started(job.id, job.name.clone());
        self.go(Route::Preview(job.id));
        self.ask(
            Intent::PreviewJob(job.id, job.name.clone()),
            Request::JobRun { job: job.id.to_string(), dry_run: true },
        );
    }

    /// Ask the daemon where kopia is and to run it for real.
    pub fn request_kopia_probe(&mut self, destination: Option<Uuid>, check_for_update: bool) {
        self.screens.settings.kopia_probe_started();
        self.ask(
            Intent::KopiaProbe,
            Request::KopiaProbe {
                destination: destination.map(|d| d.to_string()),
                check_for_update,
            },
        );
    }

    /// Check that a repository encryption key opens its repository.
    ///
    /// `key` is `None` to check the one already in the vault, which is the
    /// question "is my backup still openable?" rather than "did I type this
    /// correctly?".
    pub fn request_check_key(&mut self, destination: Uuid, key: Option<String>) {
        if !self.guard(Action::VerifyDestination, Pending::CheckKey(destination)) {
            return;
        }
        self.screens.destination_editor.key_check_started(destination);
        self.ask(
            Intent::CheckKey(destination),
            Request::DestinationCheckKey {
                destination: destination.to_string(),
                key: key.map(SecretString::from_string),
            },
        );
    }

    /// Ask for the encryption key export document.
    ///
    /// The reply carries every repository key in the clear. It is handed
    /// straight to the export modal and is never stored in [`Data`], never
    /// logged, and never held after the modal closes.
    pub fn request_key_export(&mut self, passphrase: String) {
        self.ask(
            Intent::ExportKeys,
            Request::VaultExportKeys { passphrase: SecretString::from_string(passphrase) },
        );
    }

    pub fn request_run_all(&mut self) {
        if !self.guard(Action::RunJob, Pending::RunAll) {
            return;
        }
        let jobs: Vec<Job> = self.data.jobs.iter().filter(|j| j.enabled).cloned().collect();
        for job in jobs {
            self.ask(
                Intent::RunJob(job.name.clone()),
                Request::JobRun { job: job.id.to_string(), dry_run: false },
            );
        }
    }

    pub fn request_verify(&mut self, destination: Uuid) {
        if !self.guard(Action::VerifyDestination, Pending::Verify(destination)) {
            return;
        }
        self.screens.destinations.probe_started(destination);
        self.ask(
            Intent::TestDestination(destination),
            Request::DestinationTest { destination: destination.to_string() },
        );
    }

    pub fn request_test_provider(&mut self, provider: Uuid) {
        if !self.guard(Action::TestProvider, Pending::TestProvider(provider)) {
            return;
        }
        // A Google account has no buckets to list. Its test is the sign-in.
        if self.data.provider(&provider).is_some_and(|p| p.kind.is_google()) {
            self.request_google_account_test(provider);
            return;
        }
        self.screens.provider_editor.probe_started(provider);
        // `provider.list_buckets` rather than `provider.test`: it is the same
        // authenticated call, and it comes back with the names, so the editor
        // can show what the credentials can actually see instead of only that
        // they worked. `provider.test` stays in the protocol for the CLI and
        // for agents that want a plain reachable/not answer.
        self.ask(
            Intent::TestProvider(provider),
            Request::ProviderListBuckets { provider: provider.to_string() },
        );
    }

    /// Fetch the bucket list for the destination editor's picker.
    ///
    /// Never gates the editor: if the vault is locked or the request fails,
    /// the picker degrades to the manual field, which is always present.
    pub fn request_bucket_list(&mut self, provider: Uuid) {
        if !self.data.gate(Action::TestProvider).allowed() {
            self.screens
                .destination_editor
                .buckets_unavailable(provider, copy::dest::S3_BUCKET_LOCKED.to_string());
            return;
        }
        self.screens.destination_editor.buckets_requested(provider);
        self.ask(
            Intent::ListBuckets(provider),
            Request::ProviderListBuckets { provider: provider.to_string() },
        );
    }

    /// Ask what is already stored under a destination's prefix.
    pub fn request_prefix_check(&mut self, provider: Uuid, bucket: String, prefix: String) {
        if !self.data.gate(Action::TestProvider).allowed() || bucket.trim().is_empty() {
            return;
        }
        self.screens.destination_editor.objects_requested(provider);
        self.ask(
            Intent::ListObjects(provider),
            Request::ProviderListObjects {
                provider: provider.to_string(),
                bucket,
                prefix,
                max_keys: 16,
            },
        );
    }

    /// Install the service under a named account, password and all.
    ///
    /// The order matters and is the reason this is not three lines. The
    /// handover channel has to be listening *before* the elevated process is
    /// started, because that process connects to it immediately; and the
    /// password has to be sent from a thread, because sending it waits for that
    /// connection and this one is drawing a window at sixty frames a second.
    ///
    /// The password reaches the channel and nothing else. It is not in the
    /// command line — see `platform::service::ElevatedAccount` — not in the
    /// vault, and not on disk.
    pub fn install_service_as(&mut self, username: String, password: String) {
        use superbackup_core::platform::{handover::Handover, service};

        let home = self.paths.as_ref().and_then(|paths| paths.root());
        let secret = superbackup_core::secret::Secret::from_string(password);

        // One thread for the whole exchange: opening the channel needs a tokio
        // reactor, and so does waiting on it.
        let (tx, rx) = std::sync::mpsc::channel::<Result<String, String>>();
        let sender = tx.clone();
        std::thread::spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(r) => r,
                Err(e) => {
                    let _ = sender.send(Err(e.to_string()));
                    return;
                }
            };
            runtime.block_on(async move {
                let handover = match Handover::open() {
                    Ok(h) => h,
                    Err(e) => {
                        let _ = sender.send(Err(e.to_string()));
                        return;
                    }
                };
                // The name goes back to the window, which raises the prompt;
                // this thread then blocks until the elevated process collects.
                if sender.send(Ok(handover.name().to_string())).is_err() {
                    return;
                }
                let _ = handover.send(&secret).await;
            });
        });

        let channel = match rx.recv() {
            Ok(Ok(name)) => name,
            Ok(Err(why)) => {
                self.toasts.danger(copy::set::SERVICE_INSTALL, why);
                return;
            }
            Err(_) => {
                self.toasts.danger(
                    copy::set::SERVICE_INSTALL,
                    "the channel that carries the password to the installer could not be opened."
                        .to_string(),
                );
                return;
            }
        };

        let account = service::ElevatedAccount {
            username: &username,
            password_channel: &channel,
            home: home.as_deref(),
        };
        match service::request_elevated_install_as(Some(account)) {
            Ok(()) => {
                self.toasts.info(copy::service_elevating());
                self.screens.settings.service_elevating_since = Some(std::time::Instant::now());
                self.ask(Intent::Service, Request::ServiceStatus {});
            }
            Err(e) => self.toasts.danger(copy::set::SERVICE_INSTALL, e.to_string()),
        }
    }

    pub fn request_create_repository(&mut self, destination: Uuid) {
        if !self.guard(Action::CreateRepository, Pending::CreateRepository(destination)) {
            return;
        }
        self.screens.destination_editor.repository_started();
        let encryption = self.data.destination(&destination).and_then(|d| d.encryption.clone());
        self.ask(
            Intent::CreateRepository(destination),
            Request::DestinationRepoCreate { destination: destination.to_string(), encryption },
        );
    }

    pub fn request_snapshots(&mut self, destination: Uuid) {
        if !self.guard(Action::BrowseSnapshots, Pending::BrowseSnapshots(destination)) {
            return;
        }
        self.screens.restore.snapshots_requested(destination);
        self.ask(
            Intent::Snapshots(destination),
            Request::SnapshotList { destination: destination.to_string(), job: None, limit: 0 },
        );
    }

    pub fn request_browse(&mut self, destination: Uuid, snapshot: String, path: String) {
        if !self.guard(Action::BrowseSnapshots, Pending::BrowseSnapshots(destination)) {
            return;
        }
        self.screens.restore.listing_requested(path.clone());
        self.ask(
            Intent::Browse(destination, path.clone()),
            Request::SnapshotBrowse { destination: destination.to_string(), snapshot, path },
        );
    }

    pub fn request_restore(
        &mut self,
        destination: Uuid,
        snapshot: String,
        path: String,
        target: std::path::PathBuf,
        conflict: ConflictPolicy,
    ) {
        if !self.guard(Action::Restore, Pending::Restore) {
            return;
        }
        self.ask(
            Intent::Restore,
            Request::SnapshotRestore {
                destination: destination.to_string(),
                snapshot,
                path,
                target,
                conflict,
                dry_run: false,
            },
        );
    }

    pub fn request_stop(&mut self, run_id: Uuid) {
        self.ask(Intent::StopRun, Request::JobStop { run_id });
    }

    pub fn request_stop_all(&mut self) {
        self.ask(Intent::StopRun, Request::JobStopAll {});
    }

    pub fn unlock(&mut self, passphrase: String) {
        self.unlock_deadline = Some(std::time::Instant::now() + UNLOCK_DEADLINE);
        self.ask(
            Intent::Unlock,
            Request::VaultUnlock { passphrase: SecretString::from_string(passphrase) },
        );
    }

    /// Start a daemon for this installation, if one is not already running.
    ///
    /// # Why the window does this at all
    ///
    /// Only on a first run, and only because nothing else can. The daemon
    /// refuses to start without a vault; the vault is created by this window,
    /// seconds earlier. So between "setup finished" and "the window closed"
    /// there was no daemon at all — which meant the Done step offered a "Run
    /// now" that reached nothing, the dashboard showed a locked vault it could
    /// not unlock, and typing the passphrase answered "the superbackup daemon
    /// is not running". The installation was finished and unusable.
    ///
    /// A detached child rather than a thread. The daemon holds a
    /// single-instance guard that is `!Send` and a tray icon that wants a
    /// message loop of its own, and this window is about to exit anyway: the
    /// process that outlives it should be the one that does the work.
    ///
    /// Failure is reported and not fatal. The vault exists and the
    /// configuration is written either way; what is lost is convenience.
    pub(crate) fn start_daemon(&mut self) {
        if self.launch.is_empty() {
            return;
        }
        let args: Vec<&str> = self.launch.iter().map(String::as_str).collect();
        let started = superbackup_core::ipc::client::AutoStart::current_exe(&args)
            .and_then(|autostart| autostart.spawn());
        match started {
            Ok(()) => self.data.link_up = true,
            Err(e) => self.toasts.warning(copy::daemon_not_started(&e.to_string())),
        }
    }

    /// An unlock attempt has ended, however it ended.
    ///
    /// # The bug this exists to prevent
    ///
    /// Pressing Unlock disables the button and puts "Unlocking…" on it, and
    /// there was exactly one line in the application that turned that back off
    /// again: the arm for a wrong passphrase. Everything else left it on.
    ///
    /// A vault that would not open therefore looked identical to one that was
    /// taking a long time, for ever. `report` deliberately says nothing about
    /// `DaemonUnreachable` — the banner already does — and a daemon that is
    /// still starting up answers exactly that, which is why this was worst on
    /// the launch straight after a first run: the tray had just spawned the
    /// daemon, the first unlock raced it, and the only way out was to kill the
    /// window and start again.
    ///
    /// So the end of an unlock is handled in one place, once, rather than in
    /// each of the arms that might be the last thing to happen. Anything that
    /// already ended the attempt properly — a success clears the field, a bad
    /// passphrase shows its error — leaves nothing busy and this does nothing.
    fn settle_unlock(&mut self, note: &str) {
        self.unlock_deadline = None;
        if self.screens.locked.busy {
            self.screens.locked.fail(note.to_string());
        }
        if let Some(Modal::Unlock(state)) = &mut self.modal {
            if state.busy {
                state.busy = false;
                state.error = Some(note.to_string());
            }
        }
    }

    pub fn lock(&mut self) {
        self.ask(Intent::Lock, Request::VaultLock {});
    }

    pub fn pause(&mut self, seconds: Option<u64>, reason: Option<String>) {
        self.ask(Intent::Pause, Request::ControlPause { seconds, reason });
    }

    pub fn resume(&mut self) {
        self.ask(Intent::Pause, Request::ControlResume {});
    }

    pub fn save_settings(&mut self) {
        self.ask(
            Intent::Settings,
            Request::SettingsUpdate { settings: Box::new(self.data.settings.clone()) },
        );
    }

    /// Ask for the master passphrase, then do the thing that was refused.
    ///
    /// Opening the modal rather than the lock screen is the point: the vault
    /// is not locked and nothing about the backups is interrupted. What is
    /// being asked for is a person, not a key.
    fn confirm_then(&mut self, request: Request) {
        self.blocked = Some(Box::new(request));
        if !self.modal_is_unlock() {
            self.modal = Some(Modal::Unlock(modals::UnlockState::confirming()));
        }
    }

    /// Drop the change that was waiting on a confirmation, unperformed.
    pub(crate) fn forget_blocked(&mut self) {
        self.blocked = None;
    }

    /// Re-issue the change that was refused for want of a confirmation.
    fn perform_blocked(&mut self) {
        if let Some(request) = self.blocked.take() {
            // A restore of containers or of a distribution is followed on
            // its page by the run id it is answered with, and a refusal is
            // said there: its answer has to come back as its own.
            let restore = matches!(
                *request,
                Request::ContainersRestore { .. } | Request::WslRestore { .. }
            );
            if restore {
                self.restore_resent();
            }
            self.ask(if restore { Intent::StartRestore } else { Intent::Fire }, *request);
        }
    }

    /// The change that is waiting on a confirmation, if one is.
    pub(crate) fn blocked_request(&self) -> Option<&Request> {
        self.blocked.as_deref()
    }

    /// Perform whatever the user was blocked from doing.
    fn perform_pending(&mut self) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        match pending {
            Pending::RunJob(id) => {
                if let Some(job) = self.data.job(&id).cloned() {
                    self.ask(
                        Intent::RunJob(job.name.clone()),
                        Request::JobRun { job: job.id.to_string(), dry_run: false },
                    );
                }
            }
            Pending::PreviewJob(id) => {
                if let Some(job) = self.data.job(&id).cloned() {
                    self.request_preview(&job);
                }
            }
            // Deliberately does not re-run the check with a key the user typed
            // before the vault locked: that string is gone by now, and
            // silently checking the *stored* key instead would answer a
            // different question than the one asked.
            Pending::CheckKey(id) => self.go(Route::DestinationEditor(id)),
            Pending::RunAll => self.request_run_all(),
            Pending::Verify(id) => self.request_verify(id),
            Pending::CreateRepository(id) => self.request_create_repository(id),
            Pending::TestProvider(id) => self.request_test_provider(id),
            Pending::RotateKeys(id) => {
                self.modal = Some(Modal::Rotate(modals::RotateState::new(id)));
            }
            Pending::BrowseSnapshots(id) => self.request_snapshots(id),
            Pending::Restore => self.go(Route::Restore),
        }
    }

    /// Test hook: pretend the daemon accepted a passphrase.
    pub fn complete_unlock_for_test(&mut self) {
        if let Some(s) = &mut self.data.snapshot {
            s.unlocked = true;
        }
        self.modal = None;
        self.perform_pending();
    }

    // -- the frame ----------------------------------------------------------

    /// Bring the palette up to date and hand it to egui.
    ///
    /// Runs at the top of every frame, before anything is painted, and does
    /// work on almost none of them: [`appearance::Look::refresh`] derives a
    /// palette only when the preference, the theme library, the theme being
    /// edited or the operating system's light/dark setting has changed.
    fn apply_look(&mut self, ctx: &Context) {
        // The OS setting, live. eframe reports it on Windows and macOS and on
        // the Linux desktops that publish one; where it reports nothing the
        // window keeps what it believed, rather than guessing afresh.
        if let Some(system) = ctx.system_theme() {
            self.system_dark = system == egui::Theme::Dark;
        }
        // An installation that has never chosen anything on the Appearance
        // page goes on following the old `theme` setting.
        self.look.follow_legacy(self.data.settings.theme);
        if let Some(tokens) = self.look.refresh(self.system_dark) {
            self.tokens = tokens;
            // Both of egui's styles, not only the active one. egui keeps a
            // dark and a light style and switches between them itself when
            // the OS setting flips; setting one would leave the other as
            // egui's stock theme for the frame in which that happens.
            // (`set_fonts` is never called here: it would not take effect
            // until the next pass.)
            let style = theme::style(&tokens);
            ctx.all_styles_mut(|s| *s = style.clone());
        }
        theme::install(ctx, self.tokens);
    }

    pub fn frame(&mut self, ctx: &Context) {
        self.pump();

        if !self.opened {
            self.opened = true;
            self.refresh();
        }

        self.sync_theme_editor();
        self.sync_job_editor();
        self.sync_new_destination();
        self.apply_look(ctx);

        if self.onboarding.is_some() {
            self.bridge.watch_engines(false);
            self.show_onboarding(ctx);
            self.schedule_repaint(ctx);
            return;
        }

        // A locked vault is a state of the window, not a warning inside it.
        //
        // Before this, locked was announced in four places at once — a banner,
        // a status pill, per-screen empty states and a modal — while the user
        // could still browse Jobs, Destinations and Storage providers. That is
        // both nagging and backwards: it repeats itself until the message
        // stops registering, and it protects the keys while showing the map to
        // them. `loading` is excluded so the lock screen cannot flash before
        // the first status reply says whether the vault is even locked.
        // Not `link_up`: a window that cannot reach a daemon does not know
        // the vault is unlocked, and "we do not know" has to be treated as
        // locked. It was treated as unlocked, so a machine whose daemon was
        // not running showed the whole application — the jobs, the
        // destinations, the storage providers — with a banner on top saying
        // the vault was locked. That is the exact failure the lock screen was
        // built to end: protecting the keys while publishing the map to them.
        if !self.data.loading && !self.data.unlocked() {
            // The lock screen owns unlocking, so an unlock modal on top of it
            // is two passphrase fields at once. Anything else — the About
            // dialog, a confirmation — still has to be able to draw, and a
            // blocking modal parked here with nothing to render it is a window
            // that has silently stopped accepting input.
            // The lock screen owns unlocking, so an unlock modal on top of it
            // is two passphrase fields at once. `pending` and `blocked` stay:
            // they are what the user was trying to do, and the lock screen's
            // own unlock performs them. Dropping the prompt must not drop the
            // intention behind it.
            if self.modal_is_unlock() {
                self.modal = None;
            }
            // Nothing that shows an engine is on screen.
            self.bridge.watch_engines(false);
            // -- terminal dock: not drawn while locked, and told so.
            self.terminal.vault_locked();
            self.show_locked(ctx);
            self.show_modal(ctx);
            self.schedule_repaint(ctx);
            return;
        }

        // -- terminal dock: while a shell has the keyboard the window's own
        // shortcuts stand down. `Ctrl+R` there is the shell's history search,
        // not "run every job".
        if self.modal.is_none() && !self.backup_sheet_open() {
            self.terminal.shortcuts(ctx);
        }
        if !self.terminal.captures_keyboard() {
            self.handle_shortcuts(ctx);
        }
        // After the shortcuts, which may have changed the screen: what is
        // asked of the engines depends on which screen is in front.
        self.engines_tick();
        self.restore_tick();
        // And the plans that are owed: for the sheet that is open, and for
        // the job editor's Sources when the job is a containers or WSL one.
        self.backup_tick();

        let t = self.tokens;
        let narrow = ctx.screen_rect().width() < size::BREAKPOINT;
        let collapsed = self.sidebar_collapsed(ctx.screen_rect().width());

        // The shell: three regions on one fill, and no line between any of
        // them. egui draws a separator at a panel's edge unless told not to.
        egui::TopBottomPanel::top("sb-topbar")
            .exact_height(size::TOPBAR)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(t.bg_rail)
                    .stroke(Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(14, 0)),
            )
            .show(ctx, |ui| self.top_bar(ui, collapsed));

        egui::TopBottomPanel::bottom("sb-status")
            .exact_height(size::STATUS_STRIP)
            .show_separator_line(false)
            .frame(egui::Frame::new().fill(t.bg_rail).stroke(Stroke::NONE).inner_margin(
                egui::Margin { left: 14, right: size::PANEL_GAP as i8, top: 0, bottom: 0 },
            ))
            .show(ctx, |ui| self.status_strip(ui));

        let rail_width = if collapsed { size::RAIL_COLLAPSED } else { size::RAIL };
        egui::SidePanel::left("sb-rail")
            .exact_width(rail_width)
            .resizable(false)
            .show_separator_line(false)
            .frame(
                egui::Frame::new()
                    .fill(t.bg_rail)
                    .stroke(Stroke::NONE)
                    .inner_margin(egui::Margin { left: 8, right: 8, top: 2, bottom: 8 }),
            )
            .show(ctx, |ui| self.rail(ui, collapsed));

        // -- terminal dock: under the content, beside the rail.
        let terminal_fills =
            self.terminal.show(ctx, self.modal.is_none() && !self.backup_sheet_open());
        for notice in self.terminal.take_notices() {
            self.toasts.info(notice);
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg_rail).inner_margin(egui::Margin::ZERO))
            .show(ctx, |ui| {
                // -- terminal dock: maximised, it has left the content no room.
                if terminal_fills {
                    return;
                }
                // The content panel: everything the main column has, less the
                // gap at the right. Its top touches the top bar and its
                // bottom the status bar; the two bars are its margins.
                let full = ui.max_rect();
                let panel = Rect::from_min_max(
                    full.min,
                    egui::Pos2::new(full.right() - size::PANEL_GAP, full.bottom()),
                );
                shell::begin(ui.painter(), panel, &t);

                let mut header_ui = ui.new_child(
                    egui::UiBuilder::new().max_rect(panel).layout(Layout::top_down(Align::Min)),
                );
                header_ui.set_clip_rect(panel);
                self.header(&mut header_ui, narrow);

                // Body: 4 above, `pad` at the sides and below.
                let pad = if narrow { size::CONTENT_PAD_NARROW } else { size::CONTENT_PAD };
                let content = Rect::from_min_max(
                    egui::Pos2::new(panel.left() + pad, panel.top() + size::HEADER + 4.0),
                    egui::Pos2::new(panel.right() - pad, panel.bottom() - pad),
                );
                let mut content_ui = ui.new_child(
                    egui::UiBuilder::new().max_rect(content).layout(Layout::top_down(Align::Min)),
                );
                // Clip a little wider than the layout rect. Clipping at exactly
                // the content edge shaves the outer pixel off a border or a
                // focus ring on the leftmost and rightmost widgets, which is
                // what made them look cut off rather than merely tight.
                content_ui.set_clip_rect(Rect::from_min_max(
                    egui::Pos2::new(content.left() - 4.0, content.top()),
                    egui::Pos2::new(content.right() + 4.0, content.bottom() + 4.0),
                ));
                self.banners(&mut content_ui);
                self.screen(&mut content_ui);

                // After the contents: the corners back to the shell colour,
                // and the hairline over everything.
                shell::finish(ui.painter(), panel, &t);
                self.toasts.show(ui, panel);
            });

        // The sheet first, so that a dialog asked for over it — the
        // passphrase, before a job is made — is drawn on top.
        self.backup_sheet(ctx);
        self.show_modal(ctx);
        self.appearance_dialogs(ctx);
        // Once a frame, and a no-op unless a fold or a choice changed.
        self.sections.persist();
        self.schedule_repaint(ctx);
    }

    // -- chrome -------------------------------------------------------------

    /// The bar across the top of the shell.
    ///
    /// This is the first of the specification's two stages for the window
    /// chrome: the operating system's own title bar is kept, and this bar is
    /// drawn beneath it without the application mark and without the window
    /// buttons, which the native caption already supplies. What it carries is
    /// the vault's state, which used to sit at the foot of the rail.
    fn top_bar(&mut self, ui: &mut egui::Ui, collapsed: bool) {
        let t = self.tokens;
        let width = ui.ctx().screen_rect().width();
        let (mut toggle, mut back, mut forward) = (false, false, false);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            // The word goes when the sidebar is a strip: there is 56px under
            // it, and the title bar above already says it.
            if !collapsed {
                widgets::text(ui, copy::APP_NAME, Type::SmallStrong, t.text_primary);
                ui.add_space(6.0);
            }
            let label = if collapsed { words::top::SIDEBAR_SHOW } else { words::top::SIDEBAR_HIDE };
            toggle = widgets::icon_button_compact(ui, Icon::PanelLeft, label, true).clicked();
            ui.add_space(4.0);
            widgets::vertical_rule(ui, 16.0);
            ui.add_space(4.0);
            back = widgets::icon_button_compact(
                ui,
                Icon::ArrowLeft,
                words::top::BACK,
                self.nav.can_go_back(),
            )
            .clicked();
            forward = widgets::icon_button_compact(
                ui,
                Icon::ArrowRight,
                words::top::FORWARD,
                self.nav.can_go_forward(),
            )
            .clicked();
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                self.vault_chip(ui, collapsed);
                self.terminal.top_toggle(ui);
            });
        });
        if toggle {
            self.toggle_sidebar(width);
        }
        if back {
            self.go_back();
        }
        if forward {
            self.go_forward();
        }
    }

    /// The vault's state, at the right of the top bar: an icon and one line.
    /// Clicking it locks an open vault, as Ctrl+L does, and offers to unlock
    /// a closed one.
    ///
    /// It was a two-line badge at the foot of the rail. One line is enough —
    /// "Unlocked · locks in 30 min" — and the rail's last 60 pixels now belong
    /// to navigation.
    fn vault_chip(&mut self, ui: &mut egui::Ui, short: bool) {
        let t = self.tokens;
        let unlocked = self.data.unlocked();
        const H: f32 = 26.0;
        const PAD: f32 = 8.0;
        const ICON: f32 = 14.0;
        const GAP: f32 = 6.0;

        let line = if unlocked {
            match self.data.settings.auto_lock_minutes {
                0 => copy::vault::UNLOCKED.to_string(),
                // A narrow top bar says only that it is open.
                _ if short => copy::vault::UNLOCKED.to_string(),
                minutes => {
                    // "Locks in 30 min" is a sentence on its own; after the
                    // dot it is the rest of one.
                    let locks = copy::vault_locks_in(&format::minutes(minutes));
                    let mut chars = locks.chars();
                    let rest = match chars.next() {
                        Some(first) => first.to_lowercase().chain(chars).collect::<String>(),
                        None => String::new(),
                    };
                    format!("{} · {rest}", copy::vault::UNLOCKED)
                }
            }
        } else {
            copy::vault::LOCKED.to_string()
        };
        let text_colour = if unlocked { t.text_secondary } else { t.danger.tint_text };
        let galley = widgets::galley(ui, line, Type::Small, text_colour);
        let width = PAD + ICON + GAP + galley.size().x + PAD;
        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, H), Sense::click());
        if ui.is_rect_visible(rect) {
            if !unlocked {
                ui.painter().rect_filled(rect, radius::CONTROL, t.danger.tint_bg);
            } else if response.hovered() {
                ui.painter().rect_filled(
                    rect,
                    radius::CONTROL,
                    theme::lerp(t.bg_rail, t.text_primary, 0.08),
                );
            }
            if response.has_focus() {
                widgets::focus_ring(ui, rect, radius::CONTROL);
            }
            let (icon, colour) = if unlocked {
                (Icon::LockOpen, t.success.mark)
            } else {
                (Icon::Lock, t.danger.mark)
            };
            icon.paint(
                ui.painter(),
                Rect::from_min_size(
                    egui::Pos2::new(rect.left() + PAD, rect.center().y - ICON / 2.0),
                    Vec2::splat(ICON),
                ),
                colour,
            );
            let h = galley.size().y;
            ui.painter().galley(
                egui::Pos2::new(rect.left() + PAD + ICON + GAP, rect.center().y - h / 2.0),
                galley,
                text_colour,
            );
        }
        let announce = if unlocked {
            copy::a11y_vault_unlocked(&format::minutes(self.data.settings.auto_lock_minutes))
        } else {
            copy::A11Y_VAULT_LOCKED.to_string()
        };
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &announce));
        if response.clicked() {
            if unlocked {
                self.lock();
            } else {
                self.modal = Some(Modal::Unlock(modals::UnlockState::voluntary()));
            }
        }
    }

    /// The content panel's header: 48px, the screen's title or a breadcrumb
    /// on the left, its actions on the right. It shares the panel's fill and
    /// has no rule under it — the header does not scroll, and that is the
    /// only thing that distinguishes it from what is below.
    fn header(&mut self, ui: &mut egui::Ui, narrow: bool) {
        let t = self.tokens;
        let full = ui.max_rect();
        let rect = Rect::from_min_size(full.left_top(), Vec2::new(full.width(), size::HEADER));
        let pad = if narrow { size::CONTENT_PAD_NARROW } else { size::CONTENT_PAD };
        let inner = Rect::from_min_max(
            egui::Pos2::new(rect.left() + pad, rect.top() + 9.0),
            egui::Pos2::new(rect.right() - 14.0, rect.bottom() - 9.0),
        );
        let mut ui = ui.new_child(
            egui::UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)),
        );
        ui.spacing_mut().item_spacing.x = space::M;

        let route = self.nav.current().clone();
        if route.is_sub_screen() {
            if widgets::icon_button_compact(&mut ui, Icon::ArrowLeft, copy::action::BACK, true)
                .clicked()
            {
                self.nav.back();
            }
            // Ancestors, nearest last, each a way back to itself.
            let mut ancestors = vec![route.parent()];
            if let Some(last) = ancestors.last() {
                if last.section().route() != *last {
                    ancestors.insert(0, last.section().route());
                }
            }
            for ancestor in ancestors {
                let label = match &ancestor {
                    Route::Settings(section) if *section != SettingsSection::General => {
                        section.title()
                    }
                    other => other.section().title(),
                };
                if header_crumb(&mut ui, label).clicked() {
                    self.go(ancestor);
                }
                let (chevron, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                Icon::ChevronRight.paint(ui.painter(), chevron, t.text_muted);
            }
            let title = self.screen_title();
            let on_job = matches!(route, Route::JobEditor(_) | Route::JobDraft);
            if on_job || route == Route::NewJob {
                // Only as wide as the name: a chip and the steps come after.
                let title_w = if narrow { 200.0 } else { 360.0 };
                widgets::text_capped(&mut ui, &title, Type::H2, t.text_primary, title_w);
            } else {
                widgets::elided(&mut ui, &title, Type::H2, t.text_primary, 360.0, false);
            }
            // What the job is of, beside its name.
            if on_job && !narrow {
                let chip = self.screens.job_editor.draft.as_ref().map(|job| {
                    let (icon, label) = screens::job_editor::content_chip(job);
                    match self.screens.job_editor.template {
                        Some(screens::new_job::Template::Development) => {
                            (Icon::FolderCode, copy_choosers::job::CHIP_DEV)
                        }
                        _ => (icon, label),
                    }
                });
                if let Some((icon, label)) = chip {
                    components::chip(&mut ui, Some(icon), label);
                }
            }
        } else {
            widgets::text(&mut ui, self.screen_title(), Type::H2, t.text_primary);
            // Beside a list's title: how many, and where they are.
            match route {
                Route::Containers(page) => self.containers_header_note(&mut ui, page),
                Route::Wsl(_) => self.wsl_header_note(&mut ui),
                _ => {}
            }
        }

        let left_end = ui.min_rect().right();
        let actions_start = ui
            .with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.header_actions(ui);
                ui.min_rect().left()
            })
            .inner;

        // The steps of making a job, in the room between the title and the
        // actions — when there is room.
        let step = match route {
            Route::NewJob => Some(0),
            Route::JobDraft if self.screens.job_editor.creating => Some(self.job_draft_step()),
            _ => None,
        };
        if let Some(step) = step {
            let labels = copy_choosers::new_job::STEPS;
            let width = components::steps_width(&ui, &labels);
            let room = actions_start - left_end - 2.0 * space::XL;
            if width <= room {
                let left = left_end + space::XL + (room - width) / 2.0;
                let rect = Rect::from_min_size(
                    egui::Pos2::new(left, inner.top()),
                    Vec2::new(width, inner.height()),
                );
                components::steps(&mut ui, rect, &labels, step);
            }
        }
    }

    fn screen_title(&self) -> String {
        match self.nav.current() {
            Route::JobEditor(id) | Route::JobDetail(id) => self.data.job_name(id),
            Route::DestinationEditor(id) => self.data.destination_name(id),
            Route::NewDestination => copy::dest::NEW.to_string(),
            Route::DestinationDraft => self
                .screens
                .destination_editor
                .draft
                .as_ref()
                .map(|d| d.name.trim().to_string())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| copy::dest::NEW.to_string()),
            Route::NewJob => copy_choosers::new_job::TITLE.to_string(),
            Route::JobDraft => self
                .screens
                .job_editor
                .draft
                .as_ref()
                .map(|d| d.name.trim().to_string())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| copy_choosers::new_job::TITLE.to_string()),
            Route::GoogleSetup => crate::gui::copy_gdrive::frame::TITLE.to_string(),
            Route::ProviderEditor(id) => self
                .data
                .provider(id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| copy::state::UNKNOWN.to_string()),
            Route::NewProvider => copy::prov::NEW.to_string(),
            Route::RunDetail(id) => self
                .data
                .history
                .iter()
                .find(|r| &r.run_id == id)
                .map(|r| copy::run_detail_title(&r.job_name, &format::absolute_zoned(r.started_at)))
                .unwrap_or_else(|| copy::state::UNKNOWN.to_string()),
            Route::Preview(id) => copy::preview_title(&self.data.job_name(id)),
            Route::ThemeEditor => copy_appearance::EDITOR_TITLE.to_string(),
            Route::Container(id) => match self.engines.container(id) {
                Some(container) => container.name.clone(),
                None => screens::engines::short_id(id).to_string(),
            },
            Route::Distribution(name) => name.clone(),
            Route::ContainerRestore => self.engine_restore_title(false),
            Route::WslRestore => self.engine_restore_title(true),
            other => other.section().title().to_string(),
        }
    }

    /// Global banners, in the documented precedence, at most two.
    fn banners(&mut self, ui: &mut egui::Ui) {
        let mut shown = 0;
        let mut extra = 0;

        // First, above everything: a backup stopped something and could not
        // start it again. It is down now, and nothing else on this screen
        // matters as much to the person whose database that is.
        let stranded: Vec<_> = screens::backup::stranded(&self.data.events)
            .into_iter()
            .filter(|s| !self.screens.backup.dismissed.contains(&s.event))
            .collect();
        if let Some(last) = stranded.last() {
            shown += 1;
            let title = words::backup::left_stopped;
            let names: Vec<&str> = stranded.iter().map(|s| s.name.as_str()).collect();
            let (mut go, mut dismiss) = (false, false);
            let wsl = stranded.iter().all(|s| s.wsl);
            widgets::banner(
                ui,
                widgets::BannerKind::Danger,
                &title(&names.join(", ")),
                Some(&last.message),
                |ui| {
                    dismiss = Button::ghost(words::backup::LEFT_STOPPED_DISMISS)
                        .compact()
                        .show(ui)
                        .clicked();
                    let label = if wsl {
                        words::backup::LEFT_STOPPED_WSL
                    } else {
                        words::backup::LEFT_STOPPED_CONTAINERS
                    };
                    go = Button::secondary(label).compact().show(ui).clicked();
                },
            );
            ui.add_space(space::XL);
            if go {
                self.go(if wsl {
                    Route::Wsl(crate::gui::nav::WslPage::Distributions)
                } else {
                    Route::Containers(crate::gui::nav::ContainersPage::Containers)
                });
            }
            if dismiss {
                self.screens.backup.dismissed.extend(stranded.iter().map(|s| s.event));
            }
        }

        if !self.data.unlocked() && !self.data.loading {
            if shown < 2 {
                shown += 1;
                let mut unlock = false;
                widgets::banner(
                    ui,
                    widgets::BannerKind::Danger,
                    copy::vault::BANNER_TITLE,
                    Some(copy::vault::BANNER_BODY),
                    |ui| {
                        unlock = Button::primary(copy::vault::BANNER_ACTION)
                            .compact()
                            .show(ui)
                            .clicked();
                    },
                );
                ui.add_space(space::XL);
                if unlock {
                    self.modal = Some(Modal::Unlock(modals::UnlockState::voluntary()));
                }
            } else {
                extra += 1;
            }
        }

        if self.data.paused() {
            if shown < 2 {
                shown += 1;
                let body = match self.data.paused_until() {
                    Some(until) => copy::set_pause_active(&format::clock(until)),
                    None => copy::set::PAUSE_ACTIVE_FOREVER.to_string(),
                };
                let mut resume = false;
                widgets::banner(
                    ui,
                    widgets::BannerKind::Warning,
                    &body,
                    Some(copy::set::PAUSE_BODY),
                    |ui| {
                        resume =
                            Button::secondary(copy::set::PAUSE_RESUME).compact().show(ui).clicked();
                    },
                );
                ui.add_space(space::XL);
                if resume {
                    self.resume();
                }
            } else {
                extra += 1;
            }
        }

        if self.data.kopia_missing() {
            if shown < 2 {
                shown += 1;
                let mut fix = false;
                widgets::banner(
                    ui,
                    widgets::BannerKind::Danger,
                    copy::err::KOPIA_MISSING,
                    None,
                    |ui| {
                        fix = Button::secondary(copy::err::KOPIA_MISSING_ACTION)
                            .compact()
                            .show(ui)
                            .clicked();
                    },
                );
                ui.add_space(space::XL);
                if fix {
                    self.go(Route::Settings(SettingsSection::Kopia));
                }
            } else {
                extra += 1;
            }
        }

        if !self.data.link_up && !self.data.loading {
            if shown < 2 {
                let mut retry = false;
                widgets::banner(
                    ui,
                    widgets::BannerKind::Danger,
                    copy::err::DAEMON_UNREACHABLE,
                    None,
                    |ui| {
                        retry = Button::secondary(copy::action::RETRY).compact().show(ui).clicked();
                    },
                );
                ui.add_space(space::XL);
                if retry {
                    self.refresh();
                }
            } else {
                extra += 1;
            }
        }

        if extra > 0 {
            let label = format!("+{extra} more issues");
            if widgets::link(ui, &label).clicked() {
                self.go(Route::Settings(SettingsSection::Advanced));
            }
            ui.add_space(space::L);
        }
    }

    fn status_strip(&mut self, ui: &mut egui::Ui) {
        let t = self.tokens;
        let mut go: Option<Route> = None;
        ui.horizontal_centered(|ui| {
            // Items are separated by a 12px rule with 10px either side.
            ui.spacing_mut().item_spacing.x = 10.0;

            let running = self.data.link_up;
            let colour = if running { t.success.mark } else { t.danger.mark };
            let label = if running { "Daemon running" } else { "Daemon not running" };
            widgets::status_dot(ui, colour, label, 6.0);
            // Uptime, and superbackup's own version: the version left the
            // bar to make room for the engines, and this is where it went
            // (it is also on Settings › About).
            let uptime = self
                .data
                .snapshot
                .as_ref()
                .map(|s| format!("Running for {}", format::duration(s.uptime_seconds as i64)))
                .unwrap_or_else(|| copy::state::UNKNOWN.to_string());
            let about = format!("{uptime}\nsuperbackup {}", crate::build::long());
            if widgets::text(ui, label, Type::Small, t.text_muted)
                .on_hover_text(about)
                .interact(Sense::click())
                .clicked()
            {
                go = Some(Route::Settings(SettingsSection::Advanced));
            }

            // What a narrow window gives up, in the order the specification
            // gives: the service first, then Kopia, then WSL.
            let width = ui.ctx().screen_rect().width();
            if width >= size::RAIL_BREAKPOINT {
                widgets::vertical_rule(ui, 12.0);
                let service = match &self.data.service {
                    Some(s) if s.installed && s.running => copy::set::SERVICE_INSTALLED_RUNNING,
                    Some(s) if s.installed => copy::set::SERVICE_INSTALLED_STOPPED,
                    _ => copy::set::SERVICE_NOT_INSTALLED,
                };
                if widgets::text(ui, service, Type::Small, t.text_muted)
                    .interact(Sense::click())
                    .clicked()
                {
                    go = Some(Route::Settings(SettingsSection::Service));
                }
            }

            match self.data.snapshot.as_ref().and_then(|s| s.kopia_version.clone()) {
                Some(version) => {
                    if width >= size::BREAKPOINT {
                        widgets::vertical_rule(ui, 12.0);
                        widgets::text(ui, format!("Kopia {version}"), Type::Small, t.text_muted);
                    }
                }
                // A missing engine is a warning, and is never the thing a
                // narrow window drops.
                None => {
                    widgets::vertical_rule(ui, 12.0);
                    if widgets::text(ui, "Kopia not found", Type::Small, t.warning.mark)
                        .interact(Sense::click())
                        .clicked()
                    {
                        go = Some(Route::Settings(SettingsSection::Kopia));
                    }
                }
            }

            if let Some(route) = sidebar::status_segments(self, ui, width >= 960.0) {
                go = Some(route);
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                // -- terminal dock: its toggle, at the right-hand end.
                self.terminal.status_toggle(ui);
                widgets::vertical_rule(ui, 14.0);
                if let Some(event) = self.data.events.first().cloned() {
                    let status = t.severity(event.severity);
                    let line = format!("{} {}", format::clock(event.at), event.message);
                    let width = (ui.available_width() - 20.0).max(80.0);
                    if widgets::elided(ui, &line, Type::Small, t.text_muted, width, false)
                        .interact(Sense::click())
                        .clicked()
                    {
                        go = Some(Route::Activity);
                    }
                    widgets::status_dot(ui, status.mark, event.severity_label(), 6.0);
                }
            });
        });
        if let Some(route) = go {
            self.go(route);
        }
    }

    fn show_modal(&mut self, ctx: &Context) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        // A modal that closed assigns nothing, deliberately.
        //
        // `self.modal` was already taken above, so it is None here whatever
        // happens. A modal that closes by opening another one — the git
        // repository dialog giving way to the document viewer — sets
        // `self.modal` while it runs, and writing None back over it threw that
        // away: the first dialog closed and the second never appeared, which
        // reads as a button that does nothing.
        if let Some(still_open) = modals::show(self, ctx, modal) {
            self.modal = Some(still_open);
        }
    }

    fn show_onboarding(&mut self, ctx: &Context) {
        let t = self.tokens;
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg_canvas).inner_margin(egui::Margin::ZERO))
            .show(ctx, |ui| {
                let full = ui.max_rect();
                screens::onboarding::show(self, ui);
                // Toasts, here as well as on the ordinary screen.
                //
                // `self.toasts.show` used to be called from exactly one place,
                // inside the layout the application draws once it is running.
                // Setup replaces that layout entirely, so everything setup
                // reported — "OneDrive is ready", "the first backup job was
                // not created", every line of `firstrun::Applied::problems` —
                // was raised into a screen with nowhere to put it.
                self.toasts.show(ui, full);
            });
    }

    fn screen(&mut self, ui: &mut egui::Ui) {
        match self.nav.current().clone() {
            Route::Dashboard => self.show_dashboard(ui),
            Route::Jobs => self.show_jobs(ui),
            Route::JobDetail(id) => self.show_job_detail(ui, id),
            Route::JobEditor(id) => self.show_job_editor(ui, id),
            Route::NewJob => self.show_new_job(ui),
            Route::JobDraft => self.show_job_draft(ui),
            // One screen with two tabs; the second was a sidebar row.
            Route::Destinations => {
                self.destination_tabs(ui, 0);
                self.show_destinations(ui)
            }
            Route::DestinationEditor(id) => self.show_destination_editor(ui, Some(id)),
            Route::NewDestination => self.show_new_destination(ui),
            Route::DestinationDraft => self.show_destination_editor(ui, None),
            Route::GoogleSetup => self.show_google_setup(ui),
            Route::Providers => {
                self.destination_tabs(ui, 1);
                self.show_providers(ui)
            }
            Route::ProviderEditor(id) => self.show_provider_editor(ui, Some(id)),
            Route::NewProvider => self.show_provider_editor(ui, None),
            Route::Git => self.show_git(ui),
            Route::Credentials => self.show_credentials(ui),
            Route::Restore => self.show_restore(ui),
            Route::Activity => self.show_activity(ui),
            Route::RunDetail(id) => self.show_run_detail(ui, id),
            Route::Preview(id) => self.show_preview(ui, id),
            Route::Settings(section) => self.show_settings(ui, section),
            Route::ThemeEditor => self.show_theme_editor(ui),
            Route::Containers(page) => self.show_containers(ui, page),
            Route::Container(id) => self.show_container(ui, &id),
            Route::Wsl(page) => self.show_wsl(ui, page),
            Route::Distribution(name) => self.show_distribution(ui, &name),
            Route::ContainerRestore => self.show_engine_restore(ui, false),
            Route::WslRestore => self.show_engine_restore(ui, true),
        }
    }

    fn header_actions(&mut self, ui: &mut egui::Ui) {
        match self.nav.current().clone() {
            Route::Dashboard => self.dashboard_actions(ui),
            Route::Jobs => self.jobs_actions(ui),
            Route::JobDetail(id) => self.job_detail_actions(ui, id),
            Route::JobEditor(id) => self.job_editor_actions(ui, id),
            Route::NewJob => self.new_job_actions(ui),
            Route::JobDraft => self.job_draft_actions(ui),
            Route::NewDestination => self.new_destination_actions(ui),
            Route::Destinations => self.destinations_actions(ui),
            Route::Providers => self.providers_actions(ui),
            Route::Git => self.git_actions(ui),
            Route::Credentials => self.credentials_actions(ui),
            Route::Activity => self.activity_actions(ui),
            Route::Restore => self.restore_actions(ui),
            // Every settings page: there is no Save anywhere in Settings.
            Route::Settings(_) => {
                widgets::text(
                    ui,
                    words::settings::APPLIES_IMMEDIATELY,
                    Type::Small,
                    self.tokens.text_muted,
                );
            }
            Route::ThemeEditor => self.theme_editor_actions(ui),
            Route::Containers(page) => self.containers_actions(ui, page),
            Route::Container(id) => self.container_actions(ui, &id),
            Route::Distribution(name) => self.distribution_actions(ui, &name),
            _ => {}
        }
    }

    // -- keyboard (DESIGN_SYSTEM §9.1) --------------------------------------

    fn handle_shortcuts(&mut self, ctx: &Context) {
        // A sheet has the keyboard as a dialog does; its own keys are read
        // where it is drawn.
        if self.modal.is_some() || self.backup_sheet_open() {
            return;
        }
        // The page's own keys first (`SECTIONS_SPEC.md` §15.4): they take
        // what they use, so `Ctrl+S` is not also something else below.
        match self.nav.current().clone() {
            Route::NewJob => self.new_job_keys(ctx),
            Route::NewDestination => self.new_destination_keys(ctx),
            Route::JobEditor(_) | Route::JobDraft => self.job_editor_keys(ctx),
            Route::Settings(section) => {
                // `Ctrl+Up` and `Ctrl+Down` move between the categories.
                let step = ctx.input_mut(|i| {
                    use egui::{Key, Modifiers};
                    if i.consume_key(Modifiers::COMMAND, Key::ArrowDown) {
                        1
                    } else if i.consume_key(Modifiers::COMMAND, Key::ArrowUp) {
                        -1
                    } else {
                        0
                    }
                });
                if step != 0 {
                    let all = SettingsSection::ALL;
                    let at = all.iter().position(|s| *s == section).unwrap_or(0) as i32;
                    let to = (at + step).clamp(0, all.len() as i32 - 1) as usize;
                    if to as i32 != at {
                        self.nav.replace(Route::Settings(all[to]));
                    }
                }
            }
            _ => {}
        }

        let mut go: Option<Route> = None;
        let mut refresh = false;
        let mut lock = false;
        let mut new_job = false;
        let mut run = false;
        let mut sidebar = false;
        let (mut back, mut forward) = (false, false);
        ctx.input(|i| {
            let cmd = i.modifiers.command;
            if cmd {
                for section in Section::all() {
                    if let Some(key) = section.shortcut() {
                        if i.key_pressed(key) {
                            go = Some(section.route());
                        }
                    }
                }
                if i.key_pressed(egui::Key::B) {
                    sidebar = true;
                }
                if i.key_pressed(egui::Key::N) {
                    new_job = true;
                }
                if i.key_pressed(egui::Key::R) {
                    run = true;
                }
                if i.key_pressed(egui::Key::L) {
                    lock = true;
                }
                if i.key_pressed(egui::Key::Comma) {
                    go = Some(Route::Settings(SettingsSection::General));
                }
            }
            if i.key_pressed(egui::Key::F5) {
                refresh = true;
            }
            if i.modifiers.alt && !cmd {
                back = i.key_pressed(egui::Key::ArrowLeft);
                forward = i.key_pressed(egui::Key::ArrowRight);
            }
        });
        if let Some(route) = go {
            // A shortcut to a group that is hidden goes to the setting that
            // would show it, rather than to a screen with no row lit.
            let shown = |group| {
                sections::group_shown(
                    group,
                    &self.sections.prefs,
                    &self.found,
                    sections::WSL_PLATFORM,
                )
            };
            match route {
                Route::Containers(_) if !shown(Group::Containers) => {
                    self.go_setting(SettingsAnchor::ShowContainers)
                }
                Route::Wsl(_) if !sections::WSL_PLATFORM => {}
                Route::Wsl(_) if !shown(Group::Wsl) => self.go_setting(SettingsAnchor::ShowWsl),
                route => self.go(route),
            }
        }
        if sidebar {
            self.toggle_sidebar(ctx.screen_rect().width());
        }
        if back && self.nav.can_go_back() {
            self.go_back();
        }
        if forward {
            self.go_forward();
        }
        if refresh {
            self.refresh();
        }
        if lock && self.data.unlocked() {
            self.lock();
        }
        if new_job {
            self.begin_new_job();
        }
        if run {
            // `Ctrl+R` runs the job the user is looking at, or every job from
            // the dashboard, which is what the visible controls do too.
            match self.nav.current().clone() {
                Route::JobEditor(id) => {
                    if let Some(job) = self.data.job(&id).cloned() {
                        self.request_run(&job);
                    }
                }
                _ => self.request_run_all(),
            }
        }
    }

    // -- repaint policy (L14) ----------------------------------------------

    /// egui repaints on demand. A window with nothing happening must reach
    /// zero frames per second, or a laptop loses an hour of battery to an idle
    /// backup tool.
    fn schedule_repaint(&self, ctx: &Context) {
        if let Some(delay) = self.repaint_delay() {
            ctx.request_repaint_after(delay);
        }
    }

    pub fn repaint_delay(&self) -> Option<Duration> {
        let running = !self.data.active_runs().is_empty();
        if running {
            // 30fps while something is genuinely moving.
            return Some(Duration::from_millis(33));
        }
        if self.toasts.animating() {
            return Some(Duration::from_millis(100));
        }
        if self.screens.busy() || self.modal.as_ref().map(Modal::busy).unwrap_or(false) {
            return Some(Duration::from_millis(100));
        }
        // A container is being stopped, or a terminal's command is on its
        // way: a spinner is turning.
        if !self.engines.busy.is_empty() || !self.engines.terminal_pending.is_empty() {
            return Some(Duration::from_millis(100));
        }
        // The engines store has something to do by the clock: a listing to
        // ask for once an announcement has settled, or the next look while
        // one of its screens is in front. Nothing, on any other screen.
        // And so may a plan: a change to a sheet is waiting out its pause
        // before it is asked about, or the question is out. An open sheet
        // that has its answer wants nothing.
        let engines = self.engines.wake_in(std::time::Instant::now());
        if let Some(wake) =
            [engines, self.backup_wake(), self.restore_wake()].into_iter().flatten().min()
        {
            return Some(wake.max(Duration::from_millis(20)));
        }
        // A locked, idle window still wants its auto-lock countdown to tick,
        // but once a second is plenty for a minutes-resolution label.
        if self.data.unlocked() && self.data.settings.auto_lock_minutes > 0 {
            return Some(Duration::from_secs(30));
        }
        None
    }
}

/// A tiny extension so the status strip can name a severity without matching
/// on it in three places.
trait SeverityLabel {
    fn severity_label(&self) -> &'static str;
}

impl SeverityLabel for superbackup_core::state::Event {
    fn severity_label(&self) -> &'static str {
        use superbackup_core::state::Severity as S;
        match self.severity {
            S::Debug => "Debug",
            S::Info => "Information",
            S::Warning => "Warning",
            S::Error => "Error",
        }
    }
}

/// An ancestor in the header's breadcrumb: `Body` in the muted colour, the
/// text colour under the pointer, and a way back to that page.
fn header_crumb(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let t = theme::tokens(ui.ctx());
    let size = widgets::galley(ui, label, Type::Body, t.text_muted).size();
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let colour = if response.hovered() { t.text_primary } else { t.text_muted };
        let galley = widgets::galley(ui, label, Type::Body, colour);
        ui.painter().galley(rect.min, galley, colour);
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.has_focus() {
            widgets::focus_ring(ui, rect.expand(2.0), egui::CornerRadius::same(2));
        }
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Link, true, label));
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use superbackup_core::ipc::testing::MockHandler;

    fn app() -> (App, Context) {
        let ctx = Context::default();
        let app = App::new_with_daemon(
            &ctx,
            Arc::new(daemon::MockDaemon::new(Arc::new(MockHandler::new()))),
        );
        (app, ctx)
    }

    #[test]
    fn an_idle_window_schedules_no_repaint() {
        let (mut app, _ctx) = app();
        app.data.loading = false;
        app.data.link_up = true;
        app.data.settings.auto_lock_minutes = 0;
        assert_eq!(app.repaint_delay(), None);
    }

    #[test]
    fn a_running_job_schedules_a_repaint() {
        let (mut app, _ctx) = app();
        super::super::fixtures::seed(&mut app.data);
        assert!(app.repaint_delay().unwrap_or(Duration::MAX) <= Duration::from_millis(33));
    }

    #[test]
    fn a_blocked_run_opens_the_unlock_modal_and_remembers_the_intent() {
        let (mut app, _ctx) = app();
        super::super::fixtures::seed(&mut app.data);
        if let Some(s) = &mut app.data.snapshot {
            s.unlocked = false;
        }
        let job = app.data.jobs[0].clone();
        app.request_run(&job);
        assert!(app.modal_is_unlock());
        assert_eq!(app.pending, Some(Pending::RunJob(job.id)));
    }

    #[test]
    fn unlocking_performs_the_remembered_action() {
        let (mut app, _ctx) = app();
        super::super::fixtures::seed(&mut app.data);
        if let Some(s) = &mut app.data.snapshot {
            s.unlocked = false;
        }
        let job = app.data.jobs[0].clone();
        app.request_run(&job);
        app.complete_unlock_for_test();
        assert!(app.pending.is_none(), "the intent must be consumed, not dropped");
        assert!(app.modal.is_none());
    }

    #[test]
    fn a_missing_daemon_reports_once_rather_than_opening_the_unlock_modal() {
        let (mut app, _ctx) = app();
        super::super::fixtures::seed(&mut app.data);
        app.data.link_up = false;
        let job = app.data.jobs[0].clone();
        app.request_run(&job);
        assert!(!app.modal_is_unlock());
        assert_eq!(app.toasts.len(), 1);
    }

    /// The hang that made the launch after a first run need a restart.
    ///
    /// Every one of these codes used to leave "Unlocking…" on the button with
    /// the button disabled, for ever, because the arm that handles them says
    /// nothing — correctly, since the link banner covers it — and nothing else
    /// was responsible for ending the attempt. `DaemonUnreachable` is the one
    /// that bit: the tray had just spawned the daemon and the first unlock
    /// arrived before it was listening.
    #[test]
    fn an_unlock_that_fails_stops_saying_it_is_unlocking() {
        use superbackup_core::error::ErrorCode;
        use superbackup_core::ipc::protocol::ErrorPayload;

        for code in [
            ErrorCode::DaemonUnreachable,
            ErrorCode::Ipc,
            ErrorCode::Locked,
            ErrorCode::BadPassphrase,
            ErrorCode::Internal,
        ] {
            let (mut app, _ctx) = app();
            app.screens.locked.busy = true;
            app.deliver(&Incoming::Failed(
                Intent::Unlock,
                ErrorPayload {
                    code,
                    message: "the daemon is not running".to_string(),
                    hint: None,
                    detail: None,
                },
                Box::new(Request::VaultLock {}),
            ));
            assert!(!app.screens.locked.busy, "{code:?} left the button spinning");
            assert!(app.screens.locked.error.is_some(), "{code:?} said nothing at all");
        }
    }

    /// The other way it stuck: a refusal that is not an error. `unlocked:
    /// false` fell through the reply arms untouched.
    #[test]
    fn a_refused_unlock_is_an_ending_too() {
        use superbackup_core::ipc::protocol::UnlockedReply;

        let (mut app, _ctx) = app();
        app.screens.locked.busy = true;
        app.deliver(&Incoming::Reply(
            Intent::Unlock,
            Box::new(Reply::Unlocked(UnlockedReply { unlocked: false, auto_lock_at: None })),
        ));
        assert!(!app.screens.locked.busy);
        assert!(app.screens.locked.error.is_some());
    }

    /// And a success is still a success: it clears the field rather than
    /// leaving an error on a vault that opened.
    #[test]
    fn a_successful_unlock_leaves_no_error_behind() {
        use superbackup_core::ipc::protocol::UnlockedReply;

        let (mut app, _ctx) = app();
        app.screens.locked.busy = true;
        app.screens.locked.passphrase = "correct horse battery staple".to_string();
        app.deliver(&Incoming::Reply(
            Intent::Unlock,
            Box::new(Reply::Unlocked(UnlockedReply { unlocked: true, auto_lock_at: None })),
        ));
        assert!(!app.screens.locked.busy);
        assert_eq!(app.screens.locked.error, None);
        assert!(app.screens.locked.passphrase.is_empty(), "the passphrase must not linger");
    }

    /// Unlocking must not ask for the passphrase again.
    ///
    /// The window used to perform the remembered action before recording that
    /// the vault had opened, so the action met a gate that still said locked
    /// and raised a second prompt on top of the one that had just worked.
    /// Asserted through the real reply rather than through
    /// `complete_unlock_for_test`, because that hook sets the flag first — it
    /// models the order production did not have, which is why nothing caught
    /// this.
    #[test]
    fn a_successful_unlock_does_not_ask_for_the_passphrase_again() {
        use superbackup_core::ipc::protocol::UnlockedReply;

        let (mut app, _ctx) = app();
        super::super::fixtures::seed(&mut app.data);
        if let Some(s) = &mut app.data.snapshot {
            s.unlocked = false;
        }

        // Something the user asked for that needs the vault open.
        let job = app.data.jobs[0].clone();
        app.request_run(&job);
        assert!(app.modal_is_unlock(), "a blocked run must ask");
        assert!(app.pending.is_some(), "and must remember what was blocked");

        app.deliver(&Incoming::Reply(
            Intent::Unlock,
            Box::new(Reply::Unlocked(UnlockedReply { unlocked: true, auto_lock_at: None })),
        ));

        assert!(!app.modal_is_unlock(), "it asked for the passphrase a second time");
        assert!(app.pending.is_none(), "the remembered action was dropped rather than performed");
        assert!(app.data.unlocked(), "the window still believes the vault is shut");
    }

    /// A refused change asks for the passphrase and then carries on.
    ///
    /// The alternative — reporting "you need to confirm" and stopping — makes
    /// the user find the button again, and on a machine that opens its own
    /// vault at login that is every single change they ever make.
    #[test]
    fn a_change_refused_for_want_of_a_person_is_retried_once_there_is_one() {
        use superbackup_core::error::ErrorCode;
        use superbackup_core::ipc::protocol::{ErrorPayload, UnlockedReply};

        let (mut app, _ctx) = app();
        super::super::fixtures::seed(&mut app.data);
        // The state that makes this possible: open, and nobody present.
        if let Some(s) = &mut app.data.snapshot {
            s.unlocked = true;
            s.confirmed = false;
        }

        let change = Request::MachineRename { label: "somewhere else".into() };
        app.deliver(&Incoming::Failed(
            Intent::Settings,
            ErrorPayload {
                code: ErrorCode::NeedsConfirmation,
                message: "changing anything needs your master passphrase".to_string(),
                hint: None,
                detail: None,
            },
            Box::new(change),
        ));

        assert!(app.modal_is_unlock(), "the user was not asked for anything");
        assert!(app.blocked.is_some(), "the change was dropped rather than held");

        // And once they answer, it happens.
        app.deliver(&Incoming::Reply(
            Intent::Unlock,
            Box::new(Reply::Unlocked(UnlockedReply { unlocked: true, auto_lock_at: None })),
        ));
        assert!(app.blocked.is_none(), "the held change was never re-sent");
    }

    /// Walking away from the confirmation drops the change rather than
    /// arming it for whenever the passphrase is next asked for.
    #[test]
    fn a_change_nobody_confirms_does_not_happen_later_by_surprise() {
        let (mut app, _ctx) = app();
        app.confirm_then(Request::DestinationDelete { destination: "offsite".into(), force: true });
        assert!(app.blocked.is_some());

        app.forget_blocked();
        app.modal = None;

        // A later unlock, for something else entirely, must not delete it.
        app.perform_blocked();
        assert!(app.blocked.is_none());
    }

    /// While the vault is *locked*, the lock screen owns the prompt. A modal
    /// over the top of it would put two passphrase fields on screen at once.
    #[test]
    fn a_locked_vault_is_not_asked_twice() {
        use superbackup_core::error::ErrorCode;
        use superbackup_core::ipc::protocol::ErrorPayload;

        let (mut app, _ctx) = app();
        super::super::fixtures::seed(&mut app.data);
        if let Some(s) = &mut app.data.snapshot {
            s.unlocked = false;
            s.confirmed = false;
        }

        app.deliver(&Incoming::Failed(
            Intent::Settings,
            ErrorPayload {
                code: ErrorCode::NeedsConfirmation,
                message: "locked".to_string(),
                hint: None,
                detail: None,
            },
            Box::new(Request::MachineRename { label: "x".into() }),
        ));
        assert!(!app.modal_is_unlock(), "a modal appeared over the lock screen");
    }

    /// An answer that never comes is also an ending. Pressing Unlock without
    /// anything to answer it must not leave the window waiting for ever.
    #[test]
    fn an_unlock_nobody_answers_gives_up_rather_than_waiting_for_ever() {
        let (mut app, _ctx) = app();
        app.screens.locked.busy = true;
        app.unlock("correct horse battery staple".to_string());
        // The deadline is 45 seconds away; wind it back rather than wait.
        app.unlock_deadline = Some(std::time::Instant::now());
        app.pump();
        assert!(!app.screens.locked.busy);
        assert_eq!(app.unlock_deadline, None, "a settled attempt must not fire twice");
    }

    // -- appearance ---------------------------------------------------------

    /// A home under the system temporary directory, removed afterwards. These
    /// tests never read or write the real configuration.
    struct ScratchHome(std::path::PathBuf);

    impl ScratchHome {
        fn new(tag: &str) -> ScratchHome {
            let root = std::env::temp_dir()
                .join(format!("sb-app-look-{tag}-{}", uuid::Uuid::new_v4().simple()));
            ScratchHome(root)
        }
        fn paths(&self) -> superbackup_core::paths::Paths {
            superbackup_core::paths::Paths::rooted_at(&self.0, false)
        }
    }

    impl Drop for ScratchHome {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn one_frame(app: &mut App, ctx: &Context) {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1100.0, 720.0))),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| app.frame(ctx));
    }

    fn window_on(home: &ScratchHome) -> (App, Context) {
        let (app, ctx) = app();
        (app.with_paths(home.paths()), ctx)
    }

    /// The reason appearance is the window's own file: the very first frame is
    /// already the saved theme. Nothing has been pumped from any daemon when
    /// it is drawn, the vault does not exist (so this is the onboarding
    /// screen), and egui's own default here is dark.
    #[test]
    fn the_saved_theme_is_in_force_on_the_first_frame_before_any_daemon_reply() {
        let home = ScratchHome::new("first-frame");
        let chosen = appearance::Appearance {
            mode: superbackup_core::model::Theme::Light,
            light_theme: "sand".into(),
            ..appearance::Appearance::default()
        };
        appearance::save(&home.paths().config_dir, &chosen).expect("saved by an earlier session");

        let (mut app, ctx) = window_on(&home);
        assert!(app.onboarding.is_some(), "no vault: this is a first run");
        assert!(app.data.loading, "and nothing has been heard from a daemon");
        one_frame(&mut app, &ctx);

        let sand = super::super::themes::built_in().theme("sand").expect("sand ships").tokens(None);
        assert_eq!(theme::tokens(&ctx), sand);
        assert_eq!(app.look.current().theme_id, "sand");
        assert!(!ctx.style().visuals.dark_mode);
        assert_eq!(ctx.style().visuals.panel_fill, sand.bg_canvas);
        // Both of egui's styles carry it, so an OS flip cannot show a frame of
        // egui's stock theme.
        assert_eq!(ctx.style_of(egui::Theme::Dark).visuals.panel_fill, sand.bg_canvas);
        assert_eq!(ctx.style_of(egui::Theme::Light).visuals.panel_fill, sand.bg_canvas);
    }

    /// The lock screen is the first thing most launches show, and it is drawn
    /// while the vault — and so everything the daemon guards — is closed.
    #[test]
    fn the_lock_screen_wears_the_chosen_theme() {
        let home = ScratchHome::new("locked");
        let chosen = appearance::Appearance {
            mode: superbackup_core::model::Theme::Dark,
            dark_theme: "plum".into(),
            accent: appearance::Accent::Swatch("teal".into()),
            ..appearance::Appearance::default()
        };
        appearance::save(&home.paths().config_dir, &chosen).expect("saved");

        let (mut app, ctx) = window_on(&home);
        // Past onboarding, daemon heard from, vault locked.
        app.onboarding = None;
        app.data.loading = false;
        assert!(!app.data.unlocked());
        one_frame(&mut app, &ctx);

        let built_in = super::super::themes::built_in();
        let teal = built_in.accent("teal").expect("teal ships").dark;
        let plum = built_in.theme("plum").expect("plum ships").tokens(Some(teal));
        assert_eq!(theme::tokens(&ctx), plum);
    }

    /// An installation from before any of this: only `config.json`, with the
    /// old `theme` setting. Its first frame after upgrading is right too, and
    /// the daemon's later word on the same setting is still followed.
    #[test]
    fn an_upgraded_installation_opens_in_the_mode_its_old_setting_named() {
        let home = ScratchHome::new("upgrade");
        let config_dir = home.paths().config_dir;
        std::fs::create_dir_all(&config_dir).expect("config dir");
        std::fs::write(config_dir.join("config.json"), r#"{ "settings": { "theme": "light" } }"#)
            .expect("an old config");

        let (mut app, ctx) = window_on(&home);
        // The daemon's word is put into `data` by hand below. Left to itself
        // the window would also ask the mock daemon on its first frame, and
        // whether that reply landed before or after the hand-set value was a
        // race this test sometimes lost.
        app.preview_mode();
        assert_eq!(app.data.settings.theme, superbackup_core::model::Theme::System);
        one_frame(&mut app, &ctx);
        assert_eq!(theme::tokens(&ctx), Tokens::light(), "Paper, from the old setting");

        // The daemon answers, and somebody has since set the old setting to
        // dark from another client.
        app.data.settings.theme = superbackup_core::model::Theme::Dark;
        one_frame(&mut app, &ctx);
        assert_eq!(theme::tokens(&ctx), Tokens::dark());
        assert!(!config_dir.join(appearance::FILE_NAME).exists(), "following writes nothing");
    }

    /// Once the user has chosen, the daemon's old setting is history.
    #[test]
    fn a_choice_made_here_is_not_undone_by_the_daemons_old_setting() {
        let home = ScratchHome::new("explicit");
        let (mut app, ctx) = window_on(&home);
        // As above: the hand-set value must be the one the frame sees.
        app.preview_mode();
        app.look.set_mode(superbackup_core::model::Theme::Light).expect("saved");
        app.look.set_theme("sage").expect("saved");
        one_frame(&mut app, &ctx);
        assert_eq!(app.look.current().theme_id, "sage");

        app.data.settings.theme = superbackup_core::model::Theme::Dark;
        one_frame(&mut app, &ctx);
        assert_eq!(app.look.current().theme_id, "sage");
        assert!(!theme::tokens(&ctx).dark);
    }

    /// A custom theme is found at startup, from the folder beside the
    /// preference, and a broken neighbour does not cost it.
    #[test]
    fn a_custom_theme_chosen_last_time_is_loaded_and_shown_at_startup() {
        let home = ScratchHome::new("custom");
        let config_dir = home.paths().config_dir;
        let mut look = appearance::Look::open_at(config_dir.clone());
        let id = look.library.duplicate("graphite", "Mine").expect("created");
        let mut mine = look.library.editable(&id).expect("editable");
        mine.seeds.canvas = theme::parse_hex("#202830").expect("a colour");
        look.library.save(&mine).expect("saved");
        look.set_mode(superbackup_core::model::Theme::Dark).expect("saved");
        look.set_theme(&id).expect("saved");
        std::fs::write(
            config_dir.join(super::super::theme_library::FOLDER).join("broken.json"),
            "{ not a theme",
        )
        .expect("a broken neighbour");

        let (mut app, ctx) = window_on(&home);
        one_frame(&mut app, &ctx);
        assert_eq!(app.look.current().theme_id, id);
        assert_eq!(theme::tokens(&ctx).bg_canvas, mine.seeds.canvas);
        assert_eq!(app.look.library.broken.len(), 1, "and the broken file is reported");
    }

    /// A window with no paths — every other test, and the screenshot harness —
    /// keeps working exactly as before: the old setting picks dark or light.
    #[test]
    fn a_window_without_paths_still_follows_the_old_setting() {
        let (mut app, ctx) = app();
        assert_eq!(app.look.home(), None);
        app.data.settings.theme = superbackup_core::model::Theme::Light;
        one_frame(&mut app, &ctx);
        assert_eq!(theme::tokens(&ctx), Tokens::light());
        app.data.settings.theme = superbackup_core::model::Theme::Dark;
        one_frame(&mut app, &ctx);
        assert_eq!(theme::tokens(&ctx), Tokens::dark());
    }
}
