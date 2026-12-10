//! "Where should backups go?" — the page every `New destination` control
//! opens (`design/redesign/sections/SECTIONS_SPEC.md` §12, mockup S17).
//!
//! The kinds are rows rather than a grid because each needs a sentence about
//! what has to be in hand first, and rows keep those sentences aligned and
//! comparable. `Continue` opens the editor that already existed for the kind,
//! over a new destination of that kind; nothing about those editors changes
//! here except that the kind is no longer chosen inside them.
//!
//! One row is not in the mockup: the plain copy (a mirror). It is a kind the
//! application has, the only one that is not encrypted, and a chooser that
//! left it out would have removed it. It is last, and says what it is.

use egui::{Align, Color32, Id, Layout, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use uuid::Uuid;

use superbackup_core::model::{Destination, DestinationKind, S3Flavour};

use crate::gui::app::App;
use crate::gui::components::{ChoiceChip, ChoiceRow, FoundTone};
use crate::gui::copy;
use crate::gui::copy_choosers::new_destination as words;
use crate::gui::format;
use crate::gui::icons::Icon;
use crate::gui::nav::Route;
use crate::gui::screens::new_job::section_label;
use crate::gui::theme::{self, radius, space, Type};
use crate::gui::widgets::{self, Button};

/// One kind of destination: a row of the chooser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Local,
    OneDrive,
    Google,
    S3,
    /// A second copy of a destination that already exists.
    Copy,
    /// A plain copy of the files: not encrypted, no history.
    Mirror,
}

impl Kind {
    /// In the order they are drawn, which is the order `Alt+1…` counts in.
    pub const ALL: [Kind; 6] =
        [Kind::Local, Kind::OneDrive, Kind::Google, Kind::S3, Kind::Copy, Kind::Mirror];

    /// The id of this kind's row.
    pub fn row_id(self) -> Id {
        Id::new("new-destination-kind").with(self)
    }

    /// The editor's own number for the kind
    /// ([`destinations::KIND_CHOICES`](super::destinations::KIND_CHOICES)).
    fn editor_index(self) -> usize {
        match self {
            Kind::Local | Kind::Copy => 0,
            Kind::OneDrive => 1,
            Kind::S3 => 2,
            Kind::Mirror => 3,
            Kind::Google => 4,
        }
    }
}

/// The S3 presets, in the order of the chips. The last is "Other…".
pub const S3_PRESETS: [(S3Flavour, &str); 7] = [
    (S3Flavour::Storj, "StorJ"),
    (S3Flavour::BackblazeB2, "Backblaze B2"),
    (S3Flavour::AwsS3, "AWS S3"),
    (S3Flavour::Wasabi, "Wasabi"),
    (S3Flavour::Cloudflare, "Cloudflare R2"),
    (S3Flavour::MinIo, "MinIO"),
    (S3Flavour::Other, words::S3_OTHER),
];

/// A disk a folder could go on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// `D:` on Windows; the folder itself elsewhere.
    pub label: String,
    /// `None` when it is not there right now.
    pub free: Option<u64>,
}

/// What was looked for on this PC for the found lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Machine {
    pub drives: Vec<Drive>,
    /// The OneDrive folder, and how much room it has.
    pub onedrive: Option<(std::path::PathBuf, Option<u64>)>,
}

impl Machine {
    /// Look. The disks are the one the user's folder is on and the ones the
    /// existing destinations use — not every letter there is, which on
    /// Windows would wake drives that have nothing to do with this.
    fn probe(destinations: &[Destination]) -> Machine {
        let mut roots: Vec<std::path::PathBuf> = Vec::new();
        let home = std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(std::path::PathBuf::from);
        let folders =
            home.iter().cloned().chain(destinations.iter().filter_map(|d| match &d.kind {
                DestinationKind::LocalRepository { path }
                | DestinationKind::LocalMirror { path } => Some(path.clone()),
                _ => None,
            }));
        for folder in folders {
            let root = drive_root(&folder);
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
        let drives = roots
            .into_iter()
            .map(|root| Drive {
                label: drive_label(&root),
                free: root
                    .exists()
                    .then(|| superbackup_core::platform::disk_space(&root))
                    .flatten()
                    .map(|(free, _)| free),
            })
            .collect();
        let onedrive = superbackup_core::platform::onedrive::detect().into_iter().next().map(|a| {
            let free = superbackup_core::platform::disk_space(&a.path).map(|(free, _)| free);
            (a.path, free)
        });
        Machine { drives, onedrive }
    }
}

/// The disk a folder is on: `D:\` on Windows, `/` elsewhere.
fn drive_root(path: &std::path::Path) -> std::path::PathBuf {
    let mut root = std::path::PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::Prefix(_) | std::path::Component::RootDir => {
                root.push(component.as_os_str())
            }
            _ => break,
        }
    }
    if root.as_os_str().is_empty() {
        path.to_path_buf()
    } else {
        root
    }
}

