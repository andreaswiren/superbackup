//! `P-2`, `P-3` and `P-4`'s impact display. A provider is credentials plus an
//! endpoint, defined once and reused; the editor's job is to make that reuse
//! visible before anything is changed.

use std::collections::HashMap;

use chrono::Utc;
use egui::{Align, Layout, Ui};
use uuid::Uuid;

use superbackup_core::ipc::protocol::{BucketsReply, ErrorPayload, Request, SecretString};
use superbackup_core::model::{ProviderKind, S3Credentials, S3Flavour, SecretRef, StorageProvider};

use crate::gui::app::App;
use crate::gui::copy;
use crate::gui::daemon::Intent;
use crate::gui::data::{Action, Gate};
use crate::gui::icons::Icon;
use crate::gui::modals::{self, Modal};
use crate::gui::nav::Route;
use crate::gui::theme::{self, radius, space, Type};
use crate::gui::validation::{self, Field};
use crate::gui::widgets::{self, Button, StepState};

/// What the last credential check established.
///
/// Four states rather than three, because "the credentials are right and this
/// key may not list buckets" is a real and common outcome that is neither a
/// success nor a failure. Folding it into `Failed` would tell the user their
/// key is wrong when it is not; folding it into `Ok` would hide why the bucket
/// list is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeState {
    Running,
    /// Signed in, and this is everything the account owns.
    Ok {
        buckets: Vec<String>,
    },
    /// Signed in; the endpoint would not list. The credentials are proven.
    Qualified {
        detail: String,
    },
    Failed(String),
}

#[derive(Default)]
pub struct State {
    pub draft: Option<StorageProvider>,
    pub original: Option<StorageProvider>,
    pub access_key: String,
    pub secret_key: String,
    pub session_token: String,
    pub use_session_token: bool,
    pub revealed: bool,
    pub replacing_secret: bool,
    /// The credentials typed on this screen, held until the daemon says what
    /// id the provider actually got.
    ///
    /// They cannot be written before then. `provider.create` mints a fresh id
    /// and re-derives the credential handles from it, so anything stored under
    /// the draft's id lands on handles nothing will ever look up — which is
    /// exactly what happened: the provider saved, the keys went into the vault
    /// under an id that had been thrown away, and the connection came out with
    /// no credentials at all.
    pending_credentials: Option<(String, String)>,
    pub show_buckets: bool,
    pub impact_open: bool,
    /// As in the destination editor: an untouched form shows no errors.
    pub show_errors: bool,
    probes: HashMap<Uuid, ProbeState>,
    known_refs: Vec<SecretRef>,
}

impl State {
    pub fn probe_started(&mut self, id: Uuid) {
        self.probes.insert(id, ProbeState::Running);
    }
    /// Record the outcome of a `provider.list_buckets`.
    pub fn probe(&mut self, id: Uuid, reply: &BucketsReply) {
        let state = match (reply.listed, reply.credentials_ok) {
            (true, _) => {
                ProbeState::Ok { buckets: reply.buckets.iter().map(|b| b.name.clone()).collect() }
            }
            (false, true) => ProbeState::Qualified {
                detail: reply.detail.clone().unwrap_or_else(|| copy::prov::ERR_NO_LIST.to_string()),
            },
            (false, false) => ProbeState::Failed(
                reply.detail.clone().unwrap_or_else(|| copy::dest::STATUS_UNREACHABLE.to_string()),
            ),
        };
        // A successful listing shows its buckets rather than hiding them
        // behind a disclosure the user has to find: the names *are* the
        // result. The link becomes "Hide buckets" from here.
        self.show_buckets = matches!(state, ProbeState::Ok { .. });
        self.probes.insert(id, state);
    }

