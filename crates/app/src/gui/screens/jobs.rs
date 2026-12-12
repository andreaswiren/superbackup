//! `J-1`. The job table: search, group, filter, sort, and the row actions.

use chrono::Utc;
use egui::{Align, Layout, Sense, Ui, Vec2};
use egui_extras::{Column, TableBuilder};
use uuid::Uuid;

use superbackup_core::containers::plan::Selector;
use superbackup_core::ipc::protocol::Request;
use superbackup_core::model::{ContainerSource, Job, JobContent};

use crate::gui::app::App;
use crate::gui::copy;
use crate::gui::copy_sections::backup as say;
use crate::gui::daemon::Intent;
use crate::gui::data::Action;
use crate::gui::format;
use crate::gui::icons::Icon;
use crate::gui::list;
use crate::gui::modals::{self, Modal};
use crate::gui::nav::Route;
use crate::gui::theme::{self, size, space, Type};
use crate::gui::viewmodel::{self, CardState, ColumnSpec, GroupBy, JobFilter, SortKey};
use crate::gui::widgets::{self, Button};

/// The id of the type pill for `kind` (`None` is `All`), so a test can
/// find it.
pub fn kind_pill_id(kind: Option<JobContent>) -> egui::Id {
    egui::Id::new(("jobs-kind", kind.map(|k| k.label())))
}

pub struct State {
    pub search: String,
    pub filter: JobFilter,
    /// The type pill that is chosen: jobs of this kind only. `None` is `All`.
    pub kind: Option<JobContent>,
    pub group: GroupBy,
    pub sort: SortKey,
    pub descending: bool,
    pub selected: Vec<Uuid>,
}

impl Default for State {
    fn default() -> Self {
        State {
            search: String::new(),
            filter: JobFilter::All,
            kind: None,
            group: GroupBy::None,
            // Problems first, then name.
            sort: SortKey::Status,
            descending: false,
            selected: Vec::new(),
        }
    }
}

/// `UX_SPEC.md` §6.1. The widths are trimmed from the specification's own
/// numbers, which sum wider than the content column they sit in; the drop
/// order is the specification's: uploaded, then next run, then what the job
/// backs up.
const fn job_columns(backs_up: f32) -> [ColumnSpec; 8] {
    [
        ColumnSpec::keep("status", 32.0),
        ColumnSpec::keep("name", 176.0),
        ColumnSpec::droppable("sources", backs_up, 4),
        ColumnSpec::keep("destinations", 96.0),
        ColumnSpec::keep("schedule", 132.0),
        ColumnSpec::keep("last", 104.0),
        ColumnSpec::droppable("next", 104.0, 3),
        ColumnSpec::droppable("uploaded", 84.0, 1),
    ]
}

/// The `Backs up` column: a 16px type icon, then the type and its subject.
const BACKS_UP_W: f32 = 172.0;

/// The same column where the wide one does not fit, which is so in a window
/// of the size the application opens at: the icon says the type, and only
/// the subject is spelled out beside it. The whole of it is in the tooltip.
const BACKS_UP_NARROW_W: f32 = 88.0;

/// The columns that fit in `available`, and how wide `Backs up` is among
/// them. The wide form is preferred to the narrow one and the narrow one to
/// none.
fn fit_job_columns(available: f32, spacing: f32) -> (Vec<&'static str>, [ColumnSpec; 8]) {
    let wide = job_columns(BACKS_UP_W);
    let shown = viewmodel::fit_columns(available, 92.0, spacing, &wide);
    if shown.contains(&"sources") {
        return (shown, wide);
    }
    let narrow = job_columns(BACKS_UP_NARROW_W);
    let fitted = viewmodel::fit_columns(available, 92.0, spacing, &narrow);
    if fitted.contains(&"sources") {
        (fitted, narrow)
    } else {
        (shown, wide)
    }
}

/// The kinds of job in the order their pills are drawn.
const KINDS: [JobContent; 5] = [
    JobContent::Files,
    JobContent::Containers,
    JobContent::Wsl,
    JobContent::Keys,
    JobContent::Vault,
];

