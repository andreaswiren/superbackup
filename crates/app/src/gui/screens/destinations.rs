//! `T-1`. The destination table, and the verify flow's state.

use std::collections::HashMap;

use chrono::Utc;
use egui::{Align, Layout, Sense, Ui, Vec2};
use uuid::Uuid;

use superbackup_core::ipc::protocol::{ErrorPayload, ProbeReply};
use superbackup_core::model::{Destination, DestinationKind};

use crate::gui::app::App;
use crate::gui::copy;
use crate::gui::data::Action;
use crate::gui::format;
use crate::gui::icons::Icon;
use crate::gui::modals::{self, Modal};
use crate::gui::nav::Route;
use crate::gui::screens::job_editor::destination_location;
use crate::gui::theme::{self, size, space, Type};
use crate::gui::viewmodel::{self, ColumnSpec, DestinationStatus};
use crate::gui::widgets::{self, Button};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeState {
    Running,
    Ok,
    /// Reachable, credentials accepted, writable — and no repository here yet.
    ///
    /// A pass with a note, never a failure. This row used to read
    /// "Unreachable" for a bucket that was demonstrably reachable, because the
    /// probe answered "can I open the repository?" rather than "can I reach
    /// this place?". They are different questions and this is the answer to
    /// the second one.
    OkNoRepository(String),
    Failed(String),
}

#[derive(Default)]
pub struct State {
    pub search: String,
    /// `None` = every kind.
    pub kind_filter: Option<usize>,
    probes: HashMap<Uuid, ProbeState>,
}

impl State {
    pub fn probe_started(&mut self, id: Uuid) {
        self.probes.insert(id, ProbeState::Running);
    }
    pub fn probe(&mut self, id: Uuid, probe: ProbeReply) {
        let state = match (probe.reachable && probe.writable, probe.repository_present) {
            (true, Some(false)) => ProbeState::OkNoRepository(modals::probe_message(&probe)),
            (true, _) => ProbeState::Ok,
            (false, _) => ProbeState::Failed(modals::probe_message(&probe)),
        };
        self.probes.insert(id, state);
    }
    pub fn probe_failed(&mut self, id: Uuid, payload: ErrorPayload) {
        self.probes.insert(id, ProbeState::Failed(payload.message));
    }
    pub fn failed_probe(&self, id: Uuid) -> bool {
        matches!(self.probes.get(&id), Some(ProbeState::Failed(_)))
    }
    pub fn probing(&self, id: Uuid) -> bool {
        matches!(self.probes.get(&id), Some(ProbeState::Running))
    }
    /// The message to show in place for `id`, and how loudly.
    ///
    /// `OkNoRepository` is deliberately included: the destination is fine and
    /// the user still has one step left, which is worth saying — but as
    /// information, not as an error.
    ///
    /// So is plain `Ok`. It used to return `None`, and the toast that would
    /// have said so is suppressed on this very page on the grounds that the
    /// list "renders this result itself" — which it did for every outcome
    /// except success. Pressing Verify on a destination that was completely
    /// fine therefore blinked and reported nothing at all, which reads as a
    /// button that does not work.
    pub fn probe_message(&self, id: Uuid) -> Option<(widgets::BannerKind, &str)> {
        match self.probes.get(&id) {
            Some(ProbeState::Failed(message)) => Some((widgets::BannerKind::Danger, message)),
            Some(ProbeState::OkNoRepository(message)) => Some((widgets::BannerKind::Info, message)),
            Some(ProbeState::Ok) => Some((widgets::BannerKind::Success, copy::dest::VERIFY_OK)),
            _ => None,
        }
    }
    pub fn busy(&self) -> bool {
        self.probes.values().any(|p| *p == ProbeState::Running)
    }
}

const KIND_FILTERS: [&str; 5] = [
    "All",
    copy::dest::STATUS_READY,
    copy::dest::STATUS_NOT_CONNECTED,
    copy::dest::STATUS_UNREACHABLE,
    copy::badge::DISABLED,
];

