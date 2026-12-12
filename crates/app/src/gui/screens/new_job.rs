//! "What do you want to back up?" — the page every `New job` control opens
//! (`design/redesign/sections/SECTIONS_SPEC.md` §11.1, mockup S15).
//!
//! One job backs up one kind of thing, and this page is where the kind is
//! chosen. It replaced the six-step wizard: the wizard asked the same
//! questions the job editor asks, in a modal, and then handed over a job the
//! editor had to be opened on anyway. Now the choice is one page and the rest
//! is the editor itself, over a job that has not been created yet.
//!
//! # Which kinds are offered
//!
//! A kind is offered when there is something of it on this PC: folders
//! always, containers when a Docker engine was found, WSL on Windows when it
//! is installed — the rule of §2.5, read from [`App::found`]. A kind whose
//! engine is there and not running is drawn dashed, says so, and cannot be
//! chosen.
//!
//! # Where a kind continues to
//!
//! [`continues_to`] is the one place that says where `Continue` leads for
//! each kind. Read it before changing anything about the Containers and WSL
//! cards.

use egui::{Align, Id, Layout, Pos2, Rect, Sense, Ui, Vec2};
use uuid::Uuid;

use chrono::Utc;
use superbackup_core::model::{ExclusionPreset, ExclusionSet, Job, Schedule, Source, TimeOfDay};

use crate::gui::app::App;
use crate::gui::components::{self, ChoiceCard, Span};
use crate::gui::copy;
use crate::gui::copy_choosers::new_job as words;
use crate::gui::data::Data;
use crate::gui::icons::Icon;
use crate::gui::nav::{ContainersPage, Group, Route, SettingsAnchor, WslPage};
use crate::gui::sections::{self, EngineState};
use crate::gui::theme::{self, space, Type};
use crate::gui::validation;
use crate::gui::widgets::{self, Button};

// ---------------------------------------------------------------------------
// Templates: what a new job starts as
// ---------------------------------------------------------------------------

/// What a new job is filled in with. `Development` is the Dev workspace card
/// of the chooser; `Documents`, `Home`, `Blank` and `Vault` are the presets
/// inside Folders; `Keys` is made from the Credentials page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Template {
    Development,
    Documents,
    Home,
    Blank,
    /// Superbackup's own vault. See [`superbackup_core::engine::protected`].
    Vault,
    /// The SSH keys ticked on the Credentials page.
    Keys,
}

impl Template {
    pub const ALL: [Template; 6] = [
        Template::Development,
        Template::Documents,
        Template::Home,
        Template::Blank,
        Template::Vault,
        Template::Keys,
    ];

