//! The Google Drive setup: the route chooser, the eight-step wizard, the
//! editor's panel for a Drive destination, and the page for a Google account.
//!
//! ## Why this is a wizard and not a form
//!
//! Five of the eight steps happen in somebody else's web console, where
//! superbackup can see nothing. A form with a "client ID" box and a link to
//! documentation leaves the person alone for exactly the part that goes
//! wrong. So each of those steps is one screen: the page to open, the two to
//! four things to press on it, the value to type (as something to click
//! rather than retype), and what the page looks like when it worked.
//!
//! ## What the wizard knows and what it does not
//!
//! It knows what the daemon was told: Google approved the sign-in or refused
//! it, the Drive API answered or said it is switched off, the token came with
//! an expiry or without one. When a refusal names its cause, the wizard goes
//! to the step that fixes it.
//!
//! It does not know what the browser showed. Several of Google's refusals
//! never reach the application at all — a wrong client type stops at an error
//! page in the browser tab — so those are listed on the sign-in step with the
//! step each one belongs to, for the person to press. Pretending to read them
//! would be a promise the first real failure breaks.
//!
//! ## Secrets
//!
//! The client secret is typed into this window, sent to the daemon when the
//! sign-in starts, and cleared from the window's memory the moment the daemon
//! has it. Nothing else here is secret: the sign-in address carries a client
//! ID and one-time values that are in the browser's address bar a second
//! later.

use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use egui::{Align, Color32, Layout, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use uuid::Uuid;

use superbackup_core::google::error::{BROWSER_ERRORS, LINKED_APPS_URL};
use superbackup_core::google::{self, SetupStep};
use superbackup_core::ipc::protocol::{
    ErrorPayload, GoogleFolderReply, GoogleSignInFailure, GoogleSignInReply, GoogleSignInState,
    ProbeReply, Request,
};
use superbackup_core::ipc::SecretString;
use superbackup_core::model::{DestinationKind, StorageProvider};

use crate::gui::app::App;
use crate::gui::copy;
use crate::gui::copy_gdrive as text;
use crate::gui::daemon::Intent;
use crate::gui::format;
use crate::gui::icons::Icon;
use crate::gui::nav::Route;
use crate::gui::theme::{self, radius, space, Type};
use crate::gui::widgets::{self, BannerKind, Button, StepState};

/// How often a waiting sign-in asks the daemon whether it has ended.
const POLL_EVERY: Duration = Duration::from_millis(1000);

/// The widest a column of instructions is allowed to get.
const MEASURE_MAX: f32 = 620.0;
/// And the narrowest it is laid out for, however small the window.
const MEASURE_MIN: f32 = 360.0;

thread_local! {
    /// The width of the column being drawn this frame.
    ///
    /// Everything on these pages is laid out to one measure: paragraphs wrap
    /// at it, cards are as wide as it, the footer spans it. It is the lesser
    /// of [`MEASURE_MAX`] and the room there actually is — and at the default
    /// window size, beside the step rail, there is less room than the
    /// maximum. A constant put the right-hand edge of every card and the
    /// Continue button outside the window.
    ///
    /// Thread-local rather than threaded through thirty calls: it is set at
    /// the top of each page by [`fit_measure`] and read while that page is
    /// drawn, on the one thread that draws.
    static MEASURE: std::cell::Cell<f32> = const { std::cell::Cell::new(MEASURE_MAX) };
}

fn measure() -> f32 {
    MEASURE.with(std::cell::Cell::get)
}

/// Fit the measure to the room `ui` has. Called before a page draws anything.
fn fit_measure(ui: &Ui) {
    let room = ui.available_width() - space::M;
    MEASURE.with(|m| m.set(room.clamp(MEASURE_MIN, MEASURE_MAX)));
}

const RAIL_WIDTH: f32 = 236.0;
/// The rail in a window too narrow for its labels: the numbered discs alone,
/// each naming its step when pointed at.
const RAIL_WIDTH_COMPACT: f32 = 40.0;
/// Below this much room for rail and step together, the rail goes compact —
/// the instructions need the width more than the list of steps does.
const COMPACT_BELOW: f32 = 720.0;

/// Where the browser part of a sign-in has got to, as this window knows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SignIn {
    #[default]
    Idle,
    /// Asked the daemon to start; no address yet.
    Starting,
    /// The browser is open and the daemon is listening.
    Waiting {
        session: String,
        auth_url: String,
        gives_up_at: Option<DateTime<Utc>>,
    },
    /// Ended without a sign-in, for a reason that belongs on this step.
    Failed(GoogleSignInFailure),
    Cancelled,
    /// The daemon could not be asked. The message says why.
    Refused(String),
}

/// The folder in Drive this machine's backups go in.
#[derive(Debug, Clone, Default)]
pub enum Folder {
    #[default]
    None,
    /// Being found or made, for this account.
    Asking(Uuid),
    Ready(GoogleFolderReply),
    Failed(Uuid, String),
}

/// Where "done" leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReturnTo {
    /// A destination being created: on to its encryption.
    #[default]
    NewDestination,
    /// An existing destination whose account was signed in to again.
    Destination(Uuid),
    /// Started from the account's own page.
    Account(Uuid),
}

/// What `provider.test` said about a Google account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountCheck {
    Running,
    Good(String),
    Bad(String),
}

#[derive(Debug, Default)]
pub struct State {
    pub step: Option<SetupStep>,
    /// The highest step reached, as its number. Every step up to it can be
    /// gone back to from the rail.
    pub furthest: usize,
    pub client_id: String,
    pub client_secret: String,
    pub name: String,
    /// What importing Google's JSON file said: `Ok` when both values were
    /// read, `Err` with the reason otherwise.
    pub import: Option<Result<(), String>>,
    pub sign_in: SignIn,
    /// A refusal that named a step. Shown at the top of that step.
    pub sent_back: Option<GoogleSignInFailure>,
    /// The account, once a sign-in has completed.
    pub provider: Option<Uuid>,
    pub folder: Folder,
    /// The account being signed in to again, which skips steps 1 to 6.
    pub reusing: Option<Uuid>,
    pub return_to: ReturnTo,
    pub last_poll: Option<Instant>,
    pub account_check: Option<(Uuid, AccountCheck)>,
    /// Record addresses instead of opening them. Set by tests and by the
    /// screenshot renderer, neither of which may start a browser.
    pub dry_browser: bool,
    pub opened: Vec<String>,
}

impl State {
    pub fn step(&self) -> SetupStep {
        self.step.unwrap_or(SetupStep::Project)
    }

    /// A new setup, from the top.
    pub fn fresh(dry_browser: bool) -> State {
        State {
            step: Some(SetupStep::Project),
            furthest: 1,
            name: text::paste::NAME_DEFAULT.to_string(),
            dry_browser,
            ..State::default()
        }
    }

    /// Straight to the sign-in, for an account whose client is already stored.
    pub fn again(provider: Uuid, return_to: ReturnTo, dry_browser: bool) -> State {
        State {
            step: Some(SetupStep::SignIn),
            furthest: SetupStep::SignIn.number(),
            reusing: Some(provider),
            return_to,
            dry_browser,
            ..State::default()
        }
    }

    pub fn goto(&mut self, step: SetupStep) {
        self.step = Some(step);
        self.furthest = self.furthest.max(step.number());
    }

    pub fn waiting(&self) -> bool {
        matches!(self.sign_in, SignIn::Starting | SignIn::Waiting { .. })
            || matches!(self.folder, Folder::Asking(_))
            || matches!(self.account_check, Some((_, AccountCheck::Running)))
    }

    /// Can this step be opened from the rail?
    pub fn reachable(&self, step: SetupStep) -> bool {
        if self.reusing.is_some() {
            // Signing in again: the console steps were done long ago and are
            // still there to read, but the paste step would ask for values
            // that are already stored.
            return step != SetupStep::Paste
                && (step != SetupStep::Done || self.provider.is_some());
        }
        match step {
            SetupStep::Done => self.provider.is_some(),
            other => other.number() <= self.furthest,
        }
    }

    /// The paste step's verdict on the client ID, live.
    pub fn client_id_problem(&self) -> Option<&'static str> {
        if self.client_id.trim().is_empty() {
            return None;
        }
        google::check_client_id(&self.client_id).err().map(|p| p.message())
    }

    /// Is the paste step complete? `taken` is whether the name is in use.
    pub fn paste_complete(&self, taken: bool) -> bool {
        google::check_client_id(&self.client_id).is_ok()
            && google::check_client_secret(self.client_secret.trim()).is_ok()
            && !self.name.trim().is_empty()
            && !taken
    }

    /// Read both values out of the file Google's "Download JSON" gives.
    pub fn import_json(&mut self, json: &str) {
        match google::ImportedClient::parse(json) {
            Ok(imported) => {
                self.client_id = imported.client_id;
                self.client_secret =
                    imported.client_secret.expose_str().unwrap_or_default().to_string();
                self.import = Some(Ok(()));
            }
            Err(why) => self.import = Some(Err(why)),
        }
    }
}