/// `UX_SPEC.md` §8.1. Location is the remainder column; the rest drop in the
/// specification's order: size, then last verified, then used by.
const DESTINATION_COLUMNS: [ColumnSpec; 6] = [
    ColumnSpec::keep("kind", 36.0),
    ColumnSpec::keep("name", 180.0),
    ColumnSpec::droppable("used_by", 84.0, 3),
    ColumnSpec::droppable("verified", 104.0, 2),
    ColumnSpec::keep("status", 104.0),
    ColumnSpec::keep("actions", 104.0),
];

impl App {
    pub(crate) fn destinations_actions(&mut self, ui: &mut Ui) {
        let mut new_destination = false;
        if Button::primary(copy::dest::NEW).icon(Icon::Plus).show(ui).clicked() {
            new_destination = true;
        }
        let options: Vec<String> = KIND_FILTERS.iter().map(|s| s.to_string()).collect();
        let mut index = self.screens.destinations.kind_filter.unwrap_or(0);
        if widgets::combo_labelled(
            ui,
            "dest-filter",
            Some(copy::col::STATUS),
            &mut index,
            &options,
            190.0,
            true,
        ) {
            self.screens.destinations.kind_filter = (index > 0).then_some(index);
        }
        widgets::Field::new()
            .width(240.0)
            .placeholder(copy::dest::SEARCH)
            .show(ui, &mut self.screens.destinations.search);
        if new_destination {
            self.go(Route::NewDestination);
        }
    }

    /// The two tabs of Destinations: the destinations themselves, and the
    /// storage providers that exist to make S3 destinations
    /// (`SECTIONS_SPEC.md` §2.2). A tab is not a step in the history, so Back
    /// leaves the screen rather than returning to the other tab.
    pub(crate) fn destination_tabs(&mut self, ui: &mut Ui, selected: usize) {
        use crate::gui::copy_sections::nav as words;
        let picked = crate::gui::components::tabs(
            ui,
            "destinations",
            &[
                (words::TAB_DESTINATIONS, Some(self.data.destinations.len())),
                (words::TAB_PROVIDERS, Some(self.data.providers.len())),
            ],
            selected,
        );
        ui.add_space(crate::gui::theme::space::L);
        match picked {
            Some(0) => self.nav.replace(Route::Destinations),
            Some(1) => self.nav.replace(Route::Providers),
            _ => {}
        }
    }