    pub fn probe_failed(&mut self, id: Uuid, payload: ErrorPayload) {
        self.probes.insert(id, ProbeState::Failed(payload.message));
    }
    /// The outcome for `id`, for anything that needs to reason about it
    /// without laying out a frame.
    ///
    /// Only `crates/app/tests/gui_app.rs` calls it — the screens read the map
    /// directly — which from the binary's side looks unused. The allow is on
    /// this item rather than the file so a genuinely dead screen method still
    /// gets caught.
    #[allow(dead_code)]
    pub fn probe_state(&self, id: Uuid) -> Option<ProbeState> {
        self.probes.get(&id).cloned()
    }
    pub fn probing(&self, id: Uuid) -> bool {
        matches!(self.probes.get(&id), Some(ProbeState::Running))
    }
    pub fn busy(&self) -> bool {
        self.probes.values().any(|p| *p == ProbeState::Running)
    }
    pub fn secret_refs(&mut self, refs: Vec<SecretRef>) {
        self.known_refs = refs;
    }
    fn has_stored_secret(&self, provider: &StorageProvider) -> bool {
        provider.secret_refs().iter().any(|r| self.known_refs.contains(r))
    }

    fn load(&mut self, provider: Option<&StorageProvider>) {
        let same = match (&self.original, provider) {
            (Some(o), Some(p)) => o.id == p.id,
            (None, None) => self.draft.is_some(),
            _ => false,
        };
        if same {
            return;
        }
        match provider {
            Some(p) => {
                self.draft = Some(p.clone());
                self.original = Some(p.clone());
                self.replacing_secret = false;
                self.show_errors = true;
            }
            None => self.fresh(S3Flavour::Storj),
        }
        self.clear_session();
    }

    /// Start a new provider of a known flavour: what a preset on the
    /// New-destination page leads to. The same form as `New provider`, with
    /// the flavour's endpoint and region already in it.
    pub fn begin(&mut self, flavour: S3Flavour) {
        self.fresh(flavour);
        self.clear_session();
    }

    fn fresh(&mut self, flavour: S3Flavour) {
        let id = Uuid::new_v4();
        self.draft = Some(StorageProvider {
            id,
            name: String::new(),
            kind: ProviderKind::S3 {
                endpoint: flavour.default_endpoint().unwrap_or("").to_string(),
                region: flavour.default_region().unwrap_or("").to_string(),
                credentials: S3Credentials::for_provider(&id),
                tls: true,
                path_style: flavour.wants_path_style(),
                flavour,
                admin_url: flavour.default_admin_url().map(str::to_string),
            },
            notes: String::new(),
            created_at: Utc::now(),
            last_verified_at: None,
        });
        self.original = None;
        self.replacing_secret = true;
        self.show_errors = false;
    }

    fn clear_session(&mut self) {
        self.access_key.clear();
        self.secret_key.clear();
        // Never carry one provider's keys into the next one's save.
        self.pending_credentials = None;
        self.session_token.clear();
        self.use_session_token = false;
        self.show_buckets = false;
    }
}