fn drive_label(root: &std::path::Path) -> String {
    let shown = root.to_string_lossy();
    let trimmed = shown.trim_end_matches(['\\', '/']);
    if trimmed.is_empty() {
        shown.into_owned()
    } else {
        trimmed.to_string()
    }
}

pub struct State {
    pub selected: Kind,
    /// Google Drive by the Drive app's folder rather than by signing in.
    pub google_app_folder: bool,
    /// The S3 preset chip that is lit: an index into [`S3_PRESETS`].
    pub s3_preset: Option<usize>,
    /// The destination lit in the "copy of another" row.
    pub copy_source: Option<Uuid>,
    /// Set once a source has been chosen: the next destination made is a
    /// copy of it.
    pub copy_of: Option<Uuid>,
    /// `None` until the page is drawn in the application; a test or a
    /// screenshot sets it, and then nothing looks at the real disk.
    pub machine: Option<Machine>,
    /// The machine was handed in, and is kept between visits.
    pub fixed: bool,
}

impl Default for State {
    fn default() -> Self {
        State {
            selected: Kind::Local,
            google_app_folder: false,
            s3_preset: None,
            copy_source: None,
            copy_of: None,
            machine: None,
            fixed: false,
        }
    }
}

impl State {
    /// Use these facts about the PC instead of looking.
    pub fn with_machine(&mut self, machine: Machine) {
        self.machine = Some(machine);
        self.fixed = true;
    }
}

/// One row, as it will be drawn.
struct Row {
    kind: Kind,
    icon: Icon,
    title: &'static str,
    body: &'static str,
    before: &'static str,
    chips: Vec<(String, bool)>,
    found: Option<(String, FoundTone)>,
    dashed: bool,
}

/// The width of the column that says what there already is.
const HAVE_W: f32 = 316.0;
const COLUMN_GAP: f32 = 24.0;
const LABEL_W: f32 = 132.0;

impl App {
    /// The destinations a second copy can be made of: repositories.
    fn copy_candidates(&self) -> Vec<(Uuid, String)> {
        self.data
            .destinations
            .iter()
            .filter(|d| d.kind.is_repository())
            .map(|d| (d.id, d.name.clone()))
            .collect()
    }

    /// Whether a kind can be chosen as things are.
    pub fn new_destination_offered(&self, kind: Kind) -> bool {
        let copying = self.screens.new_destination.copy_of.is_some();
        match kind {
            // A copy needs something to copy, and is not itself copied to a
            // mirror: a mirror holds files, not a repository.
            Kind::Copy => !copying && !self.copy_candidates().is_empty(),
            Kind::Mirror => !copying,
            _ => true,
        }
    }