    pub(crate) fn show_destinations(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let now = Utc::now();

        if self.data.destinations.is_empty() && !self.data.loading {
            let (primary, _) =
                widgets::empty_state(ui, Icon::HardDrive, &copy::empty::DESTINATIONS, None);
            if primary {
                self.go(Route::NewDestination);
            }
            return;
        }

        let needle = self.screens.destinations.search.trim().to_lowercase();
        let filter = self.screens.destinations.kind_filter;
        let rows: Vec<Destination> = self
            .data
            .destinations
            .iter()
            .filter(|d| {
                needle.is_empty()
                    || d.name.to_lowercase().contains(&needle)
                    || destination_location(&self.data, d).to_lowercase().contains(&needle)
            })
            .filter(|d| {
                let status =
                    viewmodel::destination_status(d, self.screens.destinations.failed_probe(d.id));
                match filter {
                    None => true,
                    Some(1) => status == DestinationStatus::Ready,
                    Some(2) => status == DestinationStatus::NotConnected,
                    Some(3) => status == DestinationStatus::Unreachable,
                    Some(4) => status == DestinationStatus::Disabled,
                    _ => true,
                }
            })
            .cloned()
            .collect();

        let shown = viewmodel::fit_columns(
            // The table card insets its content, and this is measured before
            // that frame is entered, so the budget has to lose both sides or
            // the last column is pushed past the card edge.
            ui.available_width() - widgets::TABLE_GUTTER,
            200.0,
            ui.spacing().item_spacing.x,
            &DESTINATION_COLUMNS,
        );
        let has = |key: &str| shown.contains(&key);
        let mut open: Option<Uuid> = None;
        let mut verify: Option<Uuid> = None;
        let mut menu: Option<(&'static str, Uuid)> = None;

        widgets::table_frame(ui, |ui| {
            let gap = ui.spacing().item_spacing.x;
            let fixed = 36.0
                + 180.0
                + 104.0
                + 104.0
                + if has("used_by") { 84.0 + gap } else { 0.0 }
                + if has("verified") { 104.0 + gap } else { 0.0 };
            let location_width = (ui.available_width() - fixed - gap * 4.0).max(180.0);
            let mut builder = egui_extras::TableBuilder::new(ui)
                .id_salt("destinations")
                // Rows are clickable, and a table senses `hover` unless it is
                // told otherwise — so `row.response().clicked()` was false on
                // every row of every table in the application, and every list
                // that opens something by being clicked did nothing at all.
                .sense(egui::Sense::click())
                .cell_layout(Layout::left_to_right(Align::Center))
                .column(egui_extras::Column::exact(36.0))
                .column(egui_extras::Column::exact(180.0))
                .column(egui_extras::Column::exact(location_width));
            if has("used_by") {
                builder = builder.column(egui_extras::Column::exact(84.0));
            }
            if has("verified") {
                builder = builder.column(egui_extras::Column::exact(104.0));
            }
            builder = builder
                .column(egui_extras::Column::exact(104.0))
                .column(egui_extras::Column::exact(104.0));

            builder
                .header(size::TABLE_HEADER_H, |mut header| {
                    header.col(|ui| {
                        widgets::table_header(ui, "", None);
                    });
                    header.col(|ui| {
                        widgets::table_header(ui, copy::col::NAME, None);
                    });
                    header.col(|ui| {
                        widgets::table_header(ui, copy::col::LOCATION, None);
                    });
                    if has("used_by") {
                        header.col(|ui| {
                            widgets::table_header(ui, copy::col::USED_BY, None);
                        });
                    }
                    if has("verified") {
                        header.col(|ui| {
                            widgets::table_header(ui, copy::col::LAST_VERIFIED, None);
                        });
                    }
                    header.col(|ui| {
                        widgets::table_header(ui, copy::col::STATUS, None);
                    });
                    header.col(|ui| {
                        widgets::table_header(ui, "", None);
                    });
                })
                .body(|body| {
                    body.rows(44.0, rows.len(), |mut row| {
                        let index = row.index();
                        let Some(destination) = rows.get(index) else {
                            return;
                        };
                        let failed = self.screens.destinations.failed_probe(destination.id);
                        let status = viewmodel::destination_status(destination, failed);
                        let dim = if destination.enabled { 1.0 } else { 0.6 };

                        row.col(|ui| {
                            let (rect, response) =
                                ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
                            Icon::for_destination_kind(&destination.kind).paint(
                                ui.painter(),
                                rect,
                                theme::alpha(t.text_secondary, dim),
                            );
                            response.on_hover_text(destination.kind.label());
                        });
                        row.col(|ui| {
                            ui.horizontal(|ui| {
                                widgets::text_capped(
                                    ui,
                                    &destination.name,
                                    Type::BodyStrong,
                                    theme::alpha(t.text_primary, dim),
                                    166.0
                                        - if destination.auto_discovered { 26.0 } else { 0.0 }
                                        - if destination.shared { 26.0 } else { 0.0 },
                                );
                                if destination.auto_discovered {
                                    let (rect, response) =
                                        ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                    Icon::Sparkles.paint(ui.painter(), rect, t.text_muted);
                                    response.on_hover_text(copy::dest::AUTO_FOUND);
                                }
                                // Which of these another machine can also
                                // open. Not derivable from the path — a
                                // OneDrive folder and a local one look the
                                // same — so it is shown because only its owner
                                // could have known it.
                                if destination.shared {
                                    let (rect, response) =
                                        ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                    Icon::FolderSync.paint(ui.painter(), rect, t.accent);
                                    response.on_hover_text(copy::dest::SHARED_HINT);
                                }
                            });
                        });
                        row.col(|ui| {
                            let location = destination_location(&self.data, destination);
                            let width = ui.available_width();
                            widgets::elided(
                                ui,
                                &location,
                                Type::MonoSmall,
                                t.text_muted,
                                width,
                                false,
                            );
                        });
                        if has("used_by") {
                            row.col(|ui| {
                                let jobs = self.data.jobs_using(&destination.id);
                                if jobs.is_empty() {
                                    // Not a neutral count. Nothing is ever written to a
                                    // destination no job includes, and the grey pill this
                                    // used to be read as a fact about the past rather than
                                    // a problem in the present.
                                    let source = destination
                                        .replicate_from
                                        .and_then(|id| self.data.destination(&id))
                                        .map(|d| d.name.clone());
                                    widgets::badge(
                                        ui,
                                        t.warning,
                                        Some(Icon::AlertTriangle),
                                        copy::state::NO_JOBS,
                                    )
                                    .on_hover_text(copy::dest_unused(source.as_deref()));
                                } else {
                                    let names: Vec<&str> =
                                        jobs.iter().map(|j| j.name.as_str()).collect();
                                    widgets::count_pill(ui, &copy::dest_used_by(jobs.len()))
                                        .on_hover_text(names.join(
                                            "
",
                                        ));
                                }
                            });
                        }
                        if has("verified") {
                            row.col(|ui| match destination.last_verified_at {
                                Some(at) => {
                                    widgets::text(
                                        ui,
                                        format::relative_past(at, now),
                                        Type::Small,
                                        t.text_secondary,
                                    );
                                }
                                None => {
                                    widgets::text(
                                        ui,
                                        copy::state::NEVER,
                                        Type::Small,
                                        t.warning.tint_text,
                                    );
                                }
                            });
                        }
                        row.col(|ui| {
                            let (palette, icon) = match status {
                                DestinationStatus::Ready => (t.success, Icon::CheckCircle),
                                DestinationStatus::NotConnected => (t.neutral, Icon::MinusCircle),
                                DestinationStatus::Unreachable => (t.danger, Icon::XOctagon),
                                DestinationStatus::Disabled => (t.neutral, Icon::Pause),
                            };
                            widgets::badge(ui, palette, Some(icon), status.title());
                        });
                        row.col(|ui| {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                widgets::overflow_menu(
                                    ui,
                                    ("dest-row", destination.id),
                                    "More actions for this destination",
                                    |ui| {
                                        if widgets::menu_item(ui, copy::action::VERIFY_NOW, true) {
                                            menu = Some(("verify", destination.id));
                                        }
                                        if widgets::menu_item(ui, "Browse snapshots…", true) {
                                            menu = Some(("browse", destination.id));
                                        }
                                        if widgets::menu_item(ui, copy::action::EDIT, true) {
                                            menu = Some(("edit", destination.id));
                                        }
                                        if widgets::menu_item(
                                            ui,
                                            if destination.enabled {
                                                copy::action::DISABLE
                                            } else {
                                                copy::action::ENABLE
                                            },
                                            true,
                                        ) {
                                            menu = Some(("toggle", destination.id));
                                        }
                                        widgets::divider(ui);
                                        if widgets::menu_item_danger(ui, copy::action::REMOVE, true)
                                        {
                                            menu = Some(("remove", destination.id));
                                        }
                                    },
                                );
                                let gate = self.data.gate(Action::VerifyDestination);
                                let mut button = Button::ghost(copy::action::VERIFY)
                                    .compact()
                                    .busy(self.screens.destinations.probing(destination.id))
                                    .a11y(format!("Verify destination \"{}\"", destination.name));
                                if let Some(reason) = gate.reason() {
                                    button = button.disabled_because(reason);
                                }
                                if button.show(ui).clicked() {
                                    verify = Some(destination.id);
                                }
                            });
                        });

                        let response = row.response();
                        let announce = format!(
                            "{}, {}, {}, {}",
                            destination.name,
                            destination.kind.label(),
                            status.title(),
                            destination_location(&self.data, destination)
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &announce)
                        });
                        // A control inside the row wins. The row senses clicks so it
                        // can open the item, but a click on a button inside it lands
                        // here too — so pressing Verify both verified *and* navigated
                        // away, and navigating is what the user saw.
                        if response.clicked() && verify.is_none() && menu.is_none() {
                            open = Some(destination.id);
                        }
                    });
                });
        });

        // A probe explains itself in place rather than only in a toast.
        for destination in &rows {
            if let Some((kind, message)) = self.screens.destinations.probe_message(destination.id) {
                ui.add_space(space::L);
                let title = format!("{}: {}", destination.name, message);
                widgets::banner(ui, kind, &title, None, |_| {});
            }
        }

        if let Some(id) = verify {
            self.request_verify(id);
        }
        if let Some(id) = open {
            self.go(Route::DestinationEditor(id));
        }
        if let Some((action, id)) = menu {
            match action {
                "verify" => self.request_verify(id),
                "edit" => self.go(Route::DestinationEditor(id)),
                "browse" => {
                    self.screens.restore.select(id);
                    self.go(Route::Restore);
                }
                "toggle" => {
                    if let Some(mut destination) = self.data.destination(&id).cloned() {
                        destination.enabled = !destination.enabled;
                        self.ask(
                            crate::gui::daemon::Intent::SaveDestination(destination.name.clone()),
                            superbackup_core::ipc::protocol::Request::DestinationUpdate {
                                destination: Box::new(destination),
                            },
                        );
                    }
                }
                "remove" => {
                    let confirm = modals::remove_destination_confirm(&self.data, id);
                    self.open_modal(Modal::Confirm(confirm));
                }
                _ => {}
            }
        }
    }
}