impl App {
    pub(crate) fn show_provider_editor(&mut self, ui: &mut Ui, id: Option<Uuid>) {
        let t = theme::tokens(ui.ctx());
        let existing = id.and_then(|id| self.data.provider(&id).cloned());
        if id.is_some() && existing.is_none() {
            widgets::banner(
                ui,
                widgets::BannerKind::Warning,
                "That storage provider no longer exists.",
                None,
                |_| {},
            );
            return;
        }
        // A Google account is not a form: nothing about it is typed in. It
        // has a page of its own, and the S3 editor below never sees one.
        if let Some(account) = existing.as_ref().filter(|p| p.kind.is_google()) {
            self.show_google_account(ui, account);
            return;
        }
        self.screens.provider_editor.load(existing.as_ref());

        // Arrived here from a half-finished destination. Say so, and offer the
        // way back — otherwise the only clue that the destination is still
        // waiting is that it reappears after saving.
        if self.screens.destination_editor.awaiting_new_provider && id.is_none() {
            let mut cancel = false;
            widgets::banner(
                ui,
                widgets::BannerKind::Info,
                copy::prov::FOR_DESTINATION,
                Some(copy::prov::FOR_DESTINATION_BODY),
                |ui| {
                    if Button::secondary(copy::prov::FOR_DESTINATION_BACK)
                        .compact()
                        .show(ui)
                        .clicked()
                    {
                        cancel = true;
                    }
                },
            );
            ui.add_space(space::L);
            if cancel {
                self.screens.destination_editor.awaiting_new_provider = false;
                let draft_id = self.screens.destination_editor.draft.as_ref().map(|d| d.id);
                match draft_id {
                    Some(did) if self.data.destination(&did).is_some() => {
                        self.go(Route::DestinationEditor(did))
                    }
                    Some(_) => self.go(Route::DestinationDraft),
                    None => self.go(Route::Destinations),
                }
                return;
            }
        }

        let report = self.provider_report();
        // Two reports, and the difference is the whole point.
        //
        // `show_errors` exists so a form nobody has touched is not already red.
        // It was implemented by emptying the report — and the Save button's
        // `enabled(report.ok())` and the `if !report.ok() { return }` guard
        // both read that same emptied report. So Save was live on a draft its
        // own validator rejected, and the first thing that actually said no
        // was the daemon, as a wall of validator text.
        //
        // `report` stays whole and decides whether Save works. `shown` is what
        // the fields render, and is empty until the user has tried.
        let shown = if self.screens.provider_editor.show_errors {
            report.clone()
        } else {
            validation::Report::default()
        };
        let mut save = false;
        let mut test = false;
        let mut rotate = false;
        let mut open_admin: Option<String> = None;

        widgets::scroll_area(ui, "provider-editor", |ui| {
            // The impact strip: used by N destinations across M jobs.
            if let Some(provider) = &existing {
                let (inheriting, overriding) = self.data.destinations_using(&provider.id);
                let jobs = self.data.jobs_via_provider(&provider.id);
                egui::Frame::new()
                    .fill(t.bg_raised)
                    .corner_radius(radius::CONTROL)
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            widgets::text(
                                ui,
                                copy::prov_impact(inheriting.len(), jobs.len()),
                                Type::Small,
                                t.text_secondary,
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if widgets::link(ui, copy::prov::IMPACT_SHOW).clicked() {
                                    self.screens.provider_editor.impact_open =
                                        !self.screens.provider_editor.impact_open;
                                }
                            });
                        });
                    });
                if self.screens.provider_editor.impact_open {
                    ui.add_space(space::M);
                    for destination in &inheriting {
                        widgets::kv(
                            ui,
                            &destination.name,
                            &crate::gui::screens::job_editor::destination_location(
                                &self.data,
                                destination,
                            ),
                            true,
                        );
                    }
                    if !overriding.is_empty() {
                        ui.add_space(space::L);
                        widgets::text(
                            ui,
                            copy::prov::IMPACT_UNAFFECTED,
                            Type::BodyStrong,
                            t.text_primary,
                        );
                        for destination in &overriding {
                            widgets::kv(ui, &destination.name, destination.kind.label(), false);
                        }
                    }
                }
                ui.add_space(space::XL);
            }

            widgets::card(ui, |ui| {
                ui.set_width(ui.available_width());
                if let Some(draft) = &mut self.screens.provider_editor.draft {
                    widgets::Field::new()
                        .label(copy::prov::NAME)
                        .placeholder(copy::prov::NAME_PLACEHOLDER)
                        .char_limit(64)
                        .error(report.for_field(Field::Name))
                        .show(ui, &mut draft.name);
                    ui.add_space(space::XL);
                    widgets::Field::new()
                        .label(copy::prov::NOTES)
                        .helper(copy::prov::NOTES_BODY)
                        .rows(3)
                        .show(ui, &mut draft.notes);
                }
            });

            open_admin = self.provider_connection(ui, &shown);
            self.provider_credentials(ui, &shown, existing.as_ref());
            self.provider_test_panel(ui, existing.as_ref());

            ui.add_space(space::H2);
            ui.horizontal(|ui| {
                let mut button = Button::primary(copy::prov::SAVE).enabled(report.ok());
                if let Some(summary) = report.summary() {
                    button = button.disabled_because(Box::leak(summary.into_boxed_str()));
                }
                if button.show(ui).clicked() {
                    save = true;
                }
                let gate = self.data.gate(Action::TestProvider);
                let running =
                    existing.as_ref().is_some_and(|p| self.screens.provider_editor.probing(p.id));
                let mut test_button = Button::secondary(copy::action::TEST_CONNECTION)
                    .icon(Icon::PlugZap)
                    .busy(running);
                if let Some(reason) = gate.reason() {
                    test_button = test_button.disabled_because(reason);
                } else if existing.is_none() {
                    test_button =
                        test_button.disabled_because("Save the provider before testing it.");
                }
                if test_button.show(ui).clicked() {
                    test = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if existing.is_some()
                        && Button::secondary("Rotate keys…").icon(Icon::KeyRound).show(ui).clicked()
                    {
                        rotate = true;
                    }
                });
            });
            ui.add_space(space::H2);
        });

        if save {
            self.screens.provider_editor.show_errors = true;
            if report.ok() {
                self.save_provider(existing.is_some());
            }
        }
        if let Some(url) = open_admin {
            // A documentation link, opened in the user's own browser. Nothing
            // in this application ever connects to it itself.
            if let Err(e) = open::that_detached(&url) {
                self.toasts.warning(format!("That address could not be opened ({e})."));
            }
        }
        if test {
            if let Some(id) = existing.map(|p| p.id) {
                self.request_test_provider(id);
            }
        }
        if rotate {
            if let Some(id) = id {
                if self.data.gate(Action::RotateKeys).allowed() {
                    self.open_modal(Modal::Rotate(modals::RotateState::new(id)));
                } else {
                    self.pending = Some(crate::gui::app::Pending::RotateKeys(id));
                    self.open_modal(Modal::Unlock(modals::UnlockState::blocking()));
                }
            }
        }
    }

    fn provider_report(&self) -> validation::Report {
        match &self.screens.provider_editor.draft {
            Some(draft) => {
                let others: Vec<StorageProvider> =
                    self.data.providers.iter().filter(|p| p.id != draft.id).cloned().collect();
                let needs_credentials = self.screens.provider_editor.replacing_secret;
                validation::validate_provider(
                    draft,
                    &others,
                    &self.screens.provider_editor.access_key,
                    &self.screens.provider_editor.secret_key,
                    needs_credentials,
                )
            }
            None => validation::Report::default(),
        }
    }

    /// The connection panel. Returns an administration URL the user asked to
    /// open, so the browser is launched after the borrow on the draft ends
    /// rather than in the middle of it.
    fn provider_connection(&mut self, ui: &mut Ui, report: &validation::Report) -> Option<String> {
        let t = theme::tokens(ui.ctx());
        widgets::form_group(ui, "Connection", None);
        let mut filled_message: Option<String> = None;
        let mut open_admin_url: Option<String> = None;

        let Some(draft) = &mut self.screens.provider_editor.draft else {
            return None;
        };
        let ProviderKind::S3 { endpoint, region, tls, path_style, flavour, admin_url, .. } =
            &mut draft.kind
        else {
            return None;
        };

        let flavours: Vec<String> =
            S3Flavour::all().iter().map(|f| f.title().to_string()).collect();
        let mut index = S3Flavour::all().iter().position(|f| f == flavour).unwrap_or(0);
        widgets::text(ui, copy::prov::TYPE, Type::H3, t.text_primary);
        ui.add_space(space::S);
        if widgets::combo(ui, "provider-flavour", &mut index, &flavours, 400.0, true) {
            if let Some(chosen) = S3Flavour::all().get(index) {
                let previous = *flavour;
                *flavour = *chosen;
                // Defaults are applied only when the field is empty or still
                // holds the previous flavour's default.
                let endpoint_is_default = endpoint.trim().is_empty()
                    || Some(endpoint.as_str()) == previous.default_endpoint();
                if endpoint_is_default {
                    if let Some(default) = chosen.default_endpoint() {
                        *endpoint = default.to_string();
                    }
                }
                let region_is_default =
                    region.trim().is_empty() || Some(region.as_str()) == previous.default_region();
                if region_is_default {
                    *region = chosen.default_region().unwrap_or("").to_string();
                }
                *path_style = chosen.wants_path_style();
                // Same rule as the endpoint and region: fill it in when the
                // field is empty or still holds the previous flavour's
                // suggestion, and never overwrite something the user typed.
                let admin_is_default = admin_url.as_deref().map(str::trim).unwrap_or("").is_empty()
                    || admin_url.as_deref() == previous.default_admin_url();
                if admin_is_default {
                    *admin_url = chosen.default_admin_url().map(str::to_string);
                }
                filled_message = Some(copy::prov_type_filled(chosen.title()));
            }
        }
        if let Some(message) = &filled_message {
            ui.add_space(space::S);
            widgets::text(ui, message, Type::Small, t.text_muted);
        }

        ui.add_space(space::XL);
        widgets::Field::new()
            .label(copy::prov::ENDPOINT)
            .mono()
            .error(report.for_field(Field::Endpoint))
            .show(ui, endpoint);
        ui.add_space(space::S);
        match validation::parse_endpoint(endpoint) {
            Ok(parsed) => {
                widgets::text(
                    ui,
                    copy::prov_endpoint_parsed(
                        &parsed.scheme,
                        &parsed.host,
                        if *tls { "on" } else { "off" },
                        parsed.port,
                    ),
                    Type::Small,
                    t.text_muted,
                );
            }
            Err(message) => {
                widgets::text(ui, message, Type::Small, t.danger.tint_text);
            }
        }

        ui.add_space(space::XL);
        let region_required = *flavour == S3Flavour::AwsS3;
        widgets::Field::new()
            .label(copy::prov::REGION)
            .width(200.0)
            .helper(if region_required {
                copy::prov::REGION_REQUIRED
            } else {
                copy::prov::REGION_OPTIONAL
            })
            .error(report.for_field(Field::Region))
            .show(ui, region);

        ui.add_space(space::XL);
        let mut tls_on = *tls;
        if widgets::toggle(ui, &mut tls_on, copy::prov::TLS, None, true).clicked() {
            *tls = tls_on;
        }
        if !*tls {
            ui.add_space(space::S);
            widgets::paragraph_at(
                ui,
                copy::prov::TLS_OFF_WARNING,
                Type::Small,
                t.warning.tint_text,
                560.0,
            );
        }

        ui.add_space(space::L);
        let mut path_style_on = *path_style;
        let helper = copy::prov::PATH_STYLE_BODY;
        if widgets::toggle(ui, &mut path_style_on, copy::prov::PATH_STYLE, Some(helper), true)
            .clicked()
        {
            *path_style = path_style_on;
        }
        // kopia still ignores this; superbackup's own bucket listing honours
        // it. Saying both is the only honest version, and saying neither is
        // how a control comes to imply an effect it does not have.
        ui.horizontal(|ui| {
            ui.add_space(44.0);
            widgets::paragraph_at(
                ui,
                "Used when superbackup lists buckets itself. kopia's S3 backend picks the addressing style on its own, so backups are unaffected either way.",
                Type::Small,
                t.text_muted,
                520.0,
            );
        });

        ui.add_space(space::XL);
        let mut admin = admin_url.clone().unwrap_or_default();
        let response = widgets::Field::new()
            .label(copy::prov::ADMIN_URL)
            .helper(copy::prov::ADMIN_URL_BODY)
            .placeholder(copy::prov::ADMIN_URL_PLACEHOLDER)
            .width(420.0)
            .mono()
            .error(report.for_field(Field::AdminUrl))
            .show(ui, &mut admin);
        if response.changed() {
            // Stored as `None` rather than `Some("")` so a cleared field is
            // genuinely absent from `config.json` rather than present and
            // empty.
            *admin_url = (!admin.trim().is_empty()).then(|| admin.trim().to_string());
        }
        let openable = admin_url
            .as_deref()
            .filter(|u| superbackup_core::model::validate_admin_url(u).is_ok())
            .filter(|u| !u.trim().is_empty())
            .map(str::to_string);
        if let Some(url) = openable {
            ui.add_space(space::S);
            if widgets::link(ui, copy::prov::ADMIN_URL_OPEN).clicked() {
                open_admin_url = Some(url);
            }
        }
        open_admin_url
    }

    fn provider_credentials(
        &mut self,
        ui: &mut Ui,
        report: &validation::Report,
        existing: Option<&StorageProvider>,
    ) {
        let t = theme::tokens(ui.ctx());
        widgets::form_group(ui, copy::prov::CREDS_TITLE, None);

        if self.data.gate(Action::TestProvider) == Gate::NeedsUnlock {
            if widgets::inline_unlock(ui) {
                self.open_modal(Modal::Unlock(modals::UnlockState::voluntary()));
            }
            return;
        }

        let stored =
            existing.map(|p| self.screens.provider_editor.has_stored_secret(p)).unwrap_or(false);
        if stored && !self.screens.provider_editor.replacing_secret {
            widgets::kv(ui, copy::prov::SECRET_KEY, "••••••••••••", true);
            ui.add_space(space::S);
            ui.horizontal(|ui| {
                widgets::text(ui, copy::prov::CREDS_STORED, Type::Small, t.text_muted);
                ui.add_space(space::M);
                if Button::ghost(copy::prov::CREDS_REPLACE).compact().show(ui).clicked() {
                    self.screens.provider_editor.replacing_secret = true;
                }
            });
            return;
        }

        // An access key id is an identifier, not a secret: masking it makes
        // verification harder for no benefit.
        widgets::Field::new()
            .label(copy::prov::ACCESS_KEY)
            .error(report.for_field(Field::Credentials))
            .show(ui, &mut self.screens.provider_editor.access_key);
        ui.add_space(space::XL);
        let mut revealed = self.screens.provider_editor.revealed;
        widgets::passphrase_field(
            ui,
            &mut self.screens.provider_editor.secret_key,
            copy::prov::SECRET_KEY,
            &mut revealed,
            None,
            400.0,
        );
        self.screens.provider_editor.revealed = revealed;

        ui.add_space(space::L);
        let mut use_token = self.screens.provider_editor.use_session_token;
        if widgets::checkbox(
            ui,
            &mut use_token,
            copy::prov::USE_SESSION_TOKEN,
            Some(copy::prov::SESSION_BODY),
            true,
        )
        .clicked()
        {
            self.screens.provider_editor.use_session_token = use_token;
        }
        if use_token {
            ui.add_space(space::M);
            widgets::Field::new()
                .label(copy::prov::SESSION_TOKEN)
                .rows(3)
                .mono()
                .show(ui, &mut self.screens.provider_editor.session_token);
        }

        ui.add_space(space::L);
        widgets::paragraph_at(ui, copy::prov::CREDS_FOOTNOTE, Type::Small, t.text_muted, 560.0);
    }

    fn provider_test_panel(&mut self, ui: &mut Ui, existing: Option<&StorageProvider>) {
        let t = theme::tokens(ui.ctx());
        let Some(provider) = existing else {
            return;
        };
        let Some(state) = self.screens.provider_editor.probes.get(&provider.id).cloned() else {
            return;
        };
        ui.add_space(space::XL);
        let steps = [
            copy::prov::TEST_RESOLVING,
            copy::prov::TEST_TLS,
            copy::prov::TEST_SIGNING,
            copy::prov::TEST_LISTING,
        ];
        match state {
            // The four steps are what the request actually does, in order, so
            // a check that hangs shows where it hung rather than spinning
            // anonymously.
            ProbeState::Running => {
                widgets::text(ui, copy::prov::TEST_RUNNING, Type::BodyStrong, t.text_primary);
                ui.add_space(space::S);
                for step in steps {
                    widgets::checklist_row(ui, StepState::Running, step, None);
                }
            }
            // The case that must not be reported as a failure: the endpoint
            // verified the signature and then declined to list. The key pair
            // is proven correct, so this is a warning about a missing
            // permission, not an error about a bad credential.
            ProbeState::Qualified { detail } => {
                widgets::banner(
                    ui,
                    widgets::BannerKind::Warning,
                    &detail,
                    Some(copy::prov::TEST_DENIED_HINT),
                    |_| {},
                );
            }
            ProbeState::Ok { buckets } => {
                widgets::banner(
                    ui,
                    widgets::BannerKind::Success,
                    &copy::prov_test_ok(buckets.len()),
                    None,
                    |_| {},
                );
                if !buckets.is_empty() {
                    ui.add_space(space::M);
                    let showing = self.screens.provider_editor.show_buckets;
                    let label = if showing {
                        copy::prov::TEST_HIDE_BUCKETS
                    } else {
                        copy::prov::TEST_SHOW_BUCKETS
                    };
                    if widgets::link(ui, label).clicked() {
                        self.screens.provider_editor.show_buckets = !showing;
                    }
                    if self.screens.provider_editor.show_buckets {
                        widgets::code_block(ui, &buckets.join("\n"), 200.0, None);
                    }
                }
            }
            ProbeState::Failed(message) => {
                let mut copy_details = false;
                widgets::banner(
                    ui,
                    widgets::BannerKind::Danger,
                    &message,
                    Some(copy::prov::ERR_DIAG_NOTE),
                    |ui| {
                        if Button::secondary(copy::prov::ERR_COPY_DIAG).compact().show(ui).clicked()
                        {
                            copy_details = true;
                        }
                    },
                );
                if copy_details {
                    let ProviderKind::S3 { endpoint, region, tls, path_style, flavour, .. } =
                        &provider.kind
                    else {
                        return;
                    };
                    let block = format!(
                        "provider: {}\nflavour: {}\nendpoint: {endpoint}\nregion: {region}\ntls: {tls}\npath_style: {path_style}\nresult: {message}",
                        provider.name,
                        flavour.title()
                    );
                    ui.ctx().copy_text(block);
                    self.toasts.info(copy::toast::COPIED_CLIPBOARD);
                }
            }
        }
    }

    /// Write the credentials the editor was holding, against the provider the
    /// daemon actually stored.
    ///
    /// Called from the `provider.create` / `provider.update` reply, which is
    /// the first moment the real id — and therefore the real handles — are
    /// known. The provider carries its own `secret_refs`, so these are the
    /// handles it will look under rather than handles derived a second time
    /// here and hoped to match.
    pub(crate) fn store_provider_credentials(
        &mut self,
        provider: &superbackup_core::model::StorageProvider,
    ) {
        let Some((access, secret)) = self.screens.provider_editor.pending_credentials.take() else {
            return;
        };
        let ProviderKind::S3 { credentials, .. } = &provider.kind else {
            return;
        };
        let (access_ref, secret_ref) =
            (credentials.access_key_ref.clone(), credentials.secret_key_ref.clone());

        self.ask(
            Intent::Fire,
            Request::VaultSetSecret {
                secret_ref: access_ref,
                value: SecretString::from_string(access),
            },
        );
        self.ask(
            Intent::Fire,
            Request::VaultSetSecret { secret_ref, value: SecretString::from_string(secret) },
        );
    }

    fn save_provider(&mut self, existing: bool) {
        let Some(draft) = self.screens.provider_editor.draft.clone() else {
            return;
        };
        let name = draft.name.clone();
        let provider_id = draft.id;
        let request = if existing {
            Request::ProviderUpdate { provider: Box::new(draft) }
        } else {
            Request::ProviderCreate { provider: Box::new(draft) }
        };
        // Held, not sent. The credentials go into the vault under handles
        // derived from the provider's id — and on a create the daemon throws
        // the draft's id away and mints its own, so the only id worth writing
        // against is the one that comes back. See `pending_credentials`.
        let access = self.screens.provider_editor.access_key.clone();
        let secret = self.screens.provider_editor.secret_key.clone();
        self.screens.provider_editor.pending_credentials =
            (!access.trim().is_empty() && !secret.is_empty()).then_some((access, secret));

        self.ask(Intent::SaveProvider(name), request);
        let _ = provider_id;
        self.go(Route::Providers);
    }
}