    fn new_destination_rows(&self) -> Vec<(&'static str, &'static str, Vec<Row>)> {
        let state = &self.screens.new_destination;
        let machine = state.machine.clone().unwrap_or_default();
        let destinations = &self.data.destinations;

        // -- a folder ---------------------------------------------------------
        let drives: Vec<String> = machine
            .drives
            .iter()
            .map(|drive| match drive.free {
                Some(free) => words::drive_free(&drive.label, &format::bytes(free)),
                None => format!("{} is not connected", drive.label),
            })
            .collect();
        let local = Row {
            kind: Kind::Local,
            icon: Icon::HardDrive,
            title: words::LOCAL,
            body: words::LOCAL_BODY,
            before: words::LOCAL_BEFORE,
            chips: Vec::new(),
            found: (!drives.is_empty()).then(|| (drives.join(" · "), FoundTone::Info)),
            dashed: false,
        };

        // -- OneDrive ---------------------------------------------------------
        let has_onedrive =
            destinations.iter().any(|d| matches!(d.kind, DestinationKind::OneDrive { .. }));
        let onedrive_found = match &machine.onedrive {
            Some((path, free)) => {
                let mut parts = vec![words::onedrive_found(&path.to_string_lossy())];
                if let Some(free) = free {
                    parts.push(words::free(&format::bytes(*free)));
                }
                if has_onedrive {
                    parts.push(words::ALREADY_A_DESTINATION.to_string());
                }
                (parts.join(" · "), FoundTone::Ready)
            }
            None => (words::ONEDRIVE_NOT_FOUND.to_string(), FoundTone::Info),
        };
        let onedrive = Row {
            kind: Kind::OneDrive,
            icon: Icon::Cloud,
            title: words::ONEDRIVE,
            body: words::ONEDRIVE_BODY,
            before: words::ONEDRIVE_BEFORE,
            chips: Vec::new(),
            found: Some(onedrive_found),
            dashed: false,
        };

        // -- Google Drive -----------------------------------------------------
        let mounts = self.screens.destination_editor.gdrive.as_deref().unwrap_or_default().to_vec();
        let accounts = self.data.providers.iter().filter(|p| p.kind.is_google()).count();
        let google_found = match (mounts.first(), accounts) {
            (Some(mount), _) => {
                (words::google_app_found(&mount.path.to_string_lossy()), FoundTone::Ready)
            }
            (None, 0) => (words::GOOGLE_APP_NOT_FOUND.to_string(), FoundTone::Info),
            (None, n) => (words::google_account_saved(n), FoundTone::Ready),
        };
        let google = Row {
            kind: Kind::Google,
            icon: Icon::CloudUpload,
            title: words::GOOGLE,
            body: words::GOOGLE_BODY,
            before: words::GOOGLE_BEFORE,
            chips: vec![
                (words::GOOGLE_SIGN_IN.to_string(), !state.google_app_folder),
                (words::GOOGLE_APP_FOLDER.to_string(), state.google_app_folder),
            ],
            found: Some(google_found),
            dashed: false,
        };

        // -- S3 ---------------------------------------------------------------
        let saved: Vec<&superbackup_core::model::StorageProvider> =
            self.data.providers.iter().filter(|p| p.s3().is_some()).collect();
        let s3_found = match saved.as_slice() {
            [] => (words::S3_NONE_SAVED.to_string(), FoundTone::Info),
            [one] => {
                let used =
                    destinations.iter().filter(|d| d.kind.provider_id() == Some(&one.id)).count();
                (words::s3_saved(&one.name, used), FoundTone::Ready)
            }
            many => (words::s3_saved_many(many.len()), FoundTone::Ready),
        };
        let lit = self.s3_preset();
        let s3 = Row {
            kind: Kind::S3,
            icon: Icon::Database,
            title: words::S3,
            body: words::S3_BODY,
            before: words::S3_BEFORE,
            chips: S3_PRESETS
                .iter()
                .enumerate()
                .map(|(index, (_, label))| (label.to_string(), lit == Some(index)))
                .collect(),
            found: Some(s3_found),
            dashed: false,
        };

        // -- a copy of another ------------------------------------------------
        let candidates = self.copy_candidates();
        let source = self.copy_source();
        let copy_row = Row {
            kind: Kind::Copy,
            icon: Icon::CopyCheck,
            title: words::COPY,
            body: words::COPY_BODY,
            before: words::COPY_BEFORE,
            chips: candidates
                .iter()
                .map(|(id, name)| (name.clone(), Some(*id) == source))
                .collect(),
            found: Some(if candidates.is_empty() {
                (words::COPY_NONE.to_string(), FoundTone::Info)
            } else {
                let names: Vec<&str> = candidates.iter().map(|(_, name)| name.as_str()).collect();
                (words::copy_have(&names.join(", "), names.len()), FoundTone::Info)
            }),
            dashed: !self.new_destination_offered(Kind::Copy),
        };

        // -- a plain copy -----------------------------------------------------
        let mirror = Row {
            kind: Kind::Mirror,
            icon: Icon::FolderSync,
            title: words::MIRROR,
            body: words::MIRROR_BODY,
            before: words::MIRROR_BEFORE,
            chips: Vec::new(),
            found: Some((words::MIRROR_WARNING.to_string(), FoundTone::Missing)),
            dashed: !self.new_destination_offered(Kind::Mirror),
        };

        vec![
            (words::GROUP_PC, words::GROUP_PC_TAG, vec![local]),
            (words::GROUP_CLOUD, words::GROUP_CLOUD_TAG, vec![onedrive, google]),
            (words::GROUP_OBJECT, words::GROUP_OBJECT_TAG, vec![s3]),
            (words::GROUP_SECOND, words::GROUP_SECOND_TAG, vec![copy_row, mirror]),
        ]
    }