/// The destination kinds, with the trade-off line each one owes the user
/// at the point of choice. The mirror's line is the one that matters most:
/// nobody may believe a mirror is encrypted.
pub const KIND_CHOICES: [(&str, &str); 5] = [
    (
        copy::kind::LOCAL_REPOSITORY,
        "Fastest. Same building, so it does not survive a fire or a theft.",
    ),
    (
        copy::kind::ONEDRIVE,
        "Offsite through a folder you already sync. Limited by your OneDrive quota.",
    ),
    (copy::kind::S3, "Offsite and independent. Costs money and needs an account."),
    (copy::kind::MIRROR, "A plain readable copy. No history, no deduplication, no encryption."),
    // Last, so the four that were here keep their positions: other screens
    // know the mirror as index 3.
    (crate::gui::copy_gdrive::KIND_PILL, crate::gui::copy_gdrive::KIND_TRADE_OFF),
];

pub fn kind_icon(index: usize) -> Icon {
    match index {
        0 => Icon::HardDrive,
        1 => Icon::Cloud,
        2 => Icon::Database,
        3 => Icon::FolderSync,
        _ => Icon::Cloud,
    }
}

pub fn kind_for_index(
    index: usize,
    path: std::path::PathBuf,
    provider: Option<Uuid>,
) -> DestinationKind {
    match index {
        0 => DestinationKind::LocalRepository { path },
        1 => DestinationKind::OneDrive { path, account: None },
        2 => DestinationKind::S3 {
            provider_id: provider.unwrap_or_else(Uuid::nil),
            bucket: String::new(),
            prefix: String::new(),
            credential_override: None,
        },
        3 => DestinationKind::LocalMirror { path },
        // No account and no folder yet: the editor shows the route chooser
        // until one of the two routes has been taken.
        _ => DestinationKind::GoogleDrive {
            provider_id: Uuid::nil(),
            folder_id: String::new(),
            folder_path: String::new(),
        },
    }
}

pub fn index_for_kind(kind: &DestinationKind) -> usize {
    match kind {
        DestinationKind::LocalRepository { .. } => 0,
        DestinationKind::OneDrive { .. } => 1,
        DestinationKind::S3 { .. } => 2,
        DestinationKind::LocalMirror { .. } => 3,
        DestinationKind::GoogleDrive { .. } => 4,
    }
}