    /// What a job made from this template actually backs up.
    ///
    /// The last two are not folders, which is why they exist as templates at
    /// all: there is no path a user could type that would produce them.
    pub fn content(self) -> superbackup_core::model::JobContent {
        use superbackup_core::model::JobContent;
        match self {
            Template::Vault => JobContent::Vault,
            Template::Keys => JobContent::Keys,
            _ => JobContent::Files,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Template::Development => copy::template::DEV_TITLE,
            Template::Documents => copy::template::DOCS_TITLE,
            Template::Home => copy::template::HOME_TITLE,
            Template::Blank => copy::template::BLANK_TITLE,
            Template::Vault => copy::template::VAULT_TITLE,
            Template::Keys => copy::template::KEYS_TITLE,
        }
    }
    pub fn body(self) -> &'static str {
        match self {
            Template::Development => copy::template::DEV_BODY,
            Template::Documents => copy::template::DOCS_BODY,
            Template::Home => copy::template::HOME_BODY,
            Template::Blank => copy::template::BLANK_BODY,
            Template::Vault => copy::template::VAULT_BODY,
            Template::Keys => copy::template::KEYS_BODY,
        }
    }
    pub fn detail(self) -> &'static str {
        match self {
            Template::Development => copy::template::DEV_DETAIL,
            Template::Documents => copy::template::DOCS_DETAIL,
            Template::Home => copy::template::HOME_DETAIL,
            Template::Blank => copy::template::BLANK_DETAIL,
            Template::Vault => copy::template::VAULT_DETAIL,
            Template::Keys => copy::template::KEYS_DETAIL,
        }
    }
    pub fn default_name(self) -> &'static str {
        match self {
            Template::Development => "Development",
            Template::Documents => "Documents",
            Template::Home => "Everything",
            Template::Blank => "",
            Template::Vault => "Superbackup vault",
            Template::Keys => "SSH keys",
        }
    }

    /// The folders this template proposes, filtered to those that exist.
    pub fn sources(self) -> Vec<Source> {
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(std::path::PathBuf::from);
        let Some(home) = home else {
            return Vec::new();
        };
        let candidates: Vec<std::path::PathBuf> = match self {
            Template::Development => {
                ["dev", "workspace", "source", "repos", "Projects", "source/repos"]
                    .iter()
                    .map(|p| home.join(p))
                    .collect()
            }
            Template::Documents => ["Documents", "Desktop"].iter().map(|p| home.join(p)).collect(),
            Template::Home => vec![home.clone()],
            // Neither has folders: the payload is built at run time.
            Template::Blank | Template::Vault | Template::Keys => Vec::new(),
        };
        let existing: Vec<Source> =
            candidates.iter().filter(|p| p.exists()).map(Source::new).collect();
        match self {
            // The development template proposes the first folder that exists,
            // not every one of them.
            Template::Development => existing.into_iter().take(1).collect(),
            _ => existing,
        }
    }

    /// The exclusions this template applies. The developer templates call the
    /// model's own constructor rather than assembling a preset list here.
    pub fn exclusions(self) -> ExclusionSet {
        match self {
            Template::Development => ExclusionSet::developer_defaults(),
            Template::Documents => ExclusionSet {
                presets: vec![ExclusionPreset::OsJunk, ExclusionPreset::LogsAndTemp],
                ..ExclusionSet::default()
            },
            Template::Home => {
                let mut set = ExclusionSet::developer_defaults();
                set.presets.push(ExclusionPreset::VirtualMachineImages);
                set
            }
            Template::Blank | Template::Vault | Template::Keys => {
                ExclusionSet { presets: Vec::new(), ..ExclusionSet::default() }
            }
        }
    }

    pub fn schedule(self) -> Schedule {
        match self {
            Template::Blank => Schedule::Manual,
            // Daily and early, but not on the same minute as the file
            // templates: the vault is the thing you want written even
            // on a night when the big job is still running.
            Template::Vault | Template::Keys => {
                Schedule::Daily { times: vec![TimeOfDay { hour: 1, minute: 30 }] }
            }
            _ => Schedule::Daily { times: vec![TimeOfDay { hour: 2, minute: 0 }] },
        }
    }
}

pub(crate) fn blank_job() -> Job {
    Job {
        content: superbackup_core::model::JobContent::Files,
        containers: None,
        wsl: None,
        id: Uuid::new_v4(),
        name: String::new(),
        project_id: None,
        description: String::new(),
        sources: Vec::new(),
        destination_ids: Vec::new(),
        schedule: Schedule::Daily { times: vec![TimeOfDay { hour: 2, minute: 0 }] },
        exclusions: ExclusionSet::default(),
        retry: Default::default(),
        bandwidth: None,
        retention: None,
        enabled: true,
        timeout_minutes: None,
        hooks: Default::default(),
        continue_on_destination_error: true,
        created_at: Utc::now(),
        tags: Vec::new(),
    }
}

/// Fill `draft` in from `template`, looking on this PC for the folders it
/// proposes.
pub(crate) fn apply_template(draft: &mut Job, template: Template, data: &Data) {
    apply_template_with(draft, template, data, template.sources());
}

/// The same, with the folders handed in: the chooser has already looked, and
/// a test or a screenshot must not look at all.
pub(crate) fn apply_template_with(
    draft: &mut Job,
    template: Template,
    data: &Data,
    sources: Vec<Source>,
) {
    draft.content = template.content();
    draft.sources = sources;
    draft.exclusions = template.exclusions();
    draft.schedule = template.schedule();
    let taken: Vec<String> = data.jobs.iter().map(|j| j.name.clone()).collect();
    draft.name = if template.default_name().is_empty() {
        String::new()
    } else {
        validation::unique_name(template.default_name(), &taken)
    };
}

// ---------------------------------------------------------------------------
// Kinds
// ---------------------------------------------------------------------------

/// One kind of thing a job can back up: a card of the chooser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Folders,
    DevWorkspace,
    DockerContainers,
    DockerVolumes,
    WslDistribution,
}