/// The icon a kind of job is drawn with, here and beside its name in the
/// editor.
pub fn kind_icon(content: JobContent) -> Icon {
    match content {
        JobContent::Files => Icon::Folder,
        JobContent::Containers => Icon::Container,
        JobContent::Wsl => Icon::SquareTerminal,
        JobContent::Keys => Icon::KeyRound,
        JobContent::Vault => Icon::Shield,
    }
}

/// The word a kind of job goes by in the list: on its pill and in its row.
pub fn kind_word(content: JobContent) -> &'static str {
    match content {
        JobContent::Files => say::TYPE_FOLDERS,
        JobContent::Containers => say::TYPE_CONTAINERS,
        JobContent::Wsl => say::TYPE_WSL,
        JobContent::Keys => say::TYPE_KEYS,
        JobContent::Vault => say::TYPE_VAULT,
    }
}

/// What a job backs up, short enough for a column: `Folders · 2 folders`,
/// `Containers · proxyman`, `WSL · Ubuntu`. The kinds superbackup puts
/// together itself have no subject to name.
pub fn backs_up(job: &Job) -> String {
    let kind = kind_word(job.content);
    match subject(job) {
        Some(subject) => say::backs_up(kind, &subject),
        None => kind.to_string(),
    }
}

/// What of its kind a job backs up: `2 folders`, `proxyman`, `Ubuntu`.
fn subject(job: &Job) -> Option<String> {
    match job.content {
        JobContent::Files => Some(say::folders(job.sources.len())),
        JobContent::Containers => job.containers.as_ref().map(container_subject),
        JobContent::Wsl => job.wsl.as_ref().map(|wsl| wsl.distro.clone()),
        JobContent::Keys | JobContent::Vault => None,
    }
}

/// The first thing a containers job names, and how many more there are.
fn container_subject(source: &ContainerSource) -> String {
    let mut names: Vec<String> = source
        .select
        .iter()
        .map(|selector| match selector {
            Selector::All => say::SUBJECT_ALL.to_string(),
            Selector::Container(name) => name.clone(),
            Selector::ComposeProject(project) => project.clone(),
            Selector::ComposeService { project, service } => format!("{project}/{service}"),
        })
        .collect();
    names.extend(source.extra_volumes.iter().cloned());
    match names.len() {
        0 => say::SUBJECT_NOTHING.to_string(),
        1 => names.remove(0),
        more => say::subject_and_more(&names[0], more - 1),
    }
}