/// `first **bold** rest`, wrapped, with the marked runs in a stronger weight.
fn rich(ui: &mut Ui, value: &str, colour: Color32, width: f32) {
    let t = theme::tokens(ui.ctx());
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width.min(ui.available_width().max(80.0));
    for (index, part) in value.split("**").enumerate() {
        if part.is_empty() {
            continue;
        }
        let strong = index % 2 == 1;
        job.append(
            part,
            0.0,
            egui::TextFormat {
                font_id: if strong { Type::BodyStrong.font() } else { Type::Body.font() },
                color: if strong { t.text_primary } else { colour },
                ..Default::default()
            },
        );
    }
    let galley = ui.fonts(|f| f.layout_job(job));
    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().galley(rect.min, galley, colour);
    }
}

/// A numbered instruction: the number in a small disc, the text beside it.
fn numbered(ui: &mut Ui, number: usize, body: &str) {
    let t = theme::tokens(ui.ctx());
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
        ui.painter().circle_filled(rect.center(), 11.0, t.bg_raised);
        let label = widgets::galley(ui, number.to_string(), Type::SmallStrong, t.text_secondary);
        ui.painter().galley(rect.center() - label.size() / 2.0, label, t.text_secondary);
        ui.add_space(space::M);
        ui.vertical(|ui| {
            ui.add_space(1.0);
            rich(ui, body, t.text_secondary, measure() - 40.0);
        });
    });
}

/// A point in a list of trade-offs: a tick for an advantage, a dash for a cost.
fn point(ui: &mut Ui, good: bool, body: &str, width: f32) {
    let t = theme::tokens(ui.ctx());
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
        if good {
            Icon::Check.paint(ui.painter(), rect, t.success.mark);
        } else {
            Icon::Info.paint(ui.painter(), rect, t.text_muted);
        }
        ui.add_space(space::S);
        widgets::paragraph_at(ui, body, Type::Small, t.text_secondary, width);
    });
}

fn note(ui: &mut Ui, note: &text::Note) {
    let kind = match note.kind {
        text::NoteKind::Info => BannerKind::Info,
        text::NoteKind::Warning => BannerKind::Warning,
    };
    ui.scope(|ui| {
        ui.set_max_width(measure());
        widgets::banner(ui, kind, note.title, Some(note.body), |_| {});
    });
}

/// A label and a value, with a line of explanation under the value.
fn fact(ui: &mut Ui, label: &str, value: &str, help: &str, mono: bool) {
    let t = theme::tokens(ui.ctx());
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(84.0, 20.0), Sense::hover());
        let g = widgets::galley(ui, label, Type::Small, t.text_muted);
        ui.painter().galley(rect.min + Vec2::new(0.0, 2.0), g, t.text_muted);
        ui.vertical(|ui| {
            let ty = if mono { Type::Mono } else { Type::BodyStrong };
            widgets::paragraph_at(ui, value, ty, t.text_primary, measure() - 120.0);
            if !help.is_empty() {
                widgets::paragraph_at(ui, help, Type::Small, t.text_muted, measure() - 120.0);
            }
        });
    });
}

impl App {
    // -- entering and leaving ------------------------------------------------

    /// Start the setup from the route chooser of a destination being created.
    pub(crate) fn begin_google_setup(&mut self) {
        let dry = self.screens.google_setup.dry_browser;
        self.screens.google_setup = State::fresh(dry);
        self.go(Route::GoogleSetup);
    }

    /// Sign in again to an account whose client is already stored.
    pub(crate) fn begin_google_sign_in_again(&mut self, provider: Uuid, return_to: ReturnTo) {
        let dry = self.screens.google_setup.dry_browser;
        self.screens.google_setup = State::again(provider, return_to, dry);
        self.go(Route::GoogleSetup);
    }

    /// Point the destination being edited at a Google account, and make sure
    /// this machine's folder exists in that account's Drive.
    pub(crate) fn use_google_account(&mut self, provider: Uuid) {
        if let Some(draft) = &mut self.screens.destination_editor.draft {
            draft.kind = DestinationKind::GoogleDrive {
                provider_id: provider,
                folder_id: String::new(),
                folder_path: String::new(),
            };
        }
        self.request_google_folder(provider);
    }

    pub(crate) fn request_google_folder(&mut self, provider: Uuid) {
        self.screens.google_setup.folder = Folder::Asking(provider);
        self.ask(
            Intent::GoogleFolder(provider),
            Request::GoogleEnsureFolder { provider: provider.to_string(), name: None },
        );
    }

    fn open_in_browser(&mut self, url: &str) {
        let state = &mut self.screens.google_setup;
        if state.dry_browser {
            state.opened.push(url.to_string());
            return;
        }
        if open::that_detached(url).is_err() {
            self.toasts.warning(text::frame::NOT_OPENED);
        }
    }

    fn leave_google_setup(&mut self) {
        let state = &mut self.screens.google_setup;
        // A sign-in still waiting is told to stop: its port should not stay
        // open behind a screen nobody is looking at.
        if let SignIn::Waiting { session, .. } = &state.sign_in {
            let session = session.clone();
            self.ask(Intent::GoogleSignIn, Request::GoogleSignInCancel { session });
        }
        let state = &mut self.screens.google_setup;
        state.sign_in = SignIn::Idle;
        state.client_secret.clear();
        match state.return_to {
            ReturnTo::NewDestination => self.go(Route::DestinationDraft),
            ReturnTo::Destination(id) => self.go(Route::DestinationEditor(id)),
            ReturnTo::Account(id) => self.go(Route::ProviderEditor(id)),
        }
    }

    /// The last step's button: hand the account and folder to the destination
    /// and go on to the rest of its form.
    fn finish_google_setup(&mut self) {
        let state = &self.screens.google_setup;
        let (Some(provider), Folder::Ready(folder)) = (state.provider, &state.folder) else {
            return;
        };
        let (folder_id, folder_path) = (folder.folder_id.clone(), folder.folder_path.clone());
        let name = self.data.provider_name(&provider);
        if state.return_to == ReturnTo::NewDestination {
            if let Some(draft) = &mut self.screens.destination_editor.draft {
                draft.kind =
                    DestinationKind::GoogleDrive { provider_id: provider, folder_id, folder_path };
                if draft.name.trim().is_empty() {
                    draft.name = name;
                }
            }
        }
        self.leave_google_setup();
    }

    // -- answers from the daemon ---------------------------------------------

    /// A `google.sign_in_*` answer: started, still waiting, or ended.
    pub(crate) fn google_sign_in_reply(&mut self, reply: &GoogleSignInReply) {
        let state = &mut self.screens.google_setup;
        let ours = match &state.sign_in {
            SignIn::Starting => true,
            SignIn::Waiting { session, .. } => session == &reply.session,
            _ => false,
        };
        if !ours {
            // An answer about a sign-in this window is no longer waiting on.
            return;
        }
        match reply.state {
            GoogleSignInState::Pending => {
                let Some(auth_url) = reply.auth_url.clone() else { return };
                let first = matches!(state.sign_in, SignIn::Starting);
                state.sign_in = SignIn::Waiting {
                    session: reply.session.clone(),
                    auth_url: auth_url.clone(),
                    gives_up_at: reply.gives_up_at,
                };
                if first {
                    // The daemon has the secret now; this window has no
                    // further use for it.
                    state.client_secret.clear();
                    state.last_poll = Some(Instant::now());
                    self.open_in_browser(&auth_url);
                }
            }
            GoogleSignInState::Completed => {
                let Some(provider) = reply.provider.as_deref().cloned() else { return };
                state.sign_in = SignIn::Idle;
                state.sent_back = None;
                state.provider = Some(provider.id);
                state.client_secret.clear();
                state.goto(SetupStep::Done);
                let email =
                    provider.google().and_then(|g| g.account_email).unwrap_or_default().to_string();
                let id = provider.id;
                match self.data.providers.iter_mut().find(|p| p.id == id) {
                    Some(slot) => *slot = provider,
                    None => self.data.providers.push(provider),
                }
                self.toasts.success(text::toast::signed_in(&email));
                self.ask(Intent::Providers, Request::ProviderList {});
                self.request_google_folder(id);
            }
            GoogleSignInState::Failed => {
                let failure = reply.error.clone().unwrap_or_else(|| GoogleSignInFailure {
                    code: "unknown".into(),
                    message: text::sign_in::SENT_BACK_TITLE.into(),
                    hint: None,
                    fix_step: None,
                    help_url: None,
                });
                match failure.fix_step {
                    // The refusal names a step that is not this one: go there
                    // and say why. A person signing in *again* has no paste
                    // step to be sent to, so that one stays here.
                    Some(step)
                        if step != SetupStep::SignIn
                            && !(step == SetupStep::Paste && state.reusing.is_some()) =>
                    {
                        state.sign_in = SignIn::Idle;
                        state.sent_back = Some(failure);
                        state.goto(step);
                    }
                    _ => state.sign_in = SignIn::Failed(failure),
                }
            }
            GoogleSignInState::Cancelled => state.sign_in = SignIn::Cancelled,
        }
    }