    /// The S3 chip that is lit: the one chosen, or the one a saved provider
    /// already answers to.
    fn s3_preset(&self) -> Option<usize> {
        self.screens.new_destination.s3_preset.or_else(|| {
            let flavour = self.data.providers.iter().find_map(|p| p.s3().map(|s| s.flavour))?;
            S3_PRESETS.iter().position(|(preset, _)| *preset == flavour)
        })
    }

    /// The destination lit in the copy row: the one chosen, or the first.
    fn copy_source(&self) -> Option<Uuid> {
        let candidates = self.copy_candidates();
        self.screens
            .new_destination
            .copy_source
            .filter(|id| candidates.iter().any(|(candidate, _)| candidate == id))
            .or_else(|| candidates.first().map(|(id, _)| *id))
    }

    /// `Continue`: the editor for the selected kind, over a new destination.
    pub fn new_destination_continue(&mut self) {
        let kind = self.screens.new_destination.selected;
        if !self.new_destination_offered(kind) {
            return;
        }
        if kind == Kind::Copy {
            // The first half of a copy: what it is a copy of. The second
            // half is this page again, for where the copy goes.
            self.screens.new_destination.copy_of = self.copy_source();
            self.screens.new_destination.selected = Kind::Local;
            return;
        }
        let replicate_from = self.screens.new_destination.copy_of.take();
        let slug = self.data.machine_slug().to_string();

        let mut path = std::path::PathBuf::new();
        let mut index = kind.editor_index();
        let mut provider = self.data.providers.iter().find(|p| p.s3().is_some()).map(|p| p.id);
        let mut new_provider: Option<S3Flavour> = None;
        let mut google_setup = false;
        match kind {
            Kind::Google => {
                let mount = self
                    .screens
                    .destination_editor
                    .gdrive
                    .as_deref()
                    .and_then(|mounts| mounts.first())
                    .map(|mount| mount.suggested_repository_root());
                match (self.screens.new_destination.google_app_folder, mount) {
                    // The Drive app's folder is an ordinary folder, so the
                    // destination is an ordinary local repository inside it.
                    (true, Some(root)) => {
                        path = root;
                        index = Kind::Local.editor_index();
                    }
                    // No Drive app here: the editor's own chooser says so.
                    (true, None) => {}
                    (false, _) => {
                        // With no account saved there is nothing to choose
                        // between: signing in is the next thing.
                        google_setup = !self.data.providers.iter().any(|p| p.kind.is_google());
                    }
                }
            }
            Kind::S3 => {
                if let Some((flavour, _)) =
                    self.screens.new_destination.s3_preset.and_then(|i| S3_PRESETS.get(i))
                {
                    let saved = self
                        .data
                        .providers
                        .iter()
                        .find(|p| p.s3().is_some_and(|s| s.flavour == *flavour))
                        .map(|p| p.id);
                    match saved {
                        Some(id) => provider = Some(id),
                        // A preset nobody has saved a key for: the provider
                        // is made on the way, and the destination waits.
                        None => {
                            provider = None;
                            new_provider = Some(*flavour);
                        }
                    }
                }
            }
            _ => {}
        }

        self.screens.destination_editor.begin(index, path, provider, replicate_from, &slug);
        self.go(Route::DestinationDraft);
        if google_setup {
            self.begin_google_setup();
        } else if let Some(flavour) = new_provider {
            self.screens.destination_editor.awaiting_new_provider = true;
            self.screens.provider_editor.begin(flavour);
            self.go(Route::NewProvider);
        }
    }

    pub fn new_destination_cancel(&mut self) {
        self.screens.new_destination.copy_of = None;
        let next = self.after_destination_errand();
        self.go(next);
    }