impl Kind {
    /// In the order they are drawn, which is the order `Alt+1…5` counts in.
    pub const ALL: [Kind; 5] = [
        Kind::Folders,
        Kind::DevWorkspace,
        Kind::DockerContainers,
        Kind::DockerVolumes,
        Kind::WslDistribution,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Kind::Folders => words::FOLDERS,
            Kind::DevWorkspace => words::DEV,
            Kind::DockerContainers => words::CONTAINERS,
            Kind::DockerVolumes => words::VOLUMES,
            Kind::WslDistribution => words::WSL,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Kind::Folders => Icon::Folder,
            Kind::DevWorkspace => Icon::FolderCode,
            Kind::DockerContainers => Icon::Container,
            Kind::DockerVolumes => Icon::Database,
            Kind::WslDistribution => Icon::SquareTerminal,
        }
    }

    fn body(self) -> String {
        match self {
            Kind::Folders => words::FOLDERS_BODY.to_string(),
            Kind::DevWorkspace => {
                // Counted from the presets themselves, so the sentence cannot
                // drift from what the job is given.
                let patterns = ExclusionSet::developer_defaults().presets.len();
                words::dev_body(patterns.saturating_sub(3))
            }
            Kind::DockerContainers => words::CONTAINERS_BODY.to_string(),
            Kind::DockerVolumes => words::VOLUMES_BODY.to_string(),
            Kind::WslDistribution => words::WSL_BODY.to_string(),
        }
    }

    fn group(self) -> Group {
        match self {
            Kind::Folders | Kind::DevWorkspace => Group::Backup,
            Kind::DockerContainers | Kind::DockerVolumes => Group::Containers,
            Kind::WslDistribution => Group::Wsl,
        }
    }

    /// The id of this kind's card, so that a test — and the keyboard — can
    /// reach it.
    pub fn card_id(self) -> Id {
        Id::new("new-job-kind").with(self)
    }
}

/// Where `Continue` leads for a kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Continues {
    /// Into the job editor, over a new job filled in from this template.
    Editor(Template),
    /// To the section that lists what was found of this kind. That section
    /// is where its table — the picker of §11.1 — is, and today it is where
    /// the state of the engine is said in full (§13).
    Section(Route),
    /// Nowhere yet: the card is not offered, whatever was found.
    NotYet,
}

/// **The one switch for the Containers and WSL kinds.**
///
/// Backing up containers, volumes and distributions is not built: there is
/// no source type for them in the model, and no picker. So choosing one of
/// those cards must not open a form that pretends otherwise. What it does
/// instead is decided here and nowhere else:
///
/// * `Continues::Section(..)` — as shipped. The card is offered when the
///   rule of §2.5 says the kind exists on this PC, and `Continue` opens the
///   section that lists what was found. Nothing is promised that is not
///   there; the page says where `Continue` goes before it is pressed.
/// * `Continues::NotYet` — the card is not drawn at all, as though nothing
///   of the kind had been found. Change a line to this if `App::found` is
///   wired to the daemon before the pickers exist and the section screens
///   turn out to be the wrong place to land.
/// * `Continues::Editor(..)` — when the source type exists, point the kind
///   at the editor (with a template of its own) and the rest of this page
///   needs no change.
///
/// In the application as it is today `App::found` is empty, so neither group
/// is drawn and this function is reached only for the two folder kinds.
pub fn continues_to(kind: Kind) -> Continues {
    match kind {
        Kind::Folders => Continues::Editor(Template::Blank),
        Kind::DevWorkspace => Continues::Editor(Template::Development),
        Kind::DockerContainers => Continues::Section(Route::Containers(ContainersPage::Containers)),
        Kind::DockerVolumes => Continues::Section(Route::Containers(ContainersPage::Volumes)),
        Kind::WslDistribution => Continues::Section(Route::Wsl(WslPage::Distributions)),
    }
}

/// Whether a kind's card is drawn, and what its found line says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer {
    /// Drawn, and can be chosen.
    Ready(String),
    /// Drawn dashed: the kind exists here and cannot be used as things are.
    Off(String),
    /// Not drawn.
    Hidden,
}

impl Offer {
    pub fn ready(&self) -> bool {
        matches!(self, Offer::Ready(_))
    }
}