    /// A Google request the daemon refused outright.
    ///
    /// Called for every failure, whatever its code, so no spinner is left
    /// turning over a request that will never be answered. A refusal for want
    /// of a confirmation is not an error to show: the passphrase prompt is
    /// already opening, and the request is sent again once it is answered.
    pub(crate) fn google_request_failed(&mut self, intent: &Intent, payload: &ErrorPayload) {
        use superbackup_core::error::ErrorCode as E;
        let quiet = matches!(payload.code, E::NeedsConfirmation);
        let message = match payload.code {
            E::Locked => text::sign_in::LOCKED.to_string(),
            _ => match &payload.hint {
                Some(hint) => format!("{} {hint}", payload.message),
                None => payload.message.clone(),
            },
        };
        let state = &mut self.screens.google_setup;
        match intent {
            Intent::GoogleSignIn => {
                if matches!(state.sign_in, SignIn::Starting) {
                    state.sign_in = if quiet { SignIn::Idle } else { SignIn::Refused(message) };
                }
            }
            Intent::GoogleFolder(provider) => {
                state.folder =
                    if quiet { Folder::None } else { Folder::Failed(*provider, message) };
            }
            Intent::GoogleAccountTest(provider) => {
                state.account_check = Some((*provider, AccountCheck::Bad(message)));
            }
            _ => {}
        }
    }

    pub(crate) fn google_folder_reply(&mut self, reply: &GoogleFolderReply) {
        self.screens.google_setup.folder = Folder::Ready(reply.clone());
        // A destination that chose this account and is still waiting for its
        // folder gets it now.
        if let Some(draft) = &mut self.screens.destination_editor.draft {
            if let DestinationKind::GoogleDrive { provider_id, folder_id, folder_path } =
                &mut draft.kind
            {
                if *provider_id == reply.provider_id && folder_id.is_empty() {
                    *folder_id = reply.folder_id.clone();
                    *folder_path = reply.folder_path.clone();
                }
            }
        }
    }

    pub(crate) fn google_account_tested(&mut self, provider: Uuid, reply: &ProbeReply) {
        let detail = reply.detail.clone().unwrap_or_default();
        let name = self.data.provider_name(&provider);
        let outcome = if reply.reachable {
            self.toasts.success(text::toast::account_ok(&detail));
            AccountCheck::Good(detail)
        } else {
            self.toasts.warning(text::toast::account_failed(&name, &detail));
            AccountCheck::Bad(detail)
        };
        self.screens.google_setup.account_check = Some((provider, outcome));
        self.ask(Intent::Providers, Request::ProviderList {});
    }

    pub(crate) fn request_google_account_test(&mut self, provider: Uuid) {
        self.screens.google_setup.account_check = Some((provider, AccountCheck::Running));
        self.ask(
            Intent::GoogleAccountTest(provider),
            Request::ProviderTest { provider: provider.to_string() },
        );
    }

    /// Ask how a waiting sign-in is getting on, about once a second.
    fn poll_google_sign_in(&mut self, ui: &Ui) {
        let state = &mut self.screens.google_setup;
        let SignIn::Waiting { session, .. } = &state.sign_in else {
            return;
        };
        let due = state.last_poll.is_none_or(|at| at.elapsed() >= POLL_EVERY);
        if due {
            let session = session.clone();
            state.last_poll = Some(Instant::now());
            self.ask(Intent::GoogleSignIn, Request::GoogleSignInStatus { session });
        }
        ui.ctx().request_repaint_after(POLL_EVERY);
    }

    pub(crate) fn start_google_sign_in(&mut self) {
        let state = &mut self.screens.google_setup;
        state.sign_in = SignIn::Starting;
        state.sent_back = None;
        let request = match state.reusing {
            Some(provider) => Request::GoogleSignInStart {
                provider: Some(provider.to_string()),
                client_id: None,
                client_secret: None,
                name: None,
            },
            None => Request::GoogleSignInStart {
                provider: None,
                client_id: Some(state.client_id.trim().to_string()),
                client_secret: Some(SecretString::from_string(
                    state.client_secret.trim().to_string(),
                )),
                name: Some(state.name.trim().to_string()),
            },
        };
        self.ask(Intent::GoogleSignIn, request);
    }

    // -- the wizard ----------------------------------------------------------