impl App {
    /// The type pills: `All`, then one for each kind of job there is. Not
    /// drawn while every job is of one kind, because a filter that cannot
    /// change what is listed is not a filter.
    fn job_kind_pills(&mut self, ui: &mut Ui) {
        let counts: Vec<(JobContent, usize)> = KINDS
            .iter()
            .map(|kind| (*kind, self.data.jobs.iter().filter(|j| j.content == *kind).count()))
            .filter(|(_, count)| *count > 0)
            .collect();
        // A kind whose last job was deleted is no longer something to filter by.
        if let Some(kind) = self.screens.jobs.kind {
            if !counts.iter().any(|(k, _)| *k == kind) {
                self.screens.jobs.kind = None;
            }
        }
        if counts.len() < 2 {
            self.screens.jobs.kind = None;
            return;
        }
        let mut chosen = self.screens.jobs.kind;
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), list::TOOLBAR),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_min_height(list::TOOLBAR);
                ui.spacing_mut().item_spacing.x = space::S;
                let all =
                    list::Pill { label: say::TYPE_ALL, count: self.data.jobs.len(), dot: None };
                if list::pill(ui, kind_pill_id(None), &all, chosen.is_none()).clicked() {
                    chosen = None;
                }
                for (kind, count) in &counts {
                    let one = list::Pill { label: kind_word(*kind), count: *count, dot: None };
                    if list::pill(ui, kind_pill_id(Some(*kind)), &one, chosen == Some(*kind))
                        .clicked()
                    {
                        chosen = Some(*kind);
                    }
                }
            },
        );
        ui.add_space(space::M);
        self.screens.jobs.kind = chosen;
    }

    pub(crate) fn jobs_actions(&mut self, ui: &mut Ui) {
        let mut new_job = false;
        if Button::primary(copy::jobs::NEW).icon(Icon::Plus).show(ui).clicked() {
            new_job = true;
        }

        let filters: Vec<String> = JobFilter::ALL.iter().map(|f| f.title().to_string()).collect();
        let mut filter_index =
            JobFilter::ALL.iter().position(|f| *f == self.screens.jobs.filter).unwrap_or(0);
        if widgets::combo_labelled(
            ui,
            "jobs-filter",
            Some(copy::jobs::FILTER),
            &mut filter_index,
            &filters,
            170.0,
            true,
        ) {
            self.screens.jobs.filter = JobFilter::ALL[filter_index];
        }

        let groups: Vec<String> = GroupBy::ALL.iter().map(|g| g.title().to_string()).collect();
        let mut group_index =
            GroupBy::ALL.iter().position(|g| *g == self.screens.jobs.group).unwrap_or(0);
        if widgets::combo_labelled(
            ui,
            "jobs-group",
            Some(copy::jobs::GROUP_BY),
            &mut group_index,
            &groups,
            170.0,
            true,
        ) {
            self.screens.jobs.group = GroupBy::ALL[group_index];
        }

        widgets::Field::new()
            .width(240.0)
            .placeholder(copy::jobs::SEARCH)
            .show(ui, &mut self.screens.jobs.search);

        if new_job {
            self.begin_new_job();
        }
    }

    pub(crate) fn show_jobs(&mut self, ui: &mut Ui) {
        let now = Utc::now();
        let t = theme::tokens(ui.ctx());

        if self.data.jobs.is_empty() && !self.data.loading {
            let (primary, secondary) =
                widgets::empty_state(ui, Icon::Repeat, &copy::empty::JOBS, None);
            if primary {
                self.begin_new_job();
            }
            if secondary {
                // The secondary result used to be discarded, so "Import from
                // another machine…" was a button that did nothing at all when
                // pressed. Sharing jobs between machines is the shared-config
                // repository, so send the user where that is actually set up
                // rather than leaving the click unanswered.
                self.go_setting(crate::gui::nav::SettingsAnchor::Remote);
            }
            return;
        }

        self.job_kind_pills(ui);

        let state = &self.screens.jobs;
        let mut rows = viewmodel::visible_jobs(
            &self.data,
            &state.search,
            state.filter,
            state.sort,
            state.descending,
            now,
        );
        if let Some(kind) = state.kind {
            rows.retain(|(job, _)| job.content == kind);
        }

        if rows.is_empty() {
            let total = self.data.jobs.len();
            let body = copy::empty_jobs_filtered_body(total);
            let (clear, _) =
                widgets::empty_state(ui, Icon::SearchX, &copy::empty::JOBS_FILTERED, Some(&body));
            if clear {
                self.screens.jobs.search.clear();
                self.screens.jobs.filter = JobFilter::All;
                self.screens.jobs.kind = None;
            }
            return;
        }

        // Selection bar replaces the header actions while rows are selected.
        let mut bulk: Option<&'static str> = None;
        if !self.screens.jobs.selected.is_empty() {
            let count = self.screens.jobs.selected.len();
            let mut act: Option<&'static str> = None;
            widgets::banner(
                ui,
                widgets::BannerKind::Info,
                &copy::jobs_selected(count),
                None,
                |ui| {
                    if Button::danger_ghost(copy::action::DELETE).compact().show(ui).clicked() {
                        act = Some("delete");
                    }
                    if Button::ghost(copy::action::DISABLE).compact().show(ui).clicked() {
                        act = Some("disable");
                    }
                    if Button::ghost(copy::action::ENABLE).compact().show(ui).clicked() {
                        act = Some("enable");
                    }
                    if Button::secondary(copy::action::RUN_NOW).compact().show(ui).clicked() {
                        act = Some("run");
                    }
                },
            );
            ui.add_space(space::XL);
            bulk = act;
        }

        let groups = viewmodel::group_jobs(rows, self.screens.jobs.group);
        let grouped = self.screens.jobs.group != GroupBy::None;

        let mut open: Option<Uuid> = None;
        let mut run: Option<Job> = None;
        let mut menu: Option<(&'static str, Uuid)> = None;
        let mut sort_click: Option<SortKey> = None;
        let (shown, columns) = fit_job_columns(
            // The table card insets its content, and this is measured before
            // that frame is entered, so the budget has to lose both sides or
            // the last column is pushed past the card edge.
            ui.available_width() - widgets::TABLE_GUTTER,
            ui.spacing().item_spacing.x,
        );
        let has = |key: &str| shown.contains(&key);
        let backs_up_w =
            columns.iter().find(|c| c.key == "sources").map_or(BACKS_UP_W, |c| c.width);
        let backs_up_whole = backs_up_w >= BACKS_UP_W;

        widgets::scroll_area(ui, "jobs", |ui| {
            for (heading, rows) in &groups {
                if grouped {
                    ui.horizontal(|ui| {
                        ui.set_min_height(28.0);
                        widgets::status_dot(ui, t.accent, heading, 8.0);
                        ui.add_space(space::M);
                        widgets::text(ui, heading, Type::H3, t.text_primary);
                        ui.add_space(space::M);
                        widgets::count_pill(ui, &rows.len().to_string());
                    });
                    ui.add_space(space::M);
                }

                widgets::table_frame(ui, |ui| {
                    let state = &self.screens.jobs;
                    let sorted = |key: SortKey| (state.sort == key).then_some(state.descending);
                    let mut builder = TableBuilder::new(ui)
                        .id_salt(("jobs", heading))
                        // Rows are clickable, and a table senses `hover` unless it is
                        // told otherwise — so `row.response().clicked()` was false on
                        // every row of every table in the application, and every list
                        // that opens something by being clicked did nothing at all.
                        .sense(egui::Sense::click())
                        .striped(false)
                        .cell_layout(Layout::left_to_right(Align::Center));
                    for spec in columns.iter().filter(|c| has(c.key)) {
                        builder = builder.column(Column::exact(spec.width));
                    }
                    builder = builder.column(Column::remainder().at_least(92.0));

                    builder
                        .header(size::TABLE_HEADER_H, |mut header| {
                            header.col(|ui| {
                                if widgets::table_header(ui, "", sorted(SortKey::Status))
                                    .interact(Sense::click())
                                    .clicked()
                                {
                                    sort_click = Some(SortKey::Status);
                                }
                            });
                            header.col(|ui| {
                                if widgets::table_header(ui, copy::col::NAME, sorted(SortKey::Name))
                                    .interact(Sense::click())
                                    .clicked()
                                {
                                    sort_click = Some(SortKey::Name);
                                }
                            });
                            if has("sources") {
                                header.col(|ui| {
                                    widgets::table_header(ui, say::COL_BACKS_UP, None);
                                });
                            }
                            if has("destinations") {
                                header.col(|ui| {
                                    widgets::table_header(ui, copy::col::DESTINATIONS, None);
                                });
                            }
                            header.col(|ui| {
                                widgets::table_header(ui, copy::col::SCHEDULE, None);
                            });
                            header.col(|ui| {
                                if widgets::table_header(
                                    ui,
                                    copy::col::LAST_RUN,
                                    sorted(SortKey::LastRun),
                                )
                                .interact(Sense::click())
                                .clicked()
                                {
                                    sort_click = Some(SortKey::LastRun);
                                }
                            });
                            if has("next") {
                                header.col(|ui| {
                                    if widgets::table_header(
                                        ui,
                                        copy::col::NEXT_RUN,
                                        sorted(SortKey::NextRun),
                                    )
                                    .interact(Sense::click())
                                    .clicked()
                                    {
                                        sort_click = Some(SortKey::NextRun);
                                    }
                                });
                            }
                            if has("uploaded") {
                                header.col(|ui| {
                                    widgets::table_header(ui, copy::col::UPLOADED, None);
                                });
                            }
                            header.col(|ui| {
                                widgets::table_header(ui, "", None);
                            });
                        })
                        .body(|body| {
                            // 36px rows, 48 when any row carries a description
                            // — the second line needs room to be legible.
                            let row_height = if rows.iter().any(|(j, _)| !j.description.is_empty())
                            {
                                48.0
                            } else {
                                size::TABLE_ROW_H
                            };
                            body.rows(row_height, rows.len(), |mut row| {
                                let index = row.index();
                                let Some((job, view)) = rows.get(index) else {
                                    return;
                                };
                                let selected = self.screens.jobs.selected.contains(&job.id);
                                row.set_selected(selected);
                                let summary = self.data.summary_for(&job.id).unwrap_or_default();
                                let disabled = matches!(view.state, CardState::Disabled { .. });
                                let dim = if disabled { 0.6 } else { 1.0 };

                                row.col(|ui| {
                                    let (rect, response) =
                                        ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                                    let (icon, mark) = if disabled {
                                        (Icon::Pause, t.neutral.mark)
                                    } else {
                                        (
                                            Icon::for_status(view.status),
                                            t.status_for(view.status).mark,
                                        )
                                    };
                                    icon.paint(ui.painter(), rect, theme::alpha(mark, dim));
                                    response.on_hover_text(view.badge.clone());
                                });
                                row.col(|ui| {
                                    // `ui.vertical` lays out from the *top* of
                                    // the cell, so it opts out of the table's
                                    // `Align::Center` — with no description
                                    // that left a single line sitting above
                                    // every other column in the row. A lone
                                    // name is drawn directly, and the cell
                                    // centres it like everything else.
                                    if job.description.is_empty() {
                                        widgets::elided(
                                            ui,
                                            &job.name,
                                            Type::BodyStrong,
                                            theme::alpha(t.text_primary, dim),
                                            170.0,
                                            false,
                                        );
                                    } else {
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 0.0;
                                            widgets::elided(
                                                ui,
                                                &job.name,
                                                Type::BodyStrong,
                                                theme::alpha(t.text_primary, dim),
                                                170.0,
                                                false,
                                            );
                                            widgets::elided(
                                                ui,
                                                &job.description,
                                                Type::Small,
                                                t.text_muted,
                                                170.0,
                                                false,
                                            );
                                        });
                                    }
                                });
                                if has("sources") {
                                    row.col(|ui| {
                                        // The kind of job, as an icon and a
                                        // word, then what of that kind: a job
                                        // of containers has no folders, and a
                                        // count of them would say it backs up
                                        // nothing.
                                        ui.spacing_mut().item_spacing.x = space::S;
                                        let (rect, _) = ui
                                            .allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                                        kind_icon(job.content).paint(
                                            ui.painter(),
                                            rect,
                                            theme::alpha(t.text_muted, dim),
                                        );
                                        let whole = backs_up(job);
                                        let said = if backs_up_whole {
                                            whole.clone()
                                        } else {
                                            subject(job).unwrap_or_else(|| whole.clone())
                                        };
                                        let response = widgets::elided(
                                            ui,
                                            &said,
                                            Type::Small,
                                            theme::alpha(t.text_secondary, dim),
                                            backs_up_w - 16.0 - space::S,
                                            false,
                                        );
                                        let paths: Vec<String> = job
                                            .sources
                                            .iter()
                                            .map(|s| s.path.to_string_lossy().into_owned())
                                            .collect();
                                        let more = if let Some(containers) = &job.containers {
                                            Some(containers.subject())
                                        } else if job.content.is_prepared() {
                                            Some(job.content.summary().to_string())
                                        } else if !paths.is_empty() {
                                            Some(paths.join("\n"))
                                        } else {
                                            None
                                        };
                                        // The narrow column leaves the kind
                                        // to the icon, so the tooltip starts
                                        // with the line the wide one shows.
                                        let tip = match (backs_up_whole, more) {
                                            (true, more) => more,
                                            (false, Some(more)) => Some(format!("{whole}\n{more}")),
                                            (false, None) => Some(whole),
                                        };
                                        if let Some(tip) = tip {
                                            response.on_hover_text(tip);
                                        }
                                    });
                                }
                                if has("destinations") {
                                    row.col(|ui| {
                                        self.destination_cell(ui, job);
                                    });
                                }
                                row.col(|ui| {
                                    widgets::elided(
                                        ui,
                                        &viewmodel::schedule_string(&job.schedule),
                                        Type::Small,
                                        t.text_secondary,
                                        120.0,
                                        false,
                                    );
                                });
                                row.col(|ui| {
                                    let text = summary
                                        .last_run
                                        .map(|at| format::relative_past(at, now))
                                        .unwrap_or_else(|| copy::state::NEVER.to_string());
                                    widgets::elided(
                                        ui,
                                        &text,
                                        Type::Small,
                                        t.text_secondary,
                                        92.0,
                                        false,
                                    );
                                });
                                if has("next") {
                                    row.col(|ui| {
                                        let text = match summary.next_run {
                                            Some(at) if job.enabled => {
                                                format::relative_future(at, now)
                                            }
                                            _ => copy::state::NONE.to_string(),
                                        };
                                        widgets::elided(
                                            ui,
                                            &text,
                                            Type::Small,
                                            t.text_muted,
                                            92.0,
                                            false,
                                        );
                                    });
                                }
                                if has("uploaded") {
                                    row.col(|ui| {
                                        widgets::numeric_cell(
                                            ui,
                                            &format::bytes(summary.last_uploaded_bytes),
                                        );
                                    });
                                }
                                row.col(|ui| {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        widgets::overflow_menu(
                                            ui,
                                            ("job-row", job.id),
                                            "More actions",
                                            |ui| {
                                                if widgets::menu_item(ui, copy::action::EDIT, true)
                                                {
                                                    menu = Some(("edit", job.id));
                                                }
                                                if widgets::menu_item(ui, "View history", true) {
                                                    menu = Some(("history", job.id));
                                                }
                                                if widgets::menu_item(
                                                    ui,
                                                    copy::preview::ACTION,
                                                    true,
                                                ) {
                                                    menu = Some(("preview", job.id));
                                                }
                                                if widgets::menu_item(
                                                    ui,
                                                    if job.enabled {
                                                        copy::action::DISABLE
                                                    } else {
                                                        copy::action::ENABLE
                                                    },
                                                    true,
                                                ) {
                                                    menu = Some(("toggle", job.id));
                                                }
                                                widgets::divider(ui);
                                                if widgets::menu_item_danger(
                                                    ui,
                                                    copy::action::DELETE,
                                                    true,
                                                ) {
                                                    menu = Some(("delete", job.id));
                                                }
                                            },
                                        );
                                        let gate = self.data.gate(Action::RunJob);
                                        let running =
                                            matches!(view.state, CardState::Running { .. });
                                        let label = if running {
                                            copy::action::STOP
                                        } else {
                                            copy::action::RUN_NOW
                                        };
                                        let mut button = Button::ghost(label)
                                            .compact()
                                            .a11y(format!("{label} job \"{}\"", job.name));
                                        if let Some(reason) = gate.reason() {
                                            button = button.disabled_because(reason);
                                        } else if !job.enabled {
                                            button = button.enabled(false);
                                        }
                                        if button.show(ui).clicked() {
                                            if running {
                                                menu = Some(("stop", job.id));
                                            } else {
                                                run = Some((*job).clone());
                                            }
                                        }
                                    });
                                });

                                let response = row.response();
                                let cells = format!(
                                    "{}, {}, {}, {}",
                                    job.name,
                                    view.badge,
                                    viewmodel::schedule_string(&job.schedule),
                                    view.meta
                                );
                                response.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &cells)
                                });
                                // A control inside the row wins. The row senses clicks so it
                                // can open the item, but a click on a button inside it lands
                                // here too — so pressing Verify both verified *and* navigated
                                // away, and navigating is what the user saw.
                                if response.clicked() && run.is_none() && menu.is_none() {
                                    open = Some(job.id);
                                }
                            });
                        });
                });
                ui.add_space(space::XL);
            }
        });

        if let Some(key) = sort_click {
            let state = &mut self.screens.jobs;
            if state.sort == key {
                state.descending = !state.descending;
            } else {
                state.sort = key;
                state.descending = false;
            }
        }
        if let Some(job) = run {
            self.request_run(&job);
        }
        if let Some(id) = open {
            // The status page, not the editor. Clicking a job asks what it has
            // been doing; "Edit" is a button on the page that answers that.
            self.go(Route::JobDetail(id));
        }
        if let Some((action, id)) = menu {
            self.job_menu_action(action, id);
        }
        if bulk.is_some() {
            self.bulk_action(bulk);
        }
    }

    fn destination_cell(&self, ui: &mut Ui, job: &Job) {
        let t = theme::tokens(ui.ctx());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = space::XS;
            let shown = job.destination_ids.iter().take(3);
            for id in shown {
                // A copy-to destination is not doing the same work as the
                // rest: it is filled from another destination in this same
                // job rather than from the sources. The row showed both as
                // the same grey glyph, so a job with a second destination
                // looked exactly like a job with one — "there is no way of
                // seeing on a job if it has a secondary destination".
                let (icon, name, copy_of) = match self.data.destination(id) {
                    Some(d) => {
                        let source = d
                            .replicate_from
                            .and_then(|s| self.data.destination(&s))
                            .map(|s| s.name.clone());
                        (Icon::for_destination_kind(&d.kind), d.name.clone(), source)
                    }
                    None => (Icon::HardDrive, copy::state::UNKNOWN.to_string(), None),
                };
                let (rect, response) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                icon.paint(ui.painter(), rect, t.text_secondary);
                match &copy_of {
                    Some(source) => {
                        // Small and to the right, so it reads as "and a copy
                        // of that one" rather than as a second destination.
                        let (badge, _) = ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
                        Icon::Copy.paint(ui.painter(), badge, t.text_muted);
                        response.on_hover_text(copy::job_dest_copy_of(&name, source));
                    }
                    None => {
                        response.on_hover_text(name);
                    }
                }
            }
            if job.destination_ids.len() > 3 {
                widgets::text(
                    ui,
                    format!("+{}", job.destination_ids.len() - 3),
                    Type::MonoSmall,
                    t.text_muted,
                );
            }
            if job.destination_ids.is_empty() {
                widgets::text(ui, copy::state::NONE, Type::Small, t.danger.tint_text);
            }
        });
    }

    fn job_menu_action(&mut self, action: &str, id: Uuid) {
        let Some(job) = self.data.job(&id).cloned() else {
            return;
        };
        match action {
            "edit" => self.go(Route::JobEditor(id)),
            "preview" => self.request_preview(&job),
            "history" => {
                self.screens.activity.filter_job(id);
                self.go(Route::Activity);
            }
            "toggle" => self.ask(
                Intent::SaveJob(job.name.clone()),
                Request::JobSetEnabled { job: id.to_string(), enabled: !job.enabled },
            ),
            "delete" => {
                self.open_modal(Modal::Confirm(modals::delete_job_confirm(Some(&job))));
            }
            "stop" => {
                if let Some(run) = self.data.active_run_for(&id) {
                    let run_id = run.run_id;
                    self.open_modal(Modal::Confirm(modals::stop_run_confirm(run_id, &job.name)));
                }
            }
            _ => {}
        }
    }

    fn bulk_action(&mut self, action: Option<&'static str>) {
        let Some(action) = action else {
            return;
        };
        let selected = self.screens.jobs.selected.clone();
        for id in selected {
            let Some(job) = self.data.job(&id).cloned() else {
                continue;
            };
            match action {
                "run" => self.request_run(&job),
                "enable" | "disable" => self.ask(
                    Intent::SaveJob(job.name.clone()),
                    Request::JobSetEnabled { job: id.to_string(), enabled: action == "enable" },
                ),
                "delete" => self.ask(
                    Intent::DeleteJob(job.name.clone()),
                    Request::JobDelete { job: id.to_string() },
                ),
                _ => {}
            }
        }
        self.screens.jobs.selected.clear();
    }
}