/// What was looked for on this PC for the chooser's found lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Machine {
    /// The first folder of source code that exists under the user's folder.
    pub workspace: Option<std::path::PathBuf>,
}

impl Machine {
    fn probe() -> Machine {
        Machine { workspace: Template::Development.sources().into_iter().next().map(|s| s.path) }
    }
}

pub struct State {
    pub selected: Kind,
    /// `None` until the page is first drawn in the application. A test or a
    /// screenshot sets it, so that neither ever looks at the real disk.
    pub machine: Option<Machine>,
}

impl Default for State {
    fn default() -> Self {
        State { selected: Kind::Folders, machine: None }
    }
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

/// The width of the column that previews the selected kind.
const PREVIEW_W: f32 = 340.0;
const COLUMN_GAP: f32 = 24.0;
const CARD_GAP: f32 = 12.0;

/// One cell of a group's grid.
struct Cell {
    kind: Option<Kind>,
    icon: Icon,
    title: String,
    body: String,
    found: Option<String>,
    dashed: bool,
}

impl App {
    /// Open the chooser: what every `New job` control does.
    pub fn begin_new_job(&mut self) {
        self.screens.new_job.selected = Kind::Folders;
        self.go(Route::NewJob);
    }

    /// Whether `kind` is offered on this PC, and its found line.
    pub fn new_job_offer(&self, kind: Kind) -> Offer {
        if continues_to(kind) == Continues::NotYet {
            return Offer::Hidden;
        }
        let shown = |group| {
            sections::group_shown(group, &self.sections.prefs, &self.found, sections::WSL_PLATFORM)
        };
        match kind {
            Kind::Folders => Offer::Ready(words::FOLDERS_FOUND.to_string()),
            Kind::DevWorkspace => {
                let workspace =
                    self.screens.new_job.machine.as_ref().and_then(|m| m.workspace.clone());
                Offer::Ready(match workspace {
                    Some(path) => {
                        let shown = path.to_string_lossy();
                        match self.job_covering(&path) {
                            Some(job) => words::dev_found_in_job(&shown, &job),
                            None => words::dev_found(&shown),
                        }
                    }
                    None => words::DEV_NOT_FOUND.to_string(),
                })
            }
            Kind::DockerContainers | Kind::DockerVolumes => {
                if !shown(Group::Containers) {
                    return Offer::Hidden;
                }
                let Some(docker) = &self.found.docker else {
                    return Offer::Off(words::NO_ENGINE.to_string());
                };
                match docker.state {
                    EngineState::Running if kind == Kind::DockerContainers => {
                        Offer::Ready(words::containers_found(
                            docker.containers as usize,
                            docker.running as usize,
                        ))
                    }
                    EngineState::Running => {
                        Offer::Ready(words::volumes_found(docker.volumes as usize))
                    }
                    EngineState::NotRunning => Offer::Off(words::engine_off(&docker.engine)),
                    EngineState::PermissionDenied => {
                        Offer::Off(words::engine_denied(&docker.engine))
                    }
                }
            }
            Kind::WslDistribution => {
                if !shown(Group::Wsl) {
                    return Offer::Hidden;
                }
                match &self.found.wsl {
                    Some(wsl) => Offer::Ready(words::wsl_found(
                        wsl.distributions as usize,
                        wsl.running as usize,
                    )),
                    None => Offer::Off(words::NO_WSL.to_string()),
                }
            }
        }
    }

    /// The job that already backs up `path`, by name.
    fn job_covering(&self, path: &std::path::Path) -> Option<String> {
        self.data
            .jobs
            .iter()
            .find(|job| job.sources.iter().any(|source| source.path == path))
            .map(|job| job.name.clone())
    }

    /// The kinds that can be chosen right now, in order.
    pub fn new_job_choices(&self) -> Vec<Kind> {
        Kind::ALL.into_iter().filter(|kind| self.new_job_offer(*kind).ready()).collect()
    }

    /// `Continue`: where [`continues_to`] says the selected kind leads.
    pub fn new_job_continue(&mut self) {
        let kind = self.screens.new_job.selected;
        if !self.new_job_offer(kind).ready() {
            return;
        }
        match continues_to(kind) {
            Continues::Editor(template) => {
                let sources = match template {
                    Template::Development => self
                        .screens
                        .new_job
                        .machine
                        .as_ref()
                        .and_then(|m| m.workspace.clone())
                        .map(Source::new)
                        .into_iter()
                        .collect(),
                    _ => Vec::new(),
                };
                self.begin_job_draft(template, sources);
            }
            Continues::Section(route) => self.go(route),
            Continues::NotYet => {}
        }
    }