    pub(crate) fn show_google_setup(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        if self.screens.google_setup.step.is_none() {
            // Reached without being started — a stale route after a restart.
            let dry = self.screens.google_setup.dry_browser;
            self.screens.google_setup = State::fresh(dry);
        }
        self.poll_google_sign_in(ui);

        let full = ui.available_rect_before_wrap();
        let compact = full.width() < COMPACT_BELOW;
        let rail = if compact { RAIL_WIDTH_COMPACT } else { RAIL_WIDTH };
        // Never less than nothing. With the terminal dock open in a very
        // short window the content is left no height at all — or, between two
        // panels that each insist on their minimum, less than none — and the
        // toolkit stops the program when it is asked to allocate a negative
        // size. Nothing useful can be drawn in that space; it only has to be
        // survived until the window is made taller.
        let height = full.height().max(0.0);
        ui.horizontal_top(|ui| {
            ui.set_min_height(height);
            // -- the rail --
            ui.allocate_ui_with_layout(
                Vec2::new(rail, height),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.set_width(rail);
                    self.google_rail(ui, compact);
                },
            );
            ui.add_space(if compact { space::M } else { space::XL });
            let (line, _) =
                ui.allocate_exact_size(Vec2::new(1.0, (height - 8.0).max(0.0)), Sense::hover());
            ui.painter().rect_filled(line, 0.0, t.border_subtle);
            ui.add_space(if compact { space::L } else { space::XXL });

            // -- the step --
            ui.vertical(|ui| {
                widgets::scroll_area(ui, "google-setup", |ui| {
                    ui.set_width(ui.available_width());
                    fit_measure(ui);
                    let step = self.screens.google_setup.step();
                    widgets::text(
                        ui,
                        text::frame::step_of(step.number()),
                        Type::Micro,
                        t.text_muted,
                    );
                    ui.add_space(space::XS);
                    self.google_sent_back(ui, step);
                    match step {
                        SetupStep::Paste => self.google_step_paste(ui),
                        SetupStep::SignIn => self.google_step_sign_in(ui),
                        SetupStep::Done => self.google_step_done(ui),
                        other => self.google_step_console(ui, other),
                    }
                    ui.add_space(space::H3);
                    self.google_footer(ui, step);
                    ui.add_space(space::H2);
                });
            });
        });
    }

    fn google_rail(&mut self, ui: &mut Ui, compact: bool) {
        let t = theme::tokens(ui.ctx());
        let width = if compact { RAIL_WIDTH_COMPACT } else { RAIL_WIDTH };
        if !compact {
            // The page title above already says this in a narrow window.
            widgets::text(ui, text::frame::TITLE, Type::H3, t.text_primary);
            ui.add_space(space::L);
        }

        let current = self.screens.google_setup.step();
        let mut go: Option<SetupStep> = None;
        for step in SetupStep::ALL {
            let done = if step == SetupStep::Done {
                current == SetupStep::Done
                    && matches!(self.screens.google_setup.folder, Folder::Ready(_))
            } else if self.screens.google_setup.reusing.is_some() {
                step.number() < current.number()
            } else {
                step.number() < self.screens.google_setup.furthest.max(current.number())
                    && step != current
            };
            let is_current = step == current;
            let reachable = self.screens.google_setup.reachable(step) && !is_current;
            let sense = if reachable { Sense::click() } else { Sense::hover() };
            let (row, response) = ui.allocate_exact_size(Vec2::new(width, 34.0), sense);
            if ui.is_rect_visible(row) {
                let painter = ui.painter();
                if is_current {
                    painter.rect_filled(row, radius::CONTROL, t.bg_selected);
                } else if reachable && response.hovered() {
                    painter.rect_filled(row, radius::CONTROL, t.bg_surface_hover);
                }
                let disc = Rect::from_center_size(
                    egui::pos2(row.left() + 20.0, row.center().y),
                    Vec2::splat(22.0),
                );
                if done {
                    painter.circle_filled(disc.center(), 11.0, t.success.tint_bg);
                    Icon::Check.paint(painter, disc.shrink(4.0), t.success.mark);
                } else {
                    let (fill, ink) = if is_current {
                        (t.accent_fill, t.text_oncolor)
                    } else {
                        (t.bg_raised, t.text_muted)
                    };
                    painter.circle_filled(disc.center(), 11.0, fill);
                    let g = widgets::galley(ui, step.number().to_string(), Type::SmallStrong, ink);
                    painter.galley(disc.center() - g.size() / 2.0, g, ink);
                }
                let (ty, ink) = if is_current {
                    (Type::BodyStrong, t.text_primary)
                } else if done || reachable {
                    (Type::Body, t.text_secondary)
                } else {
                    (Type::Body, t.text_muted)
                };
                if !compact {
                    let label = widgets::galley(ui, text::rail_label(step), ty, ink);
                    painter.galley(
                        egui::pos2(row.left() + 40.0, row.center().y - label.size().y / 2.0),
                        label,
                        ink,
                    );
                }
            }
            let response =
                if compact { response.on_hover_text(text::rail_label(step)) } else { response };
            let state_word = if is_current {
                "current step"
            } else if done {
                "done"
            } else {
                "not yet reached"
            };
            let announce =
                format!("Step {}: {}, {state_word}", step.number(), text::rail_label(step));
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, reachable, &announce)
            });
            if reachable && response.clicked() {
                go = Some(step);
            }
            if reachable && response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        if let Some(step) = go {
            self.screens.google_setup.step = Some(step);
        }

        ui.add_space(space::XL);
        if compact {
            // The two links as icons, named when pointed at and to a screen
            // reader. The note about doing this once has no room here and is
            // said again on the last step.
            if widgets::icon_button_compact(ui, Icon::ExternalLink, text::frame::GUIDE, true)
                .clicked()
            {
                self.open_in_browser(text::GUIDE_URL);
            }
            ui.add_space(space::S);
            if widgets::icon_button_compact(ui, Icon::X, text::frame::CANCEL, true).clicked() {
                self.leave_google_setup();
            }
            return;
        }
        widgets::paragraph_at(ui, text::frame::RAIL_NOTE, Type::Small, t.text_muted, RAIL_WIDTH);
        ui.add_space(space::L);
        if widgets::link(ui, text::frame::GUIDE).clicked() {
            self.open_in_browser(text::GUIDE_URL);
        }
        ui.add_space(space::M);
        if widgets::link(ui, text::frame::CANCEL).clicked() {
            self.leave_google_setup();
        }
    }

    /// The refusal that brought the person back to this step, if one did.
    fn google_sent_back(&mut self, ui: &mut Ui, step: SetupStep) {
        let Some(failure) = self.screens.google_setup.sent_back.clone() else {
            return;
        };
        if failure.fix_step != Some(step) {
            return;
        }
        let mut dismiss = false;
        let mut open: Option<String> = None;
        let body = match &failure.hint {
            Some(hint) => format!("{} {hint} {}", failure.message, text::sign_in::SENT_BACK_HINT),
            None => format!("{} {}", failure.message, text::sign_in::SENT_BACK_HINT),
        };
        ui.scope(|ui| {
            ui.set_max_width(measure());
            widgets::banner(
                ui,
                BannerKind::Danger,
                text::sign_in::SENT_BACK_TITLE,
                Some(&body),
                // One action only: a banner keeps room for one, and a second
                // was drawn on top of the text.
                |ui| {
                    if Button::ghost(text::sign_in::DISMISS).compact().show(ui).clicked() {
                        dismiss = true;
                    }
                },
            );
        });
        // Google sometimes names the exact page, for the exact project. That
        // is a better address than the general one the step offers below.
        if let Some(url) = &failure.help_url {
            ui.add_space(space::S);
            if widgets::link(ui, text::sign_in::OPEN_NAMED).clicked() {
                open = Some(url.clone());
            }
        }
        ui.add_space(space::L);
        if let Some(url) = open {
            self.open_in_browser(&url);
        }
        if dismiss {
            self.screens.google_setup.sent_back = None;
        }
    }

    /// A click-to-copy value: what to type into Google's page, without typing.
    fn google_chip(&mut self, ui: &mut Ui, field: &str, value: &str) {
        let t = theme::tokens(ui.ctx());
        ui.horizontal(|ui| {
            widgets::text(ui, field, Type::Small, t.text_muted);
            ui.add_space(space::M);
            let g = widgets::galley(ui, value, Type::Mono, t.text_primary);
            let size = Vec2::new(g.size().x + 12.0 + 8.0 + 14.0 + 12.0, 30.0);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            if ui.is_rect_visible(rect) {
                let fill = if response.hovered() { t.bg_surface_hover } else { t.bg_raised };
                ui.painter().rect(
                    rect,
                    radius::CONTROL,
                    fill,
                    Stroke::new(1.0_f32, t.border_control),
                    StrokeKind::Inside,
                );
                let at = egui::pos2(rect.left() + 12.0, rect.center().y - g.size().y / 2.0);
                let text_width = g.size().x;
                ui.painter().galley(at, g, t.text_primary);
                let icon = Rect::from_center_size(
                    egui::pos2(rect.left() + 12.0 + text_width + 8.0 + 7.0, rect.center().y),
                    Vec2::splat(14.0),
                );
                Icon::Copy.paint(ui.painter(), icon, t.text_muted);
                if response.has_focus() {
                    widgets::focus_ring(ui, rect, radius::CONTROL);
                }
            }
            let announce = format!("{field}: {value}. {}", text::frame::CLICK_TO_COPY);
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, &announce)
            });
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if response.on_hover_text(text::frame::CLICK_TO_COPY).clicked() {
                ui.ctx().copy_text(value.to_string());
                self.toasts.info(copy::toast::COPIED_CLIPBOARD);
            }
        });
    }

    /// The button that opens a page, with the page's address beside it.
    fn google_open_page(&mut self, ui: &mut Ui, url: &str) {
        let t = theme::tokens(ui.ctx());
        let mut open = false;
        let mut copied = false;
        if Button::primary(text::frame::OPEN_PAGE).icon(Icon::ExternalLink).show(ui).clicked() {
            open = true;
        }
        ui.add_space(space::S);
        // The address in full, on a line of its own: one a person can read
        // is one they can also type into a browser on another screen.
        ui.horizontal(|ui| {
            let shown = url.trim_start_matches("https://");
            widgets::elided(ui, shown, Type::MonoSmall, t.text_muted, measure() - 40.0, false);
            ui.add_space(space::S);
            if widgets::icon_button_compact(ui, Icon::Copy, text::frame::COPY_ADDRESS, true)
                .clicked()
            {
                copied = true;
            }
        });
        if open {
            self.open_in_browser(url);
        }
        if copied {
            ui.ctx().copy_text(url.to_string());
            self.toasts.info(copy::toast::COPIED_CLIPBOARD);
        }
    }

    fn google_step_console(&mut self, ui: &mut Ui, step: SetupStep) {
        let t = theme::tokens(ui.ctx());
        let Some(content) = text::console_step(step) else {
            return;
        };
        widgets::text(ui, content.title, Type::H1, t.text_primary);
        ui.add_space(space::S);
        widgets::paragraph_at(ui, content.why, Type::Body, t.text_secondary, measure());
        ui.add_space(space::XL);

        if let Some(warning) = &content.warning {
            note(ui, warning);
            ui.add_space(space::XL);
        }

        self.google_open_page(ui, content.url);
        ui.add_space(space::XL);

        let machine = self.data.machine_label().to_string();
        for (index, instruction) in content.instructions.iter().enumerate() {
            numbered(ui, index + 1, instruction);
            ui.add_space(space::M);
            // The value to type sits under the instruction that asks for it:
            // the one that says "below".
            if let Some((field, value)) = content.chip {
                if instruction.contains("below") {
                    let value = value.replace("{machine}", &machine);
                    ui.horizontal(|ui| {
                        ui.add_space(30.0);
                        self.google_chip(ui, field, &value);
                    });
                    ui.add_space(space::M);
                }
            }
        }

        ui.add_space(space::L);
        widgets::card_tinted(ui, Some(t.bg_raised), None, |ui| {
            ui.set_width((ui.available_width()).min(measure() - 34.0));
            widgets::text(ui, text::frame::DONE_BOX, Type::SmallStrong, t.text_secondary);
            ui.add_space(space::M);
            for (label, value) in content.done {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                    Icon::CheckCircle.paint(ui.painter(), rect, t.success.mark);
                    ui.add_space(space::S);
                    widgets::text(ui, *label, Type::Small, t.text_muted);
                    ui.add_space(space::M);
                    widgets::text(ui, *value, Type::BodyStrong, t.text_primary);
                });
                ui.add_space(space::XS);
            }
        });

        if let Some(extra) = &content.note {
            ui.add_space(space::XL);
            note(ui, extra);
        }
    }

    fn google_step_paste(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        widgets::text(ui, text::paste::TITLE, Type::H1, t.text_primary);
        ui.add_space(space::S);
        widgets::paragraph_at(ui, text::paste::WHY, Type::Body, t.text_secondary, measure());
        ui.add_space(space::XL);

        let problem = self.screens.google_setup.client_id_problem();
        let id_ok = google::check_client_id(&self.screens.google_setup.client_id).is_ok();
        let secret_problem = {
            let secret = self.screens.google_setup.client_secret.trim();
            if secret.is_empty() {
                None
            } else {
                google::check_client_secret(secret).err()
            }
        };
        let wanted = self.screens.google_setup.name.trim().to_string();
        let taken = !wanted.is_empty()
            && self.data.providers.iter().any(|p| p.name.trim().eq_ignore_ascii_case(&wanted));
        let taken_message = text::paste::name_taken(&wanted);
        let name_problem = if wanted.is_empty() {
            Some(text::paste::NAME_EMPTY)
        } else if taken {
            Some(taken_message.as_str())
        } else {
            None
        };

        let mut import = false;
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width().min(measure() - 34.0));
            let state = &mut self.screens.google_setup;
            let mut field = widgets::Field::new()
                .label(text::paste::CLIENT_ID)
                .placeholder(text::paste::CLIENT_ID_PLACEHOLDER)
                .mono()
                .error(problem);
            if id_ok {
                field = field.helper(text::paste::CLIENT_ID_OK);
            }
            field.show(ui, &mut state.client_id);

            ui.add_space(space::XL);
            widgets::Field::new()
                .label(text::paste::CLIENT_SECRET)
                .placeholder(text::paste::CLIENT_SECRET_PLACEHOLDER)
                .password()
                .mono()
                .helper(text::paste::CLIENT_SECRET_HELP)
                .error(secret_problem)
                .show(ui, &mut state.client_secret);

            ui.add_space(space::XL);
            widgets::Field::new()
                .label(text::paste::NAME)
                .helper(text::paste::NAME_HELP)
                .char_limit(64)
                .error(name_problem)
                .show(ui, &mut state.name);
        });

        ui.add_space(space::XL);
        ui.horizontal(|ui| {
            if Button::secondary(text::paste::IMPORT).compact().show(ui).clicked() {
                import = true;
            }
        });
        ui.add_space(space::S);
        widgets::paragraph_at(ui, text::paste::IMPORT_HELP, Type::Small, t.text_muted, measure());
        match &self.screens.google_setup.import {
            Some(Ok(())) => {
                ui.add_space(space::M);
                widgets::checklist_row(ui, StepState::Done, text::paste::IMPORTED, None);
            }
            Some(Err(why)) => {
                ui.add_space(space::M);
                ui.scope(|ui| {
                    ui.set_max_width(measure());
                    widgets::banner(ui, BannerKind::Warning, why, None, |_| {});
                });
            }
            None => {}
        }
        if import {
            if let Some(path) =
                rfd::FileDialog::new().add_filter("Google client file", &["json"]).pick_file()
            {
                // A client file is a few hundred bytes. Anything large is not
                // one, and is not worth reading to find that out.
                let read = std::fs::metadata(&path)
                    .ok()
                    .filter(|m| m.len() <= 64 * 1024)
                    .and_then(|_| std::fs::read_to_string(&path).ok());
                match read {
                    Some(json) => self.screens.google_setup.import_json(&json),
                    None => {
                        self.screens.google_setup.import =
                            Some(Err(text::paste::IMPORT_UNREADABLE.to_string()));
                    }
                }
            }
        }
    }

    fn google_step_sign_in(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        widgets::text(ui, text::sign_in::TITLE, Type::H1, t.text_primary);
        ui.add_space(space::S);
        widgets::paragraph_at(ui, text::sign_in::WHY, Type::Body, t.text_secondary, measure());
        ui.add_space(space::XL);

        let mut start = false;
        let mut cancel: Option<String> = None;
        let mut reopen: Option<String> = None;
        let mut copy_address: Option<String> = None;
        let mut jump: Option<SetupStep> = None;

        match self.screens.google_setup.sign_in.clone() {
            SignIn::Waiting { session, auth_url, .. } => {
                widgets::card(ui, |ui| {
                    ui.set_width(ui.available_width().min(measure() - 34.0));
                    ui.horizontal(|ui| {
                        widgets::spinner(ui, 18.0, t.info.mark);
                        ui.add_space(space::M);
                        widgets::text(ui, text::sign_in::WAITING, Type::BodyStrong, t.text_primary);
                    });
                    ui.add_space(space::XS);
                    widgets::text(ui, text::sign_in::WAITING_HELP, Type::Small, t.text_muted);
                    ui.add_space(space::L);
                    ui.horizontal(|ui| {
                        if Button::secondary(text::sign_in::CANCEL).compact().show(ui).clicked() {
                            cancel = Some(session.clone());
                        }
                        ui.add_space(space::L);
                        if widgets::link(ui, text::sign_in::OPEN_AGAIN).clicked() {
                            reopen = Some(auth_url.clone());
                        }
                        ui.add_space(space::L);
                        // For a machine whose browser is somewhere else, or a
                        // browser profile that is not the default one.
                        if widgets::link(ui, text::sign_in::COPY_ADDRESS).clicked() {
                            copy_address = Some(auth_url.clone());
                        }
                    });
                });
            }
            other => {
                let starting = matches!(other, SignIn::Starting);
                match &other {
                    SignIn::Failed(failure) => {
                        let body = match &failure.hint {
                            Some(hint) => format!("{} {hint}", failure.message),
                            None => failure.message.clone(),
                        };
                        ui.scope(|ui| {
                            ui.set_max_width(measure());
                            widgets::banner(
                                ui,
                                BannerKind::Danger,
                                text::sign_in::SENT_BACK_TITLE,
                                Some(&body),
                                |_| {},
                            );
                        });
                        ui.add_space(space::L);
                    }
                    SignIn::Refused(message) => {
                        ui.scope(|ui| {
                            ui.set_max_width(measure());
                            widgets::banner(ui, BannerKind::Warning, message, None, |_| {});
                        });
                        ui.add_space(space::L);
                    }
                    SignIn::Cancelled => {
                        widgets::text(ui, text::sign_in::CANCELLED, Type::Small, t.text_muted);
                        ui.add_space(space::L);
                    }
                    _ => {}
                }
                let label = if matches!(other, SignIn::Failed(_) | SignIn::Cancelled) {
                    text::sign_in::TRY_AGAIN
                } else {
                    text::sign_in::BUTTON
                };
                if Button::primary(label).icon(Icon::ExternalLink).busy(starting).show(ui).clicked()
                {
                    start = true;
                }
                ui.add_space(space::S);
                // Under the button, not beside it: beside it, the sentence
                // ran out of the window at the default size.
                let help =
                    if starting { text::sign_in::STARTING } else { text::sign_in::BUTTON_HELP };
                widgets::paragraph_at(ui, help, Type::Small, t.text_muted, measure());
            }
        }

        ui.add_space(space::H3);
        widgets::text(ui, text::sign_in::EXPECT_TITLE, Type::H3, t.text_primary);
        ui.add_space(space::L);
        for (index, (heading, body)) in text::sign_in::EXPECT.iter().enumerate() {
            let combined = format!("**{heading}** {body}");
            numbered(ui, index + 1, &combined);
            ui.add_space(space::M);
        }
        ui.horizontal(|ui| {
            ui.add_space(30.0);
            widgets::paragraph_at(
                ui,
                text::sign_in::EXPECT_END,
                Type::Small,
                t.text_muted,
                measure() - 40.0,
            );
        });

        ui.add_space(space::H3);
        widgets::card_tinted(ui, Some(t.bg_raised), None, |ui| {
            ui.set_width(ui.available_width().min(measure() - 34.0));
            widgets::text(ui, text::sign_in::REFUSED_TITLE, Type::SmallStrong, t.text_secondary);
            ui.add_space(space::S);
            widgets::paragraph_at(
                ui,
                text::sign_in::REFUSED_BODY,
                Type::Small,
                t.text_muted,
                measure() - 60.0,
            );
            ui.add_space(space::L);
            for known in BROWSER_ERRORS.iter() {
                ui.horizontal_top(|ui| {
                    let label = text::frame::go_to_step(known.fix_step.number());
                    let enabled = self.screens.google_setup.reachable(known.fix_step)
                        || known.fix_step == SetupStep::SignIn;
                    if Button::secondary(&label)
                        .compact()
                        .min_width(64.0)
                        .enabled(enabled && known.fix_step != SetupStep::SignIn)
                        .show(ui)
                        .clicked()
                    {
                        jump = Some(known.fix_step);
                    }
                    ui.add_space(space::M);
                    ui.vertical(|ui| {
                        widgets::paragraph_at(
                            ui,
                            known.phrase,
                            Type::MonoSmall,
                            t.text_primary,
                            measure() - 150.0,
                        );
                        widgets::paragraph_at(
                            ui,
                            known.meaning,
                            Type::Small,
                            t.text_muted,
                            measure() - 150.0,
                        );
                    });
                });
                ui.add_space(space::M);
            }
        });

        if start {
            self.start_google_sign_in();
        }
        if let Some(session) = cancel {
            self.screens.google_setup.sign_in = SignIn::Cancelled;
            self.ask(Intent::GoogleSignIn, Request::GoogleSignInCancel { session });
        }
        if let Some(url) = reopen {
            self.open_in_browser(&url);
        }
        if let Some(url) = copy_address {
            ui.ctx().copy_text(url);
            self.toasts.info(copy::toast::COPIED_CLIPBOARD);
        }
        if let Some(step) = jump {
            self.screens.google_setup.goto(step);
        }
    }

    fn google_step_done(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let Some(provider) =
            self.screens.google_setup.provider.and_then(|id| self.data.provider(&id).cloned())
        else {
            // Reached without a sign-in: there is nothing to report yet.
            self.screens.google_setup.step = Some(SetupStep::SignIn);
            return;
        };
        let account = provider.google();
        let email = account.and_then(|a| a.account_email).unwrap_or_default().to_string();
        let expires = account.and_then(|a| a.sign_in_expires_at);

        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::hover());
            Icon::CheckCircle.paint(ui.painter(), rect, t.success.mark);
            ui.add_space(space::M);
            widgets::text(ui, text::done::TITLE, Type::H1, t.text_primary);
        });
        ui.add_space(space::XL);

        let mut retry = false;
        let folder = self.screens.google_setup.folder.clone();
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width().min(measure() - 34.0));
            widgets::text(ui, text::done::WHAT, Type::SmallStrong, t.text_secondary);
            ui.add_space(space::L);
            fact(ui, text::done::ACCOUNT, &email, text::done::ACCOUNT_HELP, false);
            ui.add_space(space::L);
            match &folder {
                Folder::Ready(found) => {
                    let help = match (found.created, found.repository_present) {
                        (true, _) => text::done::FOLDER_CREATED,
                        (false, true) => text::done::FOLDER_HAS_REPOSITORY,
                        (false, false) => text::done::FOLDER_FOUND,
                    };
                    fact(
                        ui,
                        text::done::FOLDER,
                        &text::done::folder_trail(&found.folder_path),
                        help,
                        false,
                    );
                }
                Folder::Failed(_, why) => {
                    fact(ui, text::done::FOLDER, why, "", false);
                    ui.horizontal(|ui| {
                        ui.add_space(88.0);
                        if Button::secondary(text::done::FOLDER_RETRY).compact().show(ui).clicked()
                        {
                            retry = true;
                        }
                    });
                }
                _ => {
                    ui.horizontal(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::new(84.0, 20.0), Sense::hover());
                        let g = widgets::galley(ui, text::done::FOLDER, Type::Small, t.text_muted);
                        ui.painter().galley(rect.min + Vec2::new(0.0, 2.0), g, t.text_muted);
                        widgets::spinner(ui, 16.0, t.info.mark);
                        ui.add_space(space::S);
                        widgets::text(ui, text::done::FOLDER_WORKING, Type::Body, t.text_secondary);
                    });
                }
            }
            ui.add_space(space::L);
            fact(ui, text::done::ACCESS, text::done::ACCESS_VALUE, text::done::ACCESS_HELP, false);
            ui.add_space(space::L);
            fact(ui, text::done::SAVED_AS, &provider.name, text::done::SAVED_AS_HELP, false);
        });

        ui.add_space(space::XL);
        // Each of these is something that was observed, not assumed: the
        // sign-in could not have completed without the first two, and the
        // third is the folder call having answered.
        widgets::checklist_row(ui, StepState::Done, text::done::CHECK_CLIENT, None);
        widgets::checklist_row(ui, StepState::Done, text::done::CHECK_API, None);
        let folder_state = match &folder {
            Folder::Ready(_) => StepState::Done,
            Folder::Failed(..) => StepState::Failed,
            _ => StepState::Running,
        };
        widgets::checklist_row(ui, folder_state, text::done::CHECK_FOLDER, None);
        let mut to_publish = false;
        match expires {
            None => widgets::checklist_row(ui, StepState::Done, text::done::CHECK_NO_EXPIRY, None),
            Some(when) => {
                let when = format::absolute(when);
                widgets::checklist_row(
                    ui,
                    StepState::Failed,
                    &text::done::check_expiry(&when),
                    None,
                );
                ui.add_space(space::L);
                ui.scope(|ui| {
                    ui.set_max_width(measure());
                    widgets::banner(
                        ui,
                        BannerKind::Warning,
                        text::done::EXPIRY_TITLE,
                        Some(&text::done::expiry_body(&when)),
                        |ui| {
                            if Button::secondary(text::done::EXPIRY_BUTTON)
                                .compact()
                                .show(ui)
                                .clicked()
                            {
                                to_publish = true;
                            }
                        },
                    );
                });
            }
        }

        ui.add_space(space::XL);
        note(
            ui,
            &text::Note {
                kind: text::NoteKind::Info,
                title: text::done::UPSTREAM_TITLE,
                body: text::done::UPSTREAM_BODY,
            },
        );

        if retry {
            self.request_google_folder(provider.id);
        }
        if to_publish {
            self.screens.google_setup.goto(SetupStep::Publish);
        }
    }

    fn google_footer(&mut self, ui: &mut Ui, step: SetupStep) {
        let t = theme::tokens(ui.ctx());
        let wanted = self.screens.google_setup.name.trim().to_string();
        let taken = self.data.providers.iter().any(|p| p.name.trim().eq_ignore_ascii_case(&wanted));
        let reusing = self.screens.google_setup.reusing.is_some();

        let mut back = false;
        let mut next = false;
        let mut finish = false;
        ui.scope(|ui| {
            ui.set_max_width(measure());
            widgets::divider(ui);
            ui.add_space(space::L);
            ui.horizontal(|ui| {
                let can_go_back = step != SetupStep::Project
                    && !(reusing && step == SetupStep::SignIn)
                    && step != SetupStep::Done;
                if can_go_back && Button::ghost(text::frame::BACK).show(ui).clicked() {
                    back = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    match step {
                        SetupStep::Done => {
                            let ready =
                                matches!(self.screens.google_setup.folder, Folder::Ready(_));
                            let label = match self.screens.google_setup.return_to {
                                ReturnTo::NewDestination => text::done::NEXT,
                                ReturnTo::Destination(_) => text::done::BACK_TO_DESTINATION,
                                ReturnTo::Account(_) => text::done::BACK_TO_PROVIDERS,
                            };
                            if Button::primary(label).enabled(ready).show(ui).clicked() {
                                finish = true;
                            }
                        }
                        // The sign-in step has no Continue: the browser is
                        // the way forward, and the window moves on by itself.
                        SetupStep::SignIn => {}
                        SetupStep::Paste => {
                            let complete = self.screens.google_setup.paste_complete(taken);
                            if Button::primary(text::frame::CONTINUE)
                                .enabled(complete)
                                .show(ui)
                                .clicked()
                            {
                                next = true;
                            }
                        }
                        _ => {
                            if Button::primary(text::frame::CONTINUE).show(ui).clicked() {
                                next = true;
                            }
                        }
                    }
                    ui.add_space(space::L);
                    widgets::text(ui, text::time_left(step), Type::Small, t.text_muted);
                });
            });
        });

        let state = &mut self.screens.google_setup;
        if back {
            if let Some(previous) = SetupStep::ALL.get(step.number().saturating_sub(2)) {
                state.step = Some(*previous);
            }
        }
        if next {
            if let Some(following) = SetupStep::ALL.get(step.number()) {
                // A step the person was sent back to has been dealt with once
                // they continue past it.
                if state.sent_back.as_ref().is_some_and(|f| f.fix_step == Some(step)) {
                    state.sent_back = None;
                    // Straight back to the sign-in, where they were.
                    if state.furthest >= SetupStep::SignIn.number()
                        && state.paste_complete(false)
                        && step != SetupStep::Paste
                    {
                        state.goto(SetupStep::SignIn);
                        return;
                    }
                }
                state.goto(*following);
            }
        }
        if finish {
            self.finish_google_setup();
        }
    }

    // -- the route chooser ---------------------------------------------------

    /// Shown in the destination editor while a Google Drive destination has
    /// no account yet: which of the two routes to take.
    pub(crate) fn google_route_chooser(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        fit_measure(ui);
        widgets::form_group(ui, text::chooser::TITLE, None);
        widgets::paragraph_at(ui, text::chooser::LEAD, Type::Small, t.text_muted, measure());
        ui.add_space(space::L);

        let saved: Vec<StorageProvider> =
            self.data.providers.iter().filter(|p| p.kind.is_google()).cloned().collect();
        let mut use_saved: Option<Uuid> = None;
        let mut sign_in_saved: Option<Uuid> = None;
        let mut set_up = false;
        let mut use_folder: Option<String> = None;

        // A connection that already exists comes first: the whole point of
        // saving it was not to do the setup twice.
        for provider in &saved {
            let account = provider.google();
            let signed_in = account.is_some_and(|a| a.is_signed_in());
            widgets::card_tinted(ui, None, Some(t.accent_fill_border), |ui| {
                ui.set_width(ui.available_width().min(measure() - 34.0));
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                    Icon::Cloud.paint(ui.painter(), rect, t.text_secondary);
                    ui.add_space(space::M);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = space::XXS;
                        widgets::text(ui, &provider.name, Type::BodyStrong, t.text_primary);
                        let line = match account.and_then(|a| a.account_email) {
                            Some(email) if signed_in => {
                                format!("{email} \u{b7} {}", text::chooser::SAVED_BODY)
                            }
                            _ => text::chooser::SAVED_NOT_SIGNED_IN.to_string(),
                        };
                        widgets::paragraph_at(
                            ui,
                            line,
                            Type::Small,
                            t.text_muted,
                            measure() - 260.0,
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if signed_in {
                            let label = text::chooser::use_saved(&provider.name);
                            if Button::primary(&label).show(ui).clicked() {
                                use_saved = Some(provider.id);
                            }
                        } else if Button::primary(text::editor::SIGN_IN).show(ui).clicked() {
                            sign_in_saved = Some(provider.id);
                        }
                    });
                });
            });
            ui.add_space(space::M);
        }

        // -- route one: the API --
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width().min(measure() - 34.0));
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = space::XXS;
                    widgets::text(ui, text::chooser::API_TITLE, Type::H3, t.text_primary);
                    widgets::text(ui, text::chooser::API_SUBTITLE, Type::Small, t.text_muted);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (label, primary) = if saved.is_empty() {
                        (text::chooser::API_BUTTON, true)
                    } else {
                        (text::chooser::API_BUTTON_ANOTHER, false)
                    };
                    let button =
                        if primary { Button::primary(label) } else { Button::secondary(label) };
                    if button.show(ui).clicked() {
                        set_up = true;
                    }
                });
            });
            ui.add_space(space::L);
            for (good, body) in text::chooser::API_POINTS {
                point(ui, good, body, measure() - 80.0);
                ui.add_space(space::XS);
            }
        });
        ui.add_space(space::M);

        // -- route two: the Drive app's folder --
        let mounts = self
            .screens
            .destination_editor
            .gdrive
            .get_or_insert_with(superbackup_core::platform::gdrive::detect)
            .clone();
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width().min(measure() - 34.0));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = space::XXS;
                widgets::text(ui, text::chooser::APP_TITLE, Type::H3, t.text_primary);
                widgets::text(ui, text::chooser::APP_SUBTITLE, Type::Small, t.text_muted);
            });
            ui.add_space(space::L);
            point(ui, true, text::chooser::APP_POINT_NOTHING, measure() - 80.0);
            ui.add_space(space::XS);
            for (good, body) in text::chooser::APP_POINTS {
                point(ui, good, body, measure() - 80.0);
                ui.add_space(space::XS);
            }
            ui.add_space(space::M);
            if mounts.is_empty() {
                widgets::paragraph_at(
                    ui,
                    text::chooser::APP_MISSING,
                    Type::Small,
                    t.text_muted,
                    measure() - 60.0,
                );
            } else {
                widgets::text(ui, text::chooser::APP_FOUND, Type::Small, t.text_muted);
                ui.add_space(space::XS);
                for mount in &mounts {
                    let root = mount.suggested_repository_root().to_string_lossy().into_owned();
                    ui.horizontal(|ui| {
                        widgets::elided(ui, &root, Type::Mono, t.text_primary, 340.0, false);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if Button::secondary(text::chooser::APP_BUTTON)
                                .compact()
                                .show(ui)
                                .clicked()
                            {
                                use_folder = Some(root.clone());
                            }
                        });
                    });
                    for warning in &mount.warnings {
                        ui.add_space(space::S);
                        widgets::banner(ui, BannerKind::Warning, warning, None, |_| {});
                    }
                    ui.add_space(space::S);
                }
            }
        });

        ui.add_space(space::L);
        widgets::text(ui, text::chooser::WHY_TITLE, Type::SmallStrong, t.text_secondary);
        ui.add_space(space::XS);
        widgets::paragraph_at(ui, text::chooser::WHY_BODY, Type::Small, t.text_muted, measure());
        ui.add_space(space::M);
        if widgets::link(ui, text::frame::GUIDE).clicked() {
            self.open_in_browser(text::GUIDE_URL);
        }

        if let Some(provider) = use_saved {
            self.use_google_account(provider);
        }
        if let Some(provider) = sign_in_saved {
            self.begin_google_sign_in_again(provider, ReturnTo::NewDestination);
        }
        if set_up {
            self.begin_google_setup();
        }
        if let Some(path) = use_folder {
            // The Drive app's folder is an ordinary folder, so the destination
            // becomes an ordinary local repository inside it.
            self.screens.destination_editor.path_input = path.clone();
            if let Some(draft) = &mut self.screens.destination_editor.draft {
                draft.kind = DestinationKind::LocalRepository { path: path.into() };
            }
        }
    }

    /// The destination editor's panel for a Google Drive destination.
    pub(crate) fn destination_google(&mut self, ui: &mut Ui, creating: bool) {
        let t = theme::tokens(ui.ctx());
        fit_measure(ui);
        let Some((provider_id, folder_id, folder_path)) =
            self.screens.destination_editor.draft.as_ref().and_then(|d| match &d.kind {
                DestinationKind::GoogleDrive { provider_id, folder_id, folder_path } => {
                    Some((*provider_id, folder_id.clone(), folder_path.clone()))
                }
                _ => None,
            })
        else {
            return;
        };
        let destination_id = self.screens.destination_editor.draft.as_ref().map(|d| d.id);
        let return_to = match destination_id {
            Some(id) if !creating => ReturnTo::Destination(id),
            _ => ReturnTo::NewDestination,
        };

        if provider_id.is_nil() {
            self.google_route_chooser(ui);
            return;
        }
        let Some(provider) = self.data.provider(&provider_id).cloned() else {
            widgets::form_group(ui, text::editor::TITLE, None);
            let mut again = false;
            widgets::banner(
                ui,
                BannerKind::Danger,
                text::editor::ACCOUNT_GONE,
                Some(text::editor::ACCOUNT_GONE_BODY),
                |ui| {
                    if creating
                        && Button::secondary(text::editor::CHOOSE_AGAIN)
                            .compact()
                            .show(ui)
                            .clicked()
                    {
                        again = true;
                    }
                },
            );
            if again {
                self.reset_google_choice();
            }
            return;
        };
        let account = provider.google();
        let signed_in = account.is_some_and(|a| a.is_signed_in());

        widgets::form_group(ui, text::editor::TITLE, None);
        let mut sign_in = false;
        let mut change = false;
        let mut make_folder = false;
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width().min(measure() - 34.0));
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                Icon::Cloud.paint(ui.painter(), rect, t.text_secondary);
                ui.add_space(space::M);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = space::XXS;
                    widgets::text(ui, &provider.name, Type::BodyStrong, t.text_primary);
                    let line = match account.and_then(|a| a.account_email) {
                        Some(email) if signed_in => format!("{} {email}", text::editor::ACCOUNT),
                        _ => text::editor::NOT_SIGNED_IN.to_string(),
                    };
                    widgets::text(ui, line, Type::Small, t.text_muted);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label =
                        if signed_in { text::editor::SIGN_IN_AGAIN } else { text::editor::SIGN_IN };
                    if widgets::link(ui, label).clicked() {
                        sign_in = true;
                    }
                    if creating {
                        ui.add_space(space::L);
                        if widgets::link(ui, text::editor::CHANGE_ACCOUNT).clicked() {
                            change = true;
                        }
                    }
                });
            });

            ui.add_space(space::L);
            widgets::divider(ui);
            ui.add_space(space::L);
            widgets::text(ui, text::editor::FOLDER, Type::Small, t.text_muted);
            ui.add_space(space::XS);
            let asking = matches!(
                self.screens.google_setup.folder,
                Folder::Asking(id) if id == provider_id
            );
            if !folder_id.is_empty() {
                widgets::paragraph_at(
                    ui,
                    text::done::folder_trail(&folder_path),
                    Type::Mono,
                    t.text_primary,
                    measure() - 60.0,
                );
            } else if asking {
                ui.horizontal(|ui| {
                    widgets::spinner(ui, 16.0, t.info.mark);
                    ui.add_space(space::S);
                    widgets::text(ui, text::editor::FOLDER_PENDING, Type::Body, t.text_secondary);
                });
            } else {
                let why = match &self.screens.google_setup.folder {
                    Folder::Failed(id, why) if *id == provider_id => why.clone(),
                    _ => text::editor::FOLDER_MISSING.to_string(),
                };
                widgets::paragraph_at(ui, why, Type::Body, t.warning.tint_text, measure() - 60.0);
                ui.add_space(space::M);
                if Button::secondary(text::editor::FOLDER_MAKE)
                    .compact()
                    .enabled(signed_in)
                    .show(ui)
                    .clicked()
                {
                    make_folder = true;
                }
            }
            ui.add_space(space::S);
            widgets::paragraph_at(
                ui,
                text::editor::FOLDER_HELP,
                Type::Small,
                t.text_muted,
                measure() - 60.0,
            );
        });

        if let Some(when) = account.and_then(|a| a.sign_in_expires_at) {
            ui.add_space(space::L);
            let stamp = format::absolute(when);
            let body = if when <= Utc::now() {
                text::editor::expired(&stamp)
            } else {
                text::editor::expires_soon(&stamp)
            };
            ui.scope(|ui| {
                ui.set_max_width(measure());
                widgets::banner(ui, BannerKind::Warning, &body, None, |_| {});
            });
        }

        ui.add_space(space::L);
        widgets::paragraph_at(ui, text::editor::UPSTREAM, Type::Small, t.text_muted, measure());

        if sign_in {
            self.begin_google_sign_in_again(provider_id, return_to);
        }
        if change {
            self.reset_google_choice();
        }
        if make_folder {
            self.request_google_folder(provider_id);
        }
    }

    fn reset_google_choice(&mut self) {
        if let Some(draft) = &mut self.screens.destination_editor.draft {
            draft.kind = DestinationKind::GoogleDrive {
                provider_id: Uuid::nil(),
                folder_id: String::new(),
                folder_path: String::new(),
            };
        }
        self.screens.google_setup.folder = Folder::None;
    }

    // -- the account page ----------------------------------------------------

    /// What `Route::ProviderEditor` shows for a Google account.
    ///
    /// Not the S3 form with the fields swapped: nothing about a Google
    /// account is typed in. What can be done with one is sign in to it again
    /// and ask whether the sign-in still works.
    pub(crate) fn show_google_account(&mut self, ui: &mut Ui, provider: &StorageProvider) {
        let t = theme::tokens(ui.ctx());
        fit_measure(ui);
        let Some(account) = provider.google() else {
            return;
        };
        let used = self
            .data
            .destinations
            .iter()
            .filter(|d| d.kind.provider_id() == Some(&provider.id))
            .count();
        let mut sign_in = false;
        let mut check = false;
        let mut manage = false;

        widgets::scroll_area(ui, "google-account", |ui| {
            widgets::paragraph_at(
                ui,
                text::editor::ACCOUNT_PAGE_LEAD,
                Type::Small,
                t.text_muted,
                measure(),
            );
            ui.add_space(space::L);
            widgets::card(ui, |ui| {
                ui.set_width(ui.available_width().min(measure() - 34.0));
                widgets::kv(
                    ui,
                    text::editor::ACCOUNT,
                    account.account_email.unwrap_or(text::editor::NOT_SIGNED_IN),
                    false,
                );
                widgets::kv(ui, text::editor::CLIENT_ID, account.client_id, true);
                if let Some(at) = account.signed_in_at {
                    widgets::kv(ui, text::editor::SIGNED_IN_AT, &format::absolute(at), false);
                }
                if let Some(at) = account.sign_in_expires_at {
                    widgets::kv(ui, text::editor::EXPIRES, &format::absolute(at), false);
                }
                widgets::kv(ui, text::editor::USED_BY, &text::editor::used_by(used), false);
            });

            if let Some(when) = account.sign_in_expires_at {
                ui.add_space(space::L);
                let stamp = format::absolute(when);
                let body = if when <= Utc::now() {
                    text::editor::expired(&stamp)
                } else {
                    text::editor::expires_soon(&stamp)
                };
                ui.scope(|ui| {
                    ui.set_max_width(measure());
                    widgets::banner(ui, BannerKind::Warning, &body, None, |_| {});
                });
            }

            ui.add_space(space::XL);
            let checking = matches!(
                &self.screens.google_setup.account_check,
                Some((id, AccountCheck::Running)) if *id == provider.id
            );
            ui.horizontal(|ui| {
                let label = if account.is_signed_in() {
                    text::editor::SIGN_IN_AGAIN
                } else {
                    text::editor::SIGN_IN
                };
                if Button::primary(label).show(ui).clicked() {
                    sign_in = true;
                }
                ui.add_space(space::M);
                if Button::secondary(text::editor::CHECK)
                    .busy(checking)
                    .enabled(account.is_signed_in())
                    .show(ui)
                    .clicked()
                {
                    check = true;
                }
                ui.add_space(space::L);
                if widgets::link(ui, text::editor::REVOKE).clicked() {
                    manage = true;
                }
            });

            match &self.screens.google_setup.account_check {
                Some((id, AccountCheck::Good(detail))) if *id == provider.id => {
                    ui.add_space(space::L);
                    widgets::checklist_row(ui, StepState::Done, detail, None);
                }
                Some((id, AccountCheck::Bad(detail))) if *id == provider.id => {
                    ui.add_space(space::L);
                    ui.scope(|ui| {
                        ui.set_max_width(measure());
                        widgets::banner(ui, BannerKind::Danger, detail, None, |_| {});
                    });
                }
                Some((id, AccountCheck::Running)) if *id == provider.id => {
                    ui.add_space(space::L);
                    widgets::checklist_row(ui, StepState::Running, text::editor::CHECKING, None);
                }
                _ => {}
            }

            ui.add_space(space::XL);
            widgets::paragraph_at(ui, text::editor::UPSTREAM, Type::Small, t.text_muted, measure());
        });

        if sign_in {
            self.begin_google_sign_in_again(provider.id, ReturnTo::Account(provider.id));
        }
        if check {
            self.request_google_account_test(provider.id);
        }
        if manage {
            self.open_in_browser(LINKED_APPS_URL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENT_ID: &str =
        "482913057746-abcdefghijklmnopqrstuvwxyz012345.apps.googleusercontent.com";
    const CLIENT_SECRET: &str = "GOCSPX-ExampleOnlyNotReal_0123456789";

    #[test]
    fn a_new_setup_starts_at_step_one_and_only_what_was_reached_can_be_revisited() {
        let mut state = State::fresh(true);
        assert_eq!(state.step(), SetupStep::Project);
        assert!(state.reachable(SetupStep::Project));
        assert!(!state.reachable(SetupStep::Client), "a step not reached yet is not a link");
        state.goto(SetupStep::Client);
        assert!(state.reachable(SetupStep::DriveApi), "everything before it now is");
        assert!(!state.reachable(SetupStep::Done), "the last step needs a sign-in, not a click");
    }

    #[test]
    fn going_back_does_not_forget_how_far_the_person_got() {
        let mut state = State::fresh(true);
        state.goto(SetupStep::Paste);
        state.step = Some(SetupStep::DriveApi);
        assert!(state.reachable(SetupStep::Paste));
    }

    #[test]
    fn signing_in_again_skips_the_paste_step_entirely() {
        let state = State::again(Uuid::new_v4(), ReturnTo::NewDestination, true);
        assert_eq!(state.step(), SetupStep::SignIn);
        assert!(!state.reachable(SetupStep::Paste), "its values are already in the vault");
        assert!(state.reachable(SetupStep::Publish), "but the console steps can still be read");
    }

    #[test]
    fn a_pasted_secret_in_the_client_id_box_is_recognised_for_what_it_is() {
        let mut state = State::fresh(true);
        state.client_id = CLIENT_SECRET.into();
        let said = state.client_id_problem().expect("a problem");
        assert!(said.contains("secret"), "{said}");
        state.client_id = "not-a-client-id".into();
        assert!(state.client_id_problem().is_some());
        state.client_id = CLIENT_ID.into();
        assert!(state.client_id_problem().is_none());
        state.client_id.clear();
        assert!(state.client_id_problem().is_none(), "an empty box is not a mistake yet");
    }

    #[test]
    fn continue_waits_for_an_id_a_secret_and_a_free_name() {
        let mut state = State::fresh(true);
        assert!(!state.paste_complete(false));
        state.client_id = CLIENT_ID.into();
        assert!(!state.paste_complete(false));
        state.client_secret = CLIENT_SECRET.into();
        assert!(state.paste_complete(false));
        assert!(!state.paste_complete(true), "a name already in use blocks it");
        state.name = "   ".into();
        assert!(!state.paste_complete(false));
    }

    #[test]
    fn googles_json_file_fills_both_boxes_and_a_web_client_is_refused_with_the_reason() {
        let mut state = State::fresh(true);
        state.import_json(&format!(
            r#"{{"installed":{{"client_id":"{CLIENT_ID}","client_secret":"{CLIENT_SECRET}"}}}}"#
        ));
        assert_eq!(state.import, Some(Ok(())));
        assert_eq!(state.client_id, CLIENT_ID);
        assert_eq!(state.client_secret, CLIENT_SECRET);

        let mut web = State::fresh(true);
        web.import_json(&format!(
            r#"{{"web":{{"client_id":"{CLIENT_ID}","client_secret":"{CLIENT_SECRET}"}}}}"#
        ));
        let Some(Err(why)) = &web.import else { panic!("a web client must be refused") };
        assert!(why.contains("Desktop app"), "{why}");
        assert!(web.client_id.is_empty() && web.client_secret.is_empty());
    }
}