    /// The header: `Continue` and `Cancel`, right to left.
    pub(crate) fn new_destination_actions(&mut self, ui: &mut Ui) {
        let ready = self.new_destination_offered(self.screens.new_destination.selected);
        if Button::primary(copy::action::CONTINUE)
            .icon(Icon::ArrowRight)
            .enabled(ready)
            .show(ui)
            .clicked()
        {
            self.new_destination_continue();
        }
        if Button::ghost(copy::action::CANCEL).show(ui).clicked() {
            self.new_destination_cancel();
        }
    }

    /// The keys of §15.4 on this page.
    pub(crate) fn new_destination_keys(&mut self, ctx: &egui::Context) {
        let focused = ctx.memory(|m| m.focused());
        let on_row = focused.is_none() || Kind::ALL.iter().any(|k| Some(k.row_id()) == focused);
        let (mut pick, mut go, mut cancel) = (None, false, false);
        ctx.input(|i| {
            if i.modifiers.alt && !i.modifiers.command {
                for (index, key) in super::OPTION_KEYS.iter().enumerate() {
                    if i.key_pressed(*key) {
                        pick = Kind::ALL.get(index).copied();
                    }
                }
            }
            if i.key_pressed(egui::Key::Enter) && (i.modifiers.command || on_row) {
                go = true;
            }
            if i.key_pressed(egui::Key::Escape) {
                cancel = true;
            }
        });
        if let Some(kind) = pick.filter(|kind| self.new_destination_offered(*kind)) {
            self.screens.new_destination.selected = kind;
            ctx.memory_mut(|m| m.request_focus(kind.row_id()));
        }
        if cancel {
            self.new_destination_cancel();
        } else if go {
            self.new_destination_continue();
        }
    }

    /// Called once a frame: what was found on this PC is looked for again on
    /// the next visit, because free space is not a fact that keeps.
    pub(crate) fn sync_new_destination(&mut self) {
        let state = &mut self.screens.new_destination;
        if !state.fixed && !matches!(self.nav.current(), Route::NewDestination) {
            state.machine = None;
        }
    }