    pub fn new_job_cancel(&mut self) {
        self.go(Route::Jobs);
    }

    /// The header: `Continue` and `Cancel`, right to left.
    pub(crate) fn new_job_actions(&mut self, ui: &mut Ui) {
        let ready = self.new_job_offer(self.screens.new_job.selected).ready();
        if Button::primary(copy::action::CONTINUE)
            .icon(Icon::ArrowRight)
            .enabled(ready)
            .show(ui)
            .clicked()
        {
            self.new_job_continue();
        }
        if Button::ghost(copy::action::CANCEL).show(ui).clicked() {
            self.new_job_cancel();
        }
    }

    /// The keys of §15.4 on this page.
    pub(crate) fn new_job_keys(&mut self, ctx: &egui::Context) {
        let choices = self.new_job_choices();
        let focused = ctx.memory(|m| m.focused());
        // Enter is the primary button — unless something else has the focus
        // and will take the key for itself.
        let on_card = focused.is_none() || Kind::ALL.iter().any(|k| Some(k.card_id()) == focused);
        let (mut pick, mut go, mut cancel) = (None, false, false);
        ctx.input(|i| {
            if i.modifiers.alt && !i.modifiers.command {
                for (index, key) in super::OPTION_KEYS.iter().enumerate() {
                    if i.key_pressed(*key) {
                        pick = choices.get(index).copied();
                    }
                }
            }
            if i.key_pressed(egui::Key::Enter) && (i.modifiers.command || on_card) {
                go = true;
            }
            if i.key_pressed(egui::Key::Escape) {
                cancel = true;
            }
        });
        if let Some(kind) = pick {
            self.screens.new_job.selected = kind;
            ctx.memory_mut(|m| m.request_focus(kind.card_id()));
        }
        if cancel {
            self.new_job_cancel();
        } else if go {
            self.new_job_continue();
        }
    }

    pub(crate) fn show_new_job(&mut self, ui: &mut Ui) {
        if self.screens.new_job.machine.is_none() {
            let machine = if self.looks_at_this_pc { Machine::probe() } else { Machine::default() };
            self.screens.new_job.machine = Some(machine);
        }
        // A selection that is no longer offered — the engine stopped, the
        // section was hidden — falls back to the kind that always is.
        if !self.new_job_offer(self.screens.new_job.selected).ready() {
            self.screens.new_job.selected = Kind::Folders;
        }

        widgets::scroll_area(ui, "new-job", |ui| {
            let t = theme::tokens(ui.ctx());
            let avail = ui.available_width();
            let beside = avail >= 2.0 * 250.0 + CARD_GAP + COLUMN_GAP + PREVIEW_W;
            let left_w = if beside { avail - COLUMN_GAP - PREVIEW_W } else { avail };

            ui.add_space(space::S);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(left_w, 0.0),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(left_w);
                        widgets::text(ui, words::HEADING, Type::Display, t.text_primary);
                        ui.add_space(space::XXS);
                        widgets::paragraph_at(
                            ui,
                            words::LEAD,
                            Type::Body,
                            t.text_secondary,
                            left_w,
                        );
                        self.new_job_groups(ui, left_w);
                    },
                );
                if beside {
                    ui.add_space(COLUMN_GAP);
                    ui.allocate_ui_with_layout(
                        Vec2::new(PREVIEW_W, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(PREVIEW_W);
                            self.new_job_preview(ui);
                        },
                    );
                }
            });
            if !beside {
                ui.add_space(space::XL);
                self.new_job_preview(ui);
            }
            ui.add_space(space::XXL);
        });
    }

    /// The groups of cards.
    fn new_job_groups(&mut self, ui: &mut Ui, width: f32) {
        let cell = |app: &App, kind: Kind| -> Option<Cell> {
            let (found, dashed) = match app.new_job_offer(kind) {
                Offer::Ready(line) => (line, false),
                Offer::Off(line) => (line, true),
                Offer::Hidden => return None,
            };
            Some(Cell {
                kind: Some(kind),
                icon: kind.icon(),
                title: kind.title().to_string(),
                body: kind.body(),
                found: Some(found),
                dashed,
            })
        };

        let mut groups: Vec<(String, Vec<Cell>)> = Vec::new();
        for group in [Group::Backup, Group::Containers, Group::Wsl] {
            let cells: Vec<Cell> = Kind::ALL
                .into_iter()
                .filter(|kind| kind.group() == group)
                .filter_map(|kind| cell(self, kind))
                .collect();
            if cells.is_empty() {
                continue;
            }
            let label = match group {
                Group::Containers => match &self.found.docker {
                    Some(docker) => words::group_containers(&docker.context),
                    None => words::GROUP_CONTAINERS.to_string(),
                },
                Group::Wsl => words::GROUP_WSL.to_string(),
                _ => words::GROUP_FILES.to_string(),
            };
            groups.push((label, cells));
        }

        // The dashed tile is always last: beside the last card when that
        // card sits alone in its row, on a row of its own when it does not.
        let columns = if width >= 2.0 * 250.0 + CARD_GAP { 2 } else { 1 };
        let not_listed = Cell {
            kind: None,
            icon: Icon::CircleHelp,
            title: words::NOT_LISTED.to_string(),
            body: String::new(),
            found: None,
            dashed: true,
        };
        let alone = columns == 2 && groups.last().is_some_and(|(_, cells)| cells.len() % 2 == 1);
        let mut trailing = None;
        if alone {
            if let Some((_, cells)) = groups.last_mut() {
                cells.push(not_listed);
            }
        } else {
            trailing = Some(not_listed);
        }

        for (label, cells) in &groups {
            ui.add_space(space::XL);
            section_label(ui, label);
            ui.add_space(space::M);
            let card_w = ((width - CARD_GAP * (columns as f32 - 1.0)) / columns as f32).floor();
            for (index, row) in cells.chunks(columns).enumerate() {
                if index > 0 {
                    ui.add_space(CARD_GAP);
                }
                self.new_job_row(ui, row, card_w);
            }
        }
        if let Some(cell) = trailing {
            ui.add_space(space::XL);
            self.new_job_row(ui, std::slice::from_ref(&cell), width);
        }
    }

    /// One row of the grid: every card as tall as the tallest.
    fn new_job_row(&mut self, ui: &mut Ui, row: &[Cell], card_w: f32) {
        let what = if sections::WSL_PLATFORM {
            words::NOT_LISTED_WHAT_WINDOWS
        } else {
            words::NOT_LISTED_WHAT
        };
        let not_listed: Vec<Span<'static>> = vec![
            Span::Text(words::NOT_LISTED_A),
            Span::Text(what),
            Span::Text(words::NOT_LISTED_B),
            Span::Link(words::NOT_LISTED_SETTINGS),
            Span::Text(words::NOT_LISTED_C),
            Span::Link(words::NOT_LISTED_COPY),
            Span::Text(words::NOT_LISTED_D),
        ];
        let selected = self.screens.new_job.selected;
        let build = |cell| build_card(cell, selected, &not_listed);

        let height = row.iter().map(|cell| build(cell).height(ui, card_w)).fold(0.0_f32, f32::max);
        let mut pick: Option<Kind> = None;
        let mut go = false;
        let mut link: Option<usize> = None;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = CARD_GAP;
            for cell in row {
                let id = match cell.kind {
                    Some(kind) => kind.card_id(),
                    None => Id::new("new-job-not-listed"),
                };
                let shown = build(cell).show(ui, id, Vec2::new(card_w, height));
                match cell.kind {
                    Some(kind) if !cell.dashed => {
                        if shown.response.clicked() {
                            pick = Some(kind);
                        }
                        if shown.response.double_clicked() {
                            pick = Some(kind);
                            go = true;
                        }
                    }
                    Some(_) => {}
                    None => link = link.or(shown.link),
                }
            }
        });
        if let Some(kind) = pick {
            self.screens.new_job.selected = kind;
        }
        if go {
            self.new_job_continue();
        }
        match link {
            Some(0) => self.go_setting(SettingsAnchor::ShowContainers),
            Some(_) => self.go(Route::Jobs),
            None => {}
        }
    }

    /// The right column: the selected kind, what happens after Continue, and
    /// what was found of it.
    fn new_job_preview(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let kind = self.screens.new_job.selected;
        let continues = continues_to(kind);

        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::M;
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                kind.icon().paint(ui.painter(), rect, t.accent);
                widgets::text(ui, kind.title(), Type::H3, t.text_primary);
            });
            ui.add_space(space::S);
            match &continues {
                Continues::Editor(template) => {
                    widgets::text(ui, words::AFTER, Type::Small, t.text_secondary);
                    ui.add_space(space::M);
                    let steps = match template {
                        Template::Development => words::DEV_STEPS,
                        _ => words::FOLDERS_STEPS,
                    };
                    for (index, (title, body)) in steps.iter().enumerate() {
                        if index > 0 {
                            ui.add_space(space::M);
                        }
                        numbered_step(ui, index + 1, title, body);
                    }
                }
                Continues::Section(route) => {
                    let section = match route {
                        Route::Containers(ContainersPage::Volumes) => words::SECTION_VOLUMES,
                        Route::Containers(_) => words::SECTION_CONTAINERS,
                        _ => words::SECTION_WSL,
                    };
                    let width = ui.available_width();
                    widgets::paragraph_at(
                        ui,
                        words::opens(section),
                        Type::Small,
                        t.text_secondary,
                        width,
                    );
                }
                Continues::NotYet => {}
            }
        });

        // What was found of this kind.
        let mut rows: Vec<(Icon, String, String, bool)> = Vec::new();
        let (title, count) = match kind {
            Kind::Folders => return,
            Kind::DevWorkspace => {
                let workspace =
                    self.screens.new_job.machine.as_ref().and_then(|m| m.workspace.clone());
                match workspace {
                    Some(path) => {
                        let (note, amber) = match self.job_covering(&path) {
                            Some(job) => (words::in_job(&job), false),
                            None => (words::IN_NO_JOB.to_string(), true),
                        };
                        rows.push((
                            Icon::FolderCode,
                            path.to_string_lossy().into_owned(),
                            note,
                            amber,
                        ));
                    }
                    None => rows.push((
                        Icon::FolderCode,
                        words::ROW_SOURCE_FOLDER.to_string(),
                        words::NOT_FOUND.to_string(),
                        false,
                    )),
                }
                (words::FOUND_HERE.to_string(), String::new())
            }
            Kind::DockerContainers | Kind::DockerVolumes => {
                let Some(docker) = &self.found.docker else { return };
                if kind == Kind::DockerContainers {
                    rows.push((
                        Icon::Container,
                        words::ROW_CONTAINERS.to_string(),
                        words::count_running(docker.running as usize),
                        false,
                    ));
                    rows.push((
                        Icon::Layers,
                        words::ROW_COMPOSE.to_string(),
                        docker.compose.to_string(),
                        false,
                    ));
                    (
                        words::found_on(&docker.context),
                        words::count_containers(docker.containers as usize),
                    )
                } else {
                    rows.push((
                        Icon::Database,
                        words::ROW_VOLUMES.to_string(),
                        words::IN_NO_JOB.to_string(),
                        docker.volumes > 0,
                    ));
                    (
                        words::found_on(&docker.context),
                        words::count_volumes(docker.volumes as usize),
                    )
                }
            }
            Kind::WslDistribution => {
                let Some(wsl) = &self.found.wsl else { return };
                rows.push((
                    Icon::SquareTerminal,
                    words::ROW_DISTRIBUTIONS.to_string(),
                    words::count_running(wsl.running as usize),
                    false,
                ));
                if !wsl.managed.is_empty() {
                    rows.push((
                        Icon::Container,
                        words::ROW_MANAGED.to_string(),
                        wsl.managed.join(", "),
                        false,
                    ));
                }
                (
                    words::FOUND_WSL.to_string(),
                    words::count_distributions(wsl.distributions as usize),
                )
            }
        };

        ui.add_space(space::L);
        widgets::card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                widgets::text(ui, title, Type::H3, t.text_primary);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    widgets::text(ui, count, Type::Small, t.text_muted);
                });
            });
            ui.add_space(space::S);
            for (icon, name, note, amber) in rows {
                let width = ui.available_width();
                let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 26.0), Sense::hover());
                icon.paint(
                    ui.painter(),
                    Rect::from_min_size(
                        Pos2::new(rect.left(), rect.center().y - 6.5),
                        Vec2::splat(13.0),
                    ),
                    t.text_secondary,
                );
                let colour = if amber { t.warning.tint_text } else { t.text_muted };
                let note_g = widgets::galley(ui, &note, Type::Small, colour);
                let note_w = note_g.size().x.min(width * 0.5);
                let note_h = note_g.size().y;
                ui.painter().galley(
                    Pos2::new(rect.right() - note_w, rect.center().y - note_h / 2.0),
                    note_g,
                    colour,
                );
                let name_w = (width - 21.0 - note_w - 8.0).max(40.0);
                let shown = widgets::elide_to_width(ui, &name, Type::Small, name_w, true);
                let name_g = widgets::galley(ui, shown, Type::Small, t.text_primary);
                let name_h = name_g.size().y;
                ui.painter().galley(
                    Pos2::new(rect.left() + 21.0, rect.center().y - name_h / 2.0),
                    name_g,
                    t.text_primary,
                );
            }
        });
    }
}