    pub(crate) fn show_new_destination(&mut self, ui: &mut Ui) {
        if self.screens.new_destination.machine.is_none() {
            let looks = self.looks_at_this_pc;
            let machine =
                if looks { Machine::probe(&self.data.destinations) } else { Machine::default() };
            self.screens.new_destination.machine = Some(machine);
            if looks {
                self.screens
                    .destination_editor
                    .gdrive
                    .get_or_insert_with(superbackup_core::platform::gdrive::detect);
            }
        }
        if !self.new_destination_offered(self.screens.new_destination.selected) {
            self.screens.new_destination.selected = Kind::Local;
        }
        // A source that has gone is not a source.
        if let Some(source) = self.screens.new_destination.copy_of {
            if self.data.destination(&source).is_none() {
                self.screens.new_destination.copy_of = None;
            }
        }

        widgets::scroll_area(ui, "new-destination", |ui| {
            let t = theme::tokens(ui.ctx());
            let avail = ui.available_width();
            let beside = avail >= LABEL_W + 16.0 + 400.0 + COLUMN_GAP + HAVE_W;
            let left_w = if beside { avail - COLUMN_GAP - HAVE_W } else { avail };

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
                        self.new_destination_copying(ui);
                        self.new_destination_groups(ui, left_w);
                    },
                );
                if beside {
                    ui.add_space(COLUMN_GAP);
                    ui.allocate_ui_with_layout(
                        Vec2::new(HAVE_W, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(HAVE_W);
                            self.new_destination_have(ui);
                        },
                    );
                }
            });
            if !beside {
                ui.add_space(space::XL);
                self.new_destination_have(ui);
            }
            ui.add_space(space::XXL);
        });
    }

    /// The second half of a copy: says what the next destination will be a
    /// copy of, and lets go of it.
    fn new_destination_copying(&mut self, ui: &mut Ui) {
        let Some(source) = self.screens.new_destination.copy_of else {
            return;
        };
        let name = self.data.destination_name(&source);
        let mut stop = false;
        ui.add_space(space::L);
        widgets::banner(
            ui,
            widgets::BannerKind::Info,
            &words::copy_banner(&name),
            Some(words::COPY_TO),
            |ui| {
                if Button::secondary(words::COPY_CANCEL).compact().show(ui).clicked() {
                    stop = true;
                }
            },
        );
        if stop {
            self.screens.new_destination.copy_of = None;
        }
    }

    fn new_destination_groups(&mut self, ui: &mut Ui, width: f32) {
        let t = theme::tokens(ui.ctx());
        let groups = self.new_destination_rows();
        let selected = self.screens.new_destination.selected;
        // The label beside the rows where there is room, above them where
        // there is not.
        let beside = width >= LABEL_W + 16.0 + 400.0;
        let rows_w = if beside { width - LABEL_W - 16.0 } else { width };

        let mut pick: Option<Kind> = None;
        let mut go = false;
        let mut chip: Option<(Kind, usize)> = None;

        for (label, tagline, rows) in &groups {
            ui.add_space(14.0);
            let mut draw_rows = |ui: &mut Ui| {
                ui.set_width(rows_w);
                ui.spacing_mut().item_spacing.y = 8.0;
                for row in rows {
                    let chips: Vec<ChoiceChip> = row
                        .chips
                        .iter()
                        .map(|(label, selected)| ChoiceChip { label, selected: *selected })
                        .collect();
                    let mut shown = ChoiceRow::new(row.icon, row.title, row.body)
                        .chips(&chips)
                        .before(words::BEFORE, row.before)
                        .selected(!row.dashed && row.kind == selected)
                        .dashed(row.dashed);
                    if let Some((line, tone)) = &row.found {
                        shown = shown.found(line, *tone);
                    }
                    let out = shown.show(ui, row.kind.row_id());
                    if row.dashed {
                        continue;
                    }
                    if out.response.clicked() {
                        pick = Some(row.kind);
                    }
                    if out.response.double_clicked() {
                        pick = Some(row.kind);
                        go = true;
                    }
                    if let Some(index) = out.chip {
                        chip = Some((row.kind, index));
                    }
                }
            };
            if beside {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.allocate_ui_with_layout(
                        Vec2::new(LABEL_W, 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            ui.set_width(LABEL_W);
                            ui.add_space(12.0);
                            section_label(ui, label);
                            ui.add_space(3.0);
                            widgets::paragraph_at(ui, *tagline, Type::Small, t.text_muted, LABEL_W);
                        },
                    );
                    ui.add_space(16.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(rows_w, 0.0),
                        Layout::top_down(Align::Min),
                        &mut draw_rows,
                    );
                });
            } else {
                section_label(ui, label);
                ui.add_space(3.0);
                widgets::paragraph_at(ui, *tagline, Type::Small, t.text_muted, width);
                ui.add_space(space::M);
                ui.allocate_ui_with_layout(
                    Vec2::new(rows_w, 0.0),
                    Layout::top_down(Align::Min),
                    &mut draw_rows,
                );
            }
        }

        let state = &mut self.screens.new_destination;
        // A chip is a choice inside its row, so it picks the row too.
        if let Some((kind, index)) = chip {
            pick = Some(kind);
            match kind {
                Kind::Google => state.google_app_folder = index == 1,
                Kind::S3 => state.s3_preset = Some(index),
                Kind::Copy => {
                    let candidates: Vec<Uuid> = self
                        .data
                        .destinations
                        .iter()
                        .filter(|d| d.kind.is_repository())
                        .map(|d| d.id)
                        .collect();
                    state.copy_source = candidates.get(index).copied();
                }
                _ => {}
            }
        }
        if let Some(kind) = pick {
            state.selected = kind;
        }
        if go {
            self.new_destination_continue();
        }
    }

    /// The right column: what there already is, and one piece of advice.
    fn new_destination_have(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let destinations = self.data.destinations.clone();
        let machine = self.screens.new_destination.machine.clone().unwrap_or_default();

        egui::Frame::new()
            .fill(t.bg_surface)
            .stroke(Stroke::new(1.0_f32, t.border_subtle))
            .corner_radius(radius::CARD)
            .inner_margin(egui::Margin { left: 16, right: 16, top: 14, bottom: 6 })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.horizontal(|ui| {
                    widgets::text(ui, words::HAVE, Type::H3, t.text_primary);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        widgets::count_pill(ui, &destinations.len().to_string());
                    });
                });
                ui.add_space(space::M);
                if destinations.is_empty() {
                    let width = ui.available_width();
                    widgets::paragraph_at(ui, words::HAVE_NONE, Type::Small, t.text_muted, width);
                    ui.add_space(space::M);
                }
                for destination in &destinations {
                    let kind = match &destination.kind {
                        DestinationKind::LocalRepository { .. } => words::KIND_PC,
                        DestinationKind::LocalMirror { .. } => words::KIND_MIRROR,
                        DestinationKind::OneDrive { .. } | DestinationKind::GoogleDrive { .. } => {
                            words::KIND_CLOUD
                        }
                        DestinationKind::S3 { .. } => words::KIND_OBJECT,
                    };
                    let detail = match (&destination.replicate_from, &destination.kind) {
                        (Some(source), _) => {
                            Some(words::copy_of(&self.data.destination_name(source)))
                        }
                        (None, DestinationKind::OneDrive { .. }) => machine
                            .onedrive
                            .as_ref()
                            .and_then(|(_, free)| *free)
                            .map(|free| words::free(&format::bytes(free))),
                        (None, kind) => kind.local_path().and_then(|path| {
                            let label = drive_label(&drive_root(path));
                            machine
                                .drives
                                .iter()
                                .find(|drive| drive.label == label)
                                .and_then(|drive| drive.free)
                                .map(|free| words::free(&format::bytes(free)))
                        }),
                    };
                    let line = match detail {
                        Some(detail) => format!("{kind} · {detail}"),
                        None => kind.to_string(),
                    };
                    let (state, colour, icon) = if !destination.enabled {
                        (words::OFF, t.text_muted, None)
                    } else if destination.last_verified_at.is_some() {
                        (words::VERIFIED, t.success.tint_text, Some(Icon::CheckCircle))
                    } else {
                        (words::NOT_VERIFIED, t.text_muted, None)
                    };
                    have_row(
                        ui,
                        Icon::for_destination_kind(&destination.kind),
                        &destination.name,
                        &line,
                        state,
                        colour,
                        icon,
                    );
                }
            });

        ui.add_space(space::L);
        // Somewhere else: anything that is not a disk in this building.
        let elsewhere = destinations
            .iter()
            .filter(|d| {
                matches!(
                    d.kind,
                    DestinationKind::OneDrive { .. }
                        | DestinationKind::GoogleDrive { .. }
                        | DestinationKind::S3 { .. }
                )
            })
            .count();
        let here = destinations.len() - elsewhere;
        let (strong, rest, good) = match (here, elsewhere) {
            (0, 0) => (words::ADVICE_FIRST, words::ADVICE_FIRST_BODY, false),
            (0, 1) => (words::ADVICE_CLOUD_ONE, words::ADVICE_CLOUD_BODY, false),
            (0, 2) => (words::ADVICE_CLOUD, words::ADVICE_CLOUD_BODY, false),
            (0, _) => (words::ADVICE_CLOUD_ALL, words::ADVICE_CLOUD_BODY, false),
            (_, 0) => (words::ADVICE_LOCAL, words::ADVICE_LOCAL_BODY, false),
            _ => (words::ADVICE_GOOD, words::ADVICE_GOOD_BODY, true),
        };
        advice(ui, strong, rest, good);

        ui.add_space(space::L);
        let width = ui.available_width();
        let note = widgets::galley_wrapped(
            ui,
            words::PROVIDERS_NOTE,
            Type::Small,
            t.text_muted,
            (width - 20.0).max(60.0),
        );
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(width, note.size().y), Sense::hover());
        Icon::Info.paint(
            ui.painter(),
            Rect::from_min_size(Pos2::new(rect.left(), rect.top() + 2.0), Vec2::splat(13.0)),
            t.text_muted,
        );
        ui.painter().galley(Pos2::new(rect.left() + 20.0, rect.top()), note, t.text_muted);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Label, true, words::PROVIDERS_NOTE)
        });
    }
}

/// One destination in "You already have": 44px under a hairline.
fn have_row(
    ui: &mut Ui,
    icon: Icon,
    name: &str,
    line: &str,
    state: &str,
    state_colour: Color32,
    state_icon: Option<Icon>,
) {
    let t = theme::tokens(ui.ctx());
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 44.0), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    ui.painter().rect_filled(
        Rect::from_min_size(rect.min, Vec2::new(width, 1.0)),
        0,
        t.border_subtle,
    );
    icon.paint(
        ui.painter(),
        Rect::from_min_size(Pos2::new(rect.left(), rect.center().y - 8.0), Vec2::splat(16.0)),
        t.text_secondary,
    );
    let state_g = widgets::galley(ui, state, Type::Small, state_colour);
    let state_w = state_g.size().x + if state_icon.is_some() { 18.0 } else { 0.0 };
    let state_h = state_g.size().y;
    let state_x = rect.right() - state_g.size().x;
    ui.painter().galley(Pos2::new(state_x, rect.center().y - state_h / 2.0), state_g, state_colour);
    if let Some(state_icon) = state_icon {
        state_icon.paint(
            ui.painter(),
            Rect::from_min_size(
                Pos2::new(state_x - 18.0, rect.center().y - 6.5),
                Vec2::splat(13.0),
            ),
            state_colour,
        );
    }
    let text_x = rect.left() + 26.0;
    let text_w = (width - 26.0 - state_w - 10.0).max(40.0);
    let name_s = widgets::elide_to_width(ui, name, Type::Body, text_w, false);
    let name_g = widgets::galley(ui, name_s, Type::Body, t.text_primary);
    let line_s = widgets::elide_to_width(ui, line, Type::Small, text_w, false);
    let line_g = widgets::galley(ui, line_s, Type::Small, t.text_muted);
    let block = name_g.size().y + line_g.size().y;
    let top = rect.center().y - block / 2.0;
    let name_h = name_g.size().y;
    ui.painter().galley(Pos2::new(text_x, top), name_g, t.text_primary);
    ui.painter().galley(Pos2::new(text_x, top + name_h), line_g, t.text_muted);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Label, true, format!("{name}. {line}. {state}"))
    });
}