/// The card of one cell.
fn build_card<'a>(cell: &'a Cell, selected: Kind, not_listed: &[Span<'static>]) -> ChoiceCard<'a> {
    match cell.kind {
        Some(kind) => {
            let mut card = ChoiceCard::new(cell.icon, &cell.title, &cell.body)
                .selected(!cell.dashed && kind == selected)
                .dashed(cell.dashed);
            if let Some(found) = &cell.found {
                card = card.found(found);
            }
            card
        }
        None => ChoiceCard::new(cell.icon, &cell.title, "").quiet().spans(not_listed.to_vec()),
    }
}

/// A group's label: small capitals in the muted colour.
pub(crate) fn section_label(ui: &mut Ui, label: &str) {
    let t = theme::tokens(ui.ctx());
    let galley = components::caps(ui, label, t.text_muted);
    let (rect, response) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.min, galley, t.text_muted);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, label));
}

/// One numbered step of "What happens after Continue".
fn numbered_step(ui: &mut Ui, number: usize, title: &str, body: &str) {
    let t = theme::tokens(ui.ctx());
    let width = ui.available_width();
    let text_w = (width - 18.0 - 10.0).max(60.0);
    let title_g = widgets::galley_wrapped(ui, title, Type::Body, t.text_primary, text_w);
    let body_g = widgets::galley_wrapped(ui, body, Type::Small, t.text_muted, text_w);
    let height = title_g.size().y + body_g.size().y;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    components::step_disc(ui, Pos2::new(rect.left() + 9.0, rect.top() + 10.0), number, false);
    let x = rect.left() + 18.0 + 10.0;
    let title_h = title_g.size().y;
    ui.painter().galley(Pos2::new(x, rect.top()), title_g, t.text_primary);
    ui.painter().galley(Pos2::new(x, rect.top() + title_h), body_g, t.text_muted);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::WidgetType::Label,
            true,
            format!("{number}. {title}. {body}"),
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_folder_kinds_continue_into_the_editor() {
        assert_eq!(continues_to(Kind::Folders), Continues::Editor(Template::Blank));
        assert_eq!(continues_to(Kind::DevWorkspace), Continues::Editor(Template::Development));
    }

    /// A kind that is not a folder must never claim the job editor until a
    /// source type exists for it: that would be a form that saves a job which
    /// backs up nothing of what the card promised.
    #[test]
    fn no_container_or_wsl_kind_opens_the_job_editor() {
        for kind in [Kind::DockerContainers, Kind::DockerVolumes, Kind::WslDistribution] {
            assert!(
                !matches!(continues_to(kind), Continues::Editor(_)),
                "{kind:?} opens the editor, and there is no source type behind it"
            );
        }
    }

    #[test]
    fn the_development_template_is_the_developer_exclusions() {
        let set = Template::Development.exclusions();
        assert_eq!(set.presets, ExclusionSet::developer_defaults().presets);
        assert!(Template::Blank.exclusions().presets.is_empty());
    }

    #[test]
    fn a_blank_job_is_daily_at_two_and_enabled() {
        let job = blank_job();
        assert!(job.enabled);
        assert_eq!(job.schedule, Schedule::Daily { times: vec![TimeOfDay { hour: 2, minute: 0 }] });
        assert!(job.continue_on_destination_error);
    }
}