/// One piece of advice: a tinted card with a lightbulb, the first words
/// strong.
fn advice(ui: &mut Ui, strong: &str, rest: &str, good: bool) {
    let t = theme::tokens(ui.ctx());
    let status = if good { t.success } else { t.info };
    let width = ui.available_width();
    let text_w = (width - 14.0 * 2.0 - 16.0 - 10.0).max(60.0);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = text_w;
    job.append(
        strong,
        0.0,
        egui::TextFormat {
            font_id: Type::SmallStrong.font(),
            color: t.text_primary,
            ..Default::default()
        },
    );
    job.append(
        rest,
        0.0,
        egui::TextFormat {
            font_id: Type::Small.font(),
            color: t.text_secondary,
            ..Default::default()
        },
    );
    let galley = ui.fonts(|f| f.layout_job(job));
    let height = galley.size().y.max(16.0) + 12.0 * 2.0;
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect(
            rect,
            radius::CARD,
            status.tint_bg,
            Stroke::new(1.0_f32, theme::alpha(status.mark, 0.4)),
            egui::StrokeKind::Inside,
        );
        Icon::Lightbulb.paint(
            ui.painter(),
            Rect::from_min_size(
                Pos2::new(rect.left() + 14.0, rect.top() + 12.0 + 1.0),
                Vec2::splat(16.0),
            ),
            status.mark,
        );
        ui.painter().galley(
            Pos2::new(rect.left() + 14.0 + 16.0 + 10.0, rect.top() + 12.0),
            galley,
            t.text_primary,
        );
    }
    let said = format!("{strong}{rest}");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &said));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drive_is_named_by_its_letter_on_windows_and_its_root_elsewhere() {
        if cfg!(windows) {
            let root = drive_root(std::path::Path::new(r"D:\superbackup\repository"));
            assert_eq!(drive_label(&root), "D:");
        } else {
            let root = drive_root(std::path::Path::new("/srv/backups/repository"));
            assert_eq!(drive_label(&root), "/");
        }
    }

    #[test]
    fn every_kind_has_an_editor_and_the_first_five_are_the_ones_drawn() {
        assert_eq!(Kind::ALL.len(), 6);
        assert_eq!(Kind::ALL[5], Kind::Mirror, "the row that is not in the mockup is last");
        for kind in Kind::ALL {
            assert!(kind.editor_index() < super::super::destinations::KIND_CHOICES.len());
        }
    }
}
