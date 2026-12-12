//! `J-2`, as redrawn in `design/redesign/sections/SECTIONS_SPEC.md` §11.2
//! (mockup S16). One job behind a sub-navigation of six sections — sources,
//! destinations, schedule, exclusions, retention and retry — each showing its
//! current value, so the whole job reads top to bottom without opening
//! anything.
//!
//! The same editor makes a job: [`App::begin_job_draft`] opens it over a job
//! that has not been created, and the primary button says `Create job`.
//!
//! Editing is allowed while the vault is locked, because none of it needs a
//! secret resolved.

use chrono::Utc;
use egui::{Align, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};
use uuid::Uuid;

use superbackup_core::ipc::protocol::Request;
use superbackup_core::model::{
    ExclusionPreset, ExclusionSet, Job, JobContent, RetentionPolicy, Schedule, Source, TimeOfDay,
};

use crate::gui::app::App;
use crate::gui::components::{self, Subnav, SubnavItem};
use crate::gui::copy;
use crate::gui::copy_choosers::job as words;
use crate::gui::daemon::Intent;
use crate::gui::data::Action;
use crate::gui::format;
use crate::gui::icons::Icon;
use crate::gui::modals::{self, Modal};
use crate::gui::nav::Route;
use crate::gui::screens::new_job::{self, Template};
use crate::gui::theme::{self, radius, size, space, Type};
use crate::gui::validation::{self, Field};
use crate::gui::viewmodel;
use crate::gui::widgets::{self, Button};

/// The sections, by their place in the sub-navigation.
pub const SOURCES: usize = 0;
pub const DESTINATIONS: usize = 1;
pub const SCHEDULE: usize = 2;
pub const EXCLUSIONS: usize = 3;
pub const RETENTION: usize = 4;
pub const RETRY: usize = 5;

pub const SECTIONS: [&str; 6] = [
    words::SOURCES,
    words::DESTINATIONS,
    words::SCHEDULE,
    words::EXCLUSIONS,
    words::RETENTION,
    words::RETRY,
];

/// The width of the sub-navigation (`SECTIONS_SPEC.md` §11.2).
pub const SUBNAV_W: f32 = 232.0;
/// The id the sub-navigation is drawn under, for [`Subnav::item_id`].
pub const SUBNAV_ID: &str = "job-editor";
/// The bar at the bottom of the content.
const BAR_H: f32 = 44.0;

/// Hourly, 08:00–17:00, Monday to Friday.
///
/// Expressed as cron rather than as a new `Schedule` variant: the scheduler
/// already evaluates cron in local time with the daylight-saving behaviour this
/// needs, so a new variant would be a second implementation of something that
/// already works.
pub const WORK_HOURS_CRON: &str = "0 8-17 * * 1-5";

#[derive(Default)]
pub struct State {
    /// The section that is open: an index into [`SECTIONS`].
    pub tab: usize,
    /// The job being edited, held in memory so a cross-screen trip to create a
    /// destination does not lose unsaved work.
    pub draft: Option<Job>,
    pub original: Option<Job>,
    pub tag_input: String,
    pub patterns_text: String,
    pub expanded_preset: Option<usize>,
    pub show_effective: bool,
    pub schedule_time: (u32, u32),
    /// The draft is a job that has not been created: `original` is what the
    /// chooser filled in, and saving creates it.
    pub creating: bool,
    /// What a new job was started from, for the presets inside Folders.
    pub template: Option<Template>,
    /// Run a new job as soon as it has been created.
    pub run_after: bool,
}

/// One thing that differs between the draft and what is saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Change {
    /// An index into [`SECTIONS`].
    pub section: usize,
    /// What changed, as the end of a sentence: `the schedule`.
    pub what: &'static str,
}

impl State {
    /// Open a section by its index. The name is from when they were tabs.
    pub fn open_tab(&mut self, tab: usize) {
        self.tab = tab.min(SECTIONS.len() - 1);
    }

    fn load(&mut self, job: &Job) {
        if self.creating || self.original.as_ref().map(|o| o.id) != Some(job.id) {
            self.draft = Some(job.clone());
            self.original = Some(job.clone());
            self.patterns_text = job.exclusions.patterns.join("\n");
            self.tag_input.clear();
            self.schedule_time = (2, 0);
            self.creating = false;
            self.template = None;
            self.run_after = false;
        }
    }

    /// Start a job that has not been created.
    fn begin(&mut self, job: Job, template: Template) {
        self.patterns_text = job.exclusions.patterns.join("\n");
        self.draft = Some(job.clone());
        self.original = Some(job);
        self.tag_input.clear();
        self.schedule_time = (2, 0);
        self.creating = true;
        self.template = Some(template);
        self.run_after = true;
        self.tab = SOURCES;
        self.expanded_preset = None;
        self.show_effective = false;
    }

    /// Let go of the job: nothing is open any more.
    pub fn close(&mut self) {
        self.draft = None;
        self.original = None;
        self.creating = false;
        self.template = None;
        self.patterns_text.clear();
        self.tag_input.clear();
    }

    /// Let go of `job` if it is the one that is open — it is being deleted.
    pub fn forget(&mut self, job: Uuid) {
        if !self.creating && self.original.as_ref().map(|o| o.id) == Some(job) {
            self.close();
        }
    }

    pub fn dirty(&self) -> bool {
        !self.changes().is_empty()
    }

    /// Everything that differs between the draft and what is saved, in the
    /// order of the sections.
    pub fn changes(&self) -> Vec<Change> {
        use words::changed as w;
        let (Some(draft), Some(original)) = (&self.draft, &self.original) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut note = |differs: bool, section: usize, what: &'static str| {
            if differs {
                out.push(Change { section, what });
            }
        };
        note(draft.name != original.name, SOURCES, w::NAME);
        note(draft.description != original.description, SOURCES, w::DESCRIPTION);
        note(draft.project_id != original.project_id, SOURCES, w::PROJECT);
        note(draft.tags != original.tags, SOURCES, w::TAGS);
        note(
            draft.content != original.content || !same_sources(&draft.sources, &original.sources),
            SOURCES,
            w::FOLDERS,
        );
        note(
            draft.containers != original.containers || draft.wsl != original.wsl,
            SOURCES,
            w::COVERS,
        );
        note(draft.destination_ids != original.destination_ids, DESTINATIONS, w::DESTINATIONS);
        note(
            draft.continue_on_destination_error != original.continue_on_destination_error,
            DESTINATIONS,
            w::ON_FAILURE,
        );
        note(draft.schedule != original.schedule, SCHEDULE, w::SCHEDULE);
        note(draft.exclusions.presets != original.exclusions.presets, EXCLUSIONS, w::PRESETS);
        note(draft.exclusions.patterns != original.exclusions.patterns, EXCLUSIONS, w::PATTERNS);
        note(
            !same_exclusion_options(&draft.exclusions, &original.exclusions),
            EXCLUSIONS,
            w::OPTIONS,
        );
        note(!same_value(&draft.retention, &original.retention), RETENTION, w::RETENTION);
        note(draft.retry != original.retry, RETRY, w::RETRY);
        note(draft.timeout_minutes != original.timeout_minutes, RETRY, w::TIMEOUT);
        note(!same_value(&draft.bandwidth, &original.bandwidth), RETRY, w::BANDWIDTH);
        note(!same_hooks(&draft.hooks, &original.hooks), RETRY, w::HOOKS);
        out
    }

    /// Which sections carry unsaved changes, for the 6px dot after their
    /// label.
    pub fn dirty_sections(&self) -> Vec<usize> {
        let mut out: Vec<usize> = self.changes().iter().map(|c| c.section).collect();
        out.dedup();
        out
    }

    /// The second line of each row of the sub-navigation: the section's
    /// current value.
    pub fn values(&self, data: &crate::gui::data::Data) -> [String; 6] {
        let Some(draft) = &self.draft else {
            return Default::default();
        };
        let sources = match draft.content {
            JobContent::Vault => words::CHIP_VAULT.to_string(),
            JobContent::Keys => words::CHIP_KEYS.to_string(),
            JobContent::Files if draft.sources.is_empty() => words::NO_FOLDERS.to_string(),
            JobContent::Files => words::folders(draft.sources.len()),
            JobContent::Containers => draft
                .containers
                .as_ref()
                .map_or_else(|| words::CHIP_CONTAINERS.to_string(), |c| c.subject()),
            JobContent::Wsl => {
                draft.wsl.as_ref().map_or_else(|| words::CHIP_WSL.to_string(), |w| w.distro.clone())
            }
        };
        let names: Vec<String> =
            draft.destination_ids.iter().map(|id| data.destination_name(id)).collect();
        let destinations = match names.as_slice() {
            [] => words::NO_DESTINATIONS.to_string(),
            [one] => one.clone(),
            [one, two] => format!("{one} · {two}"),
            [one, two, rest @ ..] => words::destinations_more(one, two, rest.len()),
        };
        let exclusions = match (draft.exclusions.presets.len(), draft.exclusions.patterns.len()) {
            (0, 0) => words::NO_EXCLUSIONS.to_string(),
            (presets, 0) => words::presets(presets),
            (0, patterns) => words::patterns(patterns),
            (presets, patterns) => {
                format!("{} · {}", words::presets(presets), words::patterns(patterns))
            }
        };
        let retention = match &draft.retention {
            None => words::RETENTION_PER_DESTINATION.to_string(),
            Some(policy) => retention_value(policy),
        };
        let retry = if draft.retry.enabled {
            words::retry(draft.retry.max_attempts, draft.retry.after_minutes)
        } else {
            words::RETRY_OFF.to_string()
        };
        [
            sources,
            destinations,
            viewmodel::schedule_string(&draft.schedule),
            exclusions,
            retention,
            retry,
        ]
    }
}

/// `30 daily · 12 monthly`: the two longest-reaching rules of a policy.
fn retention_value(policy: &RetentionPolicy) -> String {
    let rules = [
        (policy.keep_daily, "daily"),
        (policy.keep_weekly, "weekly"),
        (policy.keep_monthly, "monthly"),
        (policy.keep_annual, "yearly"),
        (policy.keep_hourly, "hourly"),
        (policy.keep_latest, "latest"),
    ];
    let mut kept: Vec<(usize, String)> = rules
        .iter()
        .enumerate()
        .filter(|(_, (count, _))| *count > 0)
        .map(|(order, (count, word))| (order, format!("{count} {word}")))
        .take(2)
        .collect();
    kept.sort_by_key(|(order, _)| *order);
    if kept.is_empty() {
        words::RETENTION_NOTHING.to_string()
    } else {
        kept.into_iter().map(|(_, text)| text).collect::<Vec<_>>().join(" · ")
    }
}

/// `Source` and `JobHooks` are plain data in the core with no `PartialEq`, so
/// the editor compares them field by field rather than deriving one there.
fn same_sources(a: &[Source], b: &[Source]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| {
            x.path == y.path
                && x.follow_symlinks == y.follow_symlinks
                && x.one_filesystem == y.one_filesystem
        })
}

fn same_hooks(
    a: &superbackup_core::model::JobHooks,
    b: &superbackup_core::model::JobHooks,
) -> bool {
    a.before == b.before
        && a.after_success == b.after_success
        && a.after_failure == b.after_failure
        && a.abort_on_before_failure == b.abort_on_before_failure
}

/// The switches and the size limit of an exclusion set — everything in it
/// but the presets and the patterns, which are told apart in the bar.
fn same_exclusion_options(a: &ExclusionSet, b: &ExclusionSet) -> bool {
    a.use_gitignore == b.use_gitignore
        && a.max_file_size_mb == b.max_file_size_mb
        && a.respect_cachedir_tag == b.respect_cachedir_tag
        && a.skip_unreadable_files == b.skip_unreadable_files
}

/// Two values that have no `PartialEq` in the core, compared as what would be
/// written to disk.
///
/// A custom retention policy and a custom bandwidth limit used to be compared
/// only by whether there *was* one, so changing `keep daily` from 14 to 30 on
/// a job that already had its own policy never lit Save.
fn same_value<T: serde::Serialize>(a: &T, b: &T) -> bool {
    match (serde_json::to_value(a), serde_json::to_value(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// What a job is of, for the chip beside its name.
pub fn content_chip(job: &Job) -> (Icon, &'static str) {
    match job.content {
        JobContent::Vault => (Icon::Shield, words::CHIP_VAULT),
        JobContent::Keys => (Icon::KeyRound, words::CHIP_KEYS),
        JobContent::Files => (Icon::Folder, words::CHIP_FOLDERS),
        JobContent::Containers => (Icon::Container, words::CHIP_CONTAINERS),
        JobContent::Wsl => (Icon::SquareTerminal, words::CHIP_WSL),
    }
}

/// `Save changes  Ctrl+S`, with the modifier this platform calls it by.
fn save_with_hint() -> String {
    let key = if cfg!(target_os = "macos") { "Cmd+S" } else { words::SAVE_HINT };
    format!("{}  {key}", words::SAVE)
}

impl App {
    // -- the job that is open -------------------------------------------------

    /// Open the editor over a job that has not been created, filled in from
    /// `template`. `sources` are the folders the chooser found for it.
    pub fn begin_job_draft(&mut self, template: Template, sources: Vec<Source>) {
        let mut job = new_job::blank_job();
        let schedule = job.schedule.clone();
        new_job::apply_template_with(&mut job, template, &self.data, sources);
        if template == Template::Blank {
            // "Start from scratch" in setup means no schedule either. Here it
            // is the ordinary way to make a job, and a job that never runs on
            // its own is a poor thing to make by default.
            job.schedule = schedule;
        }
        self.screens.job_editor.begin(job, template);
        self.go(Route::JobDraft);
    }

    /// Save the open job — or create it, if it is new. `false` when there was
    /// nothing to save or the job is not valid; the reason is then on screen.
    pub fn save_open_job(&mut self) -> bool {
        let Some(draft) = self.screens.job_editor.draft.clone() else {
            return false;
        };
        let report = self.job_report();
        if !report.ok() {
            if let Some(summary) = report.summary() {
                self.toasts.warning(summary);
            }
            return false;
        }
        if self.screens.job_editor.creating {
            let name = draft.name.clone();
            // Run it now only if it was asked for *and* the vault can actually
            // run it. The job is created either way; the run is the part that
            // waits.
            let wanted = self.screens.job_editor.run_after;
            let run_after = wanted && self.data.unlocked();
            if wanted && !run_after {
                self.toasts.warning(copy::locked::ACTION_BLOCKED);
            }
            // The run is issued from the reply, not here: `job.create` on the
            // daemon assigns a fresh id on purpose, so the draft's id names a
            // job that never existed.
            let intent = if run_after {
                Intent::SaveJobAndRun(name.clone())
            } else {
                Intent::SaveJob(name.clone())
            };
            self.ask(intent, Request::JobCreate { job: Box::new(draft) });
            self.screens.job_editor.close();
            if matches!(self.nav.current(), Route::JobDraft) {
                self.go(Route::Jobs);
            }
            return true;
        }
        self.ask(
            Intent::SaveJob(draft.name.clone()),
            Request::JobUpdate { job: Box::new(draft.clone()) },
        );
        self.screens.job_editor.original = Some(draft);
        true
    }

    /// Put the open job back to what is saved; a new job is let go of.
    pub fn discard_open_job(&mut self) {
        let state = &mut self.screens.job_editor;
        if state.creating {
            state.close();
            return;
        }
        state.draft = state.original.clone();
        state.patterns_text =
            state.draft.as_ref().map(|d| d.exclusions.patterns.join("\n")).unwrap_or_default();
        state.tag_input.clear();
    }

    /// Where the open job lives, if one is open.
    fn job_editor_home(&self) -> Option<Route> {
        let state = &self.screens.job_editor;
        let draft = state.draft.as_ref()?;
        Some(if state.creating { Route::JobDraft } else { Route::JobEditor(draft.id) })
    }

    /// Where making a destination ends: back at the job it was an errand
    /// for, if one is waiting with work in it, and otherwise the list.
    pub(crate) fn after_destination_errand(&self) -> Route {
        let state = &self.screens.job_editor;
        match self.job_editor_home() {
            Some(home) if state.creating || state.dirty() => home,
            _ => Route::Destinations,
        }
    }

    /// Called once a frame, before anything is drawn: leaving a job with
    /// unsaved changes asks once.
    ///
    /// Here rather than in the editor's own drawing code for the reason
    /// `sync_theme_editor` gives: it has to catch every way of leaving — the
    /// sidebar, a shortcut, Back, the tray — and those all happen on frames
    /// where the editor is no longer what is drawn.
    pub(crate) fn sync_job_editor(&mut self) {
        let Some(home) = self.job_editor_home() else {
            return;
        };
        let current = self.nav.current().clone();
        if current == home {
            return;
        }
        // An errand for this job: making or looking at a destination, or
        // rehearsing a run. The draft waits.
        if matches!(
            current,
            Route::NewDestination
                | Route::DestinationDraft
                | Route::GoogleSetup
                | Route::NewProvider
                | Route::DestinationEditor(_)
                | Route::ProviderEditor(_)
                | Route::Preview(_)
        ) {
            return;
        }
        let creating = self.screens.job_editor.creating;
        if let (false, Some(job)) = (creating, &self.screens.job_editor.original) {
            // Deleted, here or in another window: there is nothing to save to.
            if !self.data.loading && self.data.job(&job.id).is_none() {
                self.screens.job_editor.close();
                return;
            }
        }
        if !self.screens.job_editor.dirty() {
            if creating {
                self.screens.job_editor.close();
            }
            return;
        }
        if self.modal.is_some() {
            return;
        }
        // Put the window back on the job and ask.
        let sections = self.screens.job_editor.dirty_sections();
        let names: Vec<&str> =
            sections.iter().filter_map(|index| SECTIONS.get(*index).copied()).collect();
        let what = self
            .screens
            .job_editor
            .draft
            .as_ref()
            .map(|d| d.name.trim().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| copy::jobs::NEW.to_lowercase());
        self.nav.go(home);
        self.modal = Some(Modal::Unsaved(modals::UnsavedState {
            what,
            tabs: names.join(", "),
            then: Box::new(current),
        }));
    }

    /// `Ctrl+S`, and `Ctrl+Up` / `Ctrl+Down` between sections (§15.4).
    pub(crate) fn job_editor_keys(&mut self, ctx: &egui::Context) {
        if self.screens.job_editor.draft.is_none() {
            return;
        }
        let (mut save, mut step) = (false, 0_i32);
        ctx.input_mut(|i| {
            use egui::{Key, Modifiers};
            if i.consume_key(Modifiers::COMMAND, Key::S) {
                save = true;
            }
            if i.consume_key(Modifiers::COMMAND, Key::ArrowDown) {
                step = 1;
            }
            if i.consume_key(Modifiers::COMMAND, Key::ArrowUp) {
                step = -1;
            }
        });
        if step != 0 {
            let last = SECTIONS.len() as i32 - 1;
            let tab = (self.screens.job_editor.tab as i32 + step).clamp(0, last) as usize;
            self.screens.job_editor.tab = tab;
        }
        if save && (self.screens.job_editor.creating || self.screens.job_editor.dirty()) {
            self.save_open_job();
        }
    }

    // -- the header -----------------------------------------------------------

    pub(crate) fn job_editor_actions(&mut self, ui: &mut Ui, id: Uuid) {
        let Some(job) = self.data.job(&id).cloned() else {
            return;
        };
        self.screens.job_editor.load(&job);
        let report = self.job_report();
        let summary = report.summary();
        let dirty = self.screens.job_editor.dirty();

        let mut save = false;
        let mut discard = false;
        let mut run = false;
        let mut preview = false;
        let mut menu: Option<&'static str> = None;

        // Right to left. Save and Discard are there only when there is
        // something to save or discard.
        if dirty {
            let mut button = Button::primary(copy::action::SAVE_CHANGES).enabled(report.ok());
            if let Some(summary) = &summary {
                button = button.disabled_because(summary);
            }
            if button.show(ui).clicked() {
                save = true;
            }
            if Button::ghost(words::DISCARD).show(ui).clicked() {
                discard = true;
            }
            widgets::vertical_rule(ui, 18.0);
        }
        widgets::overflow_menu(ui, ("job-editor", id), "More actions for this job", |ui| {
            if widgets::menu_item(ui, copy::action::DUPLICATE, true) {
                menu = Some("duplicate");
            }
            if widgets::menu_item(ui, "Browse snapshots…", true) {
                menu = Some("browse");
            }
            if widgets::menu_item(ui, "View history", true) {
                menu = Some("history");
            }
            widgets::divider(ui);
            if widgets::menu_item_danger(ui, copy::job::DANGER_DELETE, true) {
                menu = Some("delete");
            }
        });
        let gate = self.data.gate(Action::RunJob);
        let mut preview_button = Button::ghost(copy::preview::ACTION)
            .icon(Icon::Search)
            .tooltip(copy::preview::TOOLTIP)
            .a11y(format!("Preview job \"{}\" without writing anything", job.name));
        if let Some(reason) = gate.reason() {
            preview_button = preview_button.disabled_because(reason);
        }
        if preview_button.show(ui).clicked() {
            preview = true;
        }
        let mut run_button = Button::secondary(copy::action::RUN_NOW)
            .icon(Icon::Play)
            .a11y(format!("Run job \"{}\" now", job.name));
        if let Some(reason) = gate.reason() {
            run_button = run_button.disabled_because(reason);
        }
        if run_button.show(ui).clicked() {
            run = true;
        }

        if save {
            self.save_open_job();
        }
        if discard {
            self.discard_open_job();
        }
        if run {
            self.request_run(&job);
        }
        if preview {
            self.request_preview(&job);
        }
        match menu {
            Some("delete") => {
                self.open_modal(Modal::Confirm(modals::delete_job_confirm(Some(&job))))
            }
            Some("history") => {
                self.screens.activity.filter_job(id);
                self.go(Route::Activity);
            }
            Some("browse") => self.go(Route::Restore),
            Some("duplicate") => {
                let mut copy_job = job.clone();
                let taken: Vec<String> = self.data.jobs.iter().map(|j| j.name.clone()).collect();
                copy_job.name = validation::unique_name(&format!("{} copy", job.name), &taken);
                self.ask(
                    Intent::SaveJob(copy_job.name.clone()),
                    Request::JobCreate { job: Box::new(copy_job) },
                );
            }
            _ => {}
        }
    }

    /// The header of a job that has not been created: `Create job` and
    /// `Cancel`, right to left.
    pub(crate) fn job_draft_actions(&mut self, ui: &mut Ui) {
        if self.screens.job_editor.draft.is_none() || !self.screens.job_editor.creating {
            return;
        }
        let report = self.job_report();
        let summary = report.summary();
        let mut button = Button::primary(words::CREATE).icon(Icon::Check).enabled(report.ok());
        if let Some(summary) = &summary {
            button = button.disabled_because(summary);
        }
        if button.show(ui).clicked() {
            self.save_open_job();
            return;
        }
        if Button::ghost(copy::action::CANCEL).show(ui).clicked() {
            self.screens.job_editor.close();
            self.go(Route::Jobs);
        }
    }

    /// Which of the chooser's three steps the open section belongs to.
    pub(crate) fn job_draft_step(&self) -> usize {
        match self.screens.job_editor.tab {
            SOURCES | EXCLUSIONS => 1,
            _ => 2,
        }
    }

    fn job_report(&self) -> validation::Report {
        match &self.screens.job_editor.draft {
            Some(draft) => {
                let others: Vec<Job> =
                    self.data.jobs.iter().filter(|j| j.id != draft.id).cloned().collect();
                validation::validate_job(draft, &others, &self.data.destinations)
            }
            None => validation::Report::default(),
        }
    }

    // -- the page -------------------------------------------------------------

    pub(crate) fn show_job_editor(&mut self, ui: &mut Ui, id: Uuid) {
        let Some(job) = self.data.job(&id).cloned() else {
            // The way out of an editor whose job no longer exists.
            //
            // The click used to be read into an empty body, under a comment
            // saying navigation happened "after the borrow ends" — which
            // nothing did, so the only button on a dead page did nothing and
            // there was no way back except the rail.
            let mut leave = false;
            widgets::banner(
                ui,
                widgets::BannerKind::Warning,
                copy::err::JOB_NOT_FOUND,
                Some("It may have been deleted in another window."),
                |ui| {
                    if Button::secondary(copy::jobs::TITLE).compact().show(ui).clicked() {
                        leave = true;
                    }
                },
            );
            if leave {
                self.go(Route::Jobs);
            }
            return;
        };
        self.screens.job_editor.load(&job);
        self.job_editor_body(ui);
    }

    /// The editor over a job that has not been created.
    pub(crate) fn show_job_draft(&mut self, ui: &mut Ui) {
        if self.screens.job_editor.draft.is_none() || !self.screens.job_editor.creating {
            // Reached by Back after the job was created or let go of.
            let mut start = false;
            widgets::banner(
                ui,
                widgets::BannerKind::Info,
                words::NOTHING_OPEN,
                Some(words::NOTHING_OPEN_BODY),
                |ui| {
                    if Button::secondary(copy::jobs::NEW).compact().show(ui).clicked() {
                        start = true;
                    }
                },
            );
            if start {
                self.begin_new_job();
            }
            return;
        }
        self.job_editor_body(ui);
    }

    /// The sub-navigation and the open section beside it; in a narrow window
    /// a combo above the section instead.
    fn job_editor_body(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let report = self.job_report();
        let values = self.screens.job_editor.values(&self.data);
        let dirty = self.screens.job_editor.dirty_sections();
        let creating = self.screens.job_editor.creating;
        let tab = self.screens.job_editor.tab.min(SECTIONS.len() - 1);
        let source_icon = self
            .screens
            .job_editor
            .draft
            .as_ref()
            .map(|d| match (self.screens.job_editor.template, content_chip(d).0) {
                (Some(Template::Development), _) => Icon::FolderCode,
                (_, icon) => icon,
            })
            .unwrap_or(Icon::Folder);
        let icons = [
            source_icon,
            Icon::HardDrive,
            Icon::CalendarClock,
            Icon::FilterX,
            Icon::History,
            Icon::RotateCw,
        ];
        let mut pick: Option<usize> = None;
        let mut delete = false;

        let narrow = ui.ctx().screen_rect().width() < size::BREAKPOINT;
        if narrow {
            let options: Vec<String> = SECTIONS
                .iter()
                .zip(&values)
                .enumerate()
                .map(|(index, (name, value))| {
                    let mark = if dirty.contains(&index) { " •" } else { "" };
                    format!("{name}{mark} — {value}")
                })
                .collect();
            let mut index = tab;
            let width = (ui.available_width() - widgets::SCROLL_RESERVE).min(420.0);
            if widgets::combo_labelled(
                ui,
                "job-editor-section",
                None,
                &mut index,
                &options,
                width,
                true,
            ) {
                pick = Some(index);
            }
            ui.add_space(space::L);
            self.job_editor_content(ui, tab, &report);
        } else {
            ui.horizontal_top(|ui| {
                // The column and the page are placed by hand; what is inside
                // the page gets the ordinary gap back.
                let gap = ui.spacing().item_spacing.x;
                ui.spacing_mut().item_spacing.x = 0.0;
                let height = ui.available_height();
                ui.allocate_ui_with_layout(
                    Vec2::new(SUBNAV_W, height),
                    Layout::top_down(Align::Min),
                    |ui| {
                        ui.set_width(SUBNAV_W);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        // A job that does not exist yet has nothing to delete.
                        let foot = if creating { 0.0 } else { 6.0 + 1.0 + 6.0 + size::RAIL_ITEM_H };
                        let mut nav = Subnav::new(SUBNAV_ID).width(SUBNAV_W);
                        for (index, name) in SECTIONS.iter().enumerate() {
                            nav = nav.item(
                                SubnavItem::new(name)
                                    .icon(icons[index])
                                    .value(&values[index])
                                    .dirty(dirty.contains(&index)),
                            );
                        }
                        ui.allocate_ui_with_layout(
                            Vec2::new(SUBNAV_W, (height - foot).max(0.0)),
                            Layout::top_down(Align::Min),
                            |ui| {
                                if let Some(index) = nav.show(ui, tab) {
                                    pick = Some(index);
                                }
                            },
                        );
                        if !creating {
                            ui.add_space(6.0);
                            let (rule, _) =
                                ui.allocate_exact_size(Vec2::new(SUBNAV_W, 1.0), Sense::hover());
                            ui.painter().rect_filled(rule, 0, t.border_subtle);
                            ui.add_space(6.0);
                            if danger_row(ui, Icon::Trash, words::DELETE).clicked() {
                                delete = true;
                            }
                        }
                    },
                );
                ui.add_space(space::XL);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    self.job_editor_content(ui, tab, &report);
                });
            });
        }

        if let Some(index) = pick {
            self.screens.job_editor.tab = index;
        }
        if delete {
            let job = self.screens.job_editor.original.clone();
            self.open_modal(Modal::Confirm(modals::delete_job_confirm(job.as_ref())));
        }
    }

    /// The open section, scrolling, over the bar that says what changed.
    fn job_editor_content(&mut self, ui: &mut Ui, tab: usize, report: &validation::Report) {
        let t = theme::tokens(ui.ctx());
        let creating = self.screens.job_editor.creating;
        let changes = self.screens.job_editor.changes();
        let bar = creating || !changes.is_empty();
        let full = ui.available_rect_before_wrap();
        let bar_space = if bar { BAR_H + space::L } else { 0.0 };
        let page = Rect::from_min_max(full.min, Pos2::new(full.right(), full.bottom() - bar_space));

        let prepared =
            self.screens.job_editor.draft.as_ref().is_some_and(|d| d.content.is_prepared());
        let lead = match tab {
            SOURCES if prepared => words::SOURCES_LEAD_PREPARED,
            SOURCES => words::SOURCES_LEAD,
            DESTINATIONS => copy::job::DEST_LEAD,
            SCHEDULE => words::SCHEDULE_LEAD,
            EXCLUSIONS => copy::job::EXCL_LEAD,
            RETENTION => words::RETENTION_LEAD,
            _ => words::RETRY_LEAD,
        };

        let mut page_ui = ui
            .new_child(egui::UiBuilder::new().max_rect(page).layout(Layout::top_down(Align::Min)));
        widgets::scroll_area(&mut page_ui, ("job-editor", tab), |ui| {
            ui.add_space(6.0);
            widgets::text(ui, SECTIONS[tab], Type::H2, t.text_primary);
            ui.add_space(2.0);
            let lead_w = ui.available_width().min(720.0);
            widgets::paragraph_at(ui, lead, Type::Small, t.text_secondary, lead_w);
            ui.add_space(14.0);

            for warning in report.warnings.iter().take(2) {
                widgets::banner(ui, widgets::BannerKind::Warning, warning, None, |_| {});
                ui.add_space(space::L);
            }

            match tab {
                SOURCES => self.job_tab_sources(ui, report),
                DESTINATIONS => self.job_tab_destinations(ui, report),
                SCHEDULE => self.job_tab_schedule(ui, report),
                EXCLUSIONS => self.job_tab_exclusions(ui, report),
                RETENTION => self.job_tab_retention(ui, report),
                _ => self.job_tab_retry(ui),
            }
            ui.add_space(space::H2);
        });

        if bar {
            let rect = Rect::from_min_max(
                Pos2::new(full.left(), full.bottom() - BAR_H),
                Pos2::new(full.right() - widgets::SCROLL_RESERVE, full.bottom()),
            );
            self.job_change_bar(ui, rect, &changes, report);
        }
        ui.allocate_rect(full, Sense::hover());
    }

    /// The bar at the bottom of the content: what changed, with `Discard` and
    /// `Save changes`; for a new job, what it still needs, with `Create job`.
    fn job_change_bar(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        changes: &[Change],
        report: &validation::Report,
    ) {
        let t = theme::tokens(ui.ctx());
        let creating = self.screens.job_editor.creating;
        let summary = report.summary();
        ui.painter().rect(
            rect,
            radius::PANE,
            components::accent_soft(&t),
            Stroke::new(1.0_f32, t.accent),
            StrokeKind::Inside,
        );
        let inner = rect.shrink2(Vec2::new(14.0, 0.0));
        let mut bar = ui.new_child(
            egui::UiBuilder::new().max_rect(inner).layout(Layout::left_to_right(Align::Center)),
        );
        bar.spacing_mut().item_spacing.x = space::M;
        let (icon_rect, _) = bar.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
        let icon = if creating { Icon::Plus } else { Icon::Pencil };
        icon.paint(bar.painter(), icon_rect, t.accent);

        let (mut save, mut discard) = (false, false);
        let save_label = save_with_hint();
        bar.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if creating {
                let mut button = Button::primary(words::CREATE).compact().enabled(report.ok());
                if let Some(summary) = &summary {
                    button = button.disabled_because(summary);
                }
                if button.show(ui).clicked() {
                    save = true;
                }
                let mut run = self.screens.job_editor.run_after;
                if widgets::checkbox(ui, &mut run, words::RUN_AFTER, None, true)
                    .on_hover_text(words::RUN_AFTER_TIP)
                    .clicked()
                {
                    self.screens.job_editor.run_after = run;
                }
            } else {
                let mut button = Button::primary(&save_label).compact().enabled(report.ok());
                if let Some(summary) = &summary {
                    button = button.disabled_because(summary);
                }
                if button.show(ui).clicked() {
                    save = true;
                }
                if Button::ghost(words::DISCARD).compact().show(ui).clicked() {
                    discard = true;
                }
            }

            // What is left of the bar says what changed, in one line.
            let width = (ui.available_width() - space::M).max(0.0);
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.set_max_width(width);
                let (lead, strong, rest) = if creating {
                    match &summary {
                        Some(summary) => (words::NEW_NEEDS.to_string(), "", summary.clone()),
                        None => (words::NEW_READY.to_string(), "", String::new()),
                    }
                } else {
                    let whats: Vec<&str> = changes.iter().map(|c| c.what).collect();
                    let mut sections: Vec<usize> = changes.iter().map(|c| c.section).collect();
                    sections.dedup();
                    match sections.as_slice() {
                        [one] => (
                            words::unsaved_in(changes.len()),
                            SECTIONS[*one],
                            format!(": {}.", whats.join(", ")),
                        ),
                        many => (
                            words::unsaved_across(changes.len(), many.len()),
                            "",
                            format!("{}.", whats.join(", ")),
                        ),
                    }
                };
                let lead_g = widgets::galley(ui, &lead, Type::Body, t.text_primary);
                let strong_g = widgets::galley(ui, strong, Type::BodyStrong, t.text_primary);
                let rest_w = (width - lead_g.size().x - strong_g.size().x).max(0.0);
                let said = format!("{lead}{strong}{rest}");
                if rest_w < 24.0 {
                    // Too narrow for the detail: the count alone.
                    widgets::elided(ui, &said, Type::Body, t.text_primary, width, false);
                } else {
                    widgets::text(ui, lead, Type::Body, t.text_primary);
                    if !strong.is_empty() {
                        widgets::text(ui, strong, Type::BodyStrong, t.text_primary);
                    }
                    if !rest.is_empty() {
                        widgets::elided(ui, &rest, Type::Body, t.text_primary, rest_w, false);
                    }
                }
            });
        });

        if save {
            self.save_open_job();
        }
        if discard {
            self.discard_open_job();
        }
    }

    // -- tab 1: folders -----------------------------------------------------

    fn job_tab_sources(&mut self, ui: &mut Ui, report: &validation::Report) {
        let t = theme::tokens(ui.ctx());
        self.job_presets(ui);
        let Some(draft) = &mut self.screens.job_editor.draft else {
            return;
        };
        widgets::Field::new()
            .label(copy::job::NAME)
            .placeholder(copy::job::NAME_PLACEHOLDER)
            .char_limit(64)
            .error(report.for_field(Field::Name))
            .show(ui, &mut draft.name);
        ui.add_space(space::XL);
        widgets::Field::new()
            .label(copy::job::DESCRIPTION)
            .placeholder(copy::job::DESCRIPTION_PLACEHOLDER)
            .show(ui, &mut draft.description);

        ui.add_space(space::XL);
        widgets::text(ui, copy::job::PROJECT, Type::H3, t.text_primary);
        ui.add_space(space::S);
        let mut project_options = vec![copy::state::NONE.to_string()];
        if let Some(id) = draft.project_id {
            project_options.push(format!("Project {}", format::short_uuid(&id)));
        }
        project_options.push(copy::job::PROJECT_NEW.to_string());
        let mut index = if draft.project_id.is_some() { 1 } else { 0 };
        let last = project_options.len() - 1;
        let mut new_project = false;
        if widgets::combo(ui, "job-project", &mut index, &project_options, 400.0, true) {
            if index == last {
                new_project = true;
            } else if index == 0 {
                draft.project_id = None;
            }
        }

        ui.add_space(space::XL);
        widgets::text(ui, copy::job::TAGS, Type::H3, t.text_primary);
        ui.add_space(space::S);
        let tags = draft.tags.clone();
        let mut remove_tag: Option<usize> = None;
        let mut commit_tag = false;
        ui.horizontal_wrapped(|ui| {
            for (index, tag) in tags.iter().enumerate() {
                if widgets::destination_chip(ui, Icon::Plus, tag, None, 160.0)
                    .interact(egui::Sense::click())
                    .clicked()
                {
                    remove_tag = Some(index);
                }
            }
            let entered = widgets::Field::new()
                .width(140.0)
                .placeholder(copy::job::TAGS_PLACEHOLDER)
                .show(ui, &mut self.screens.job_editor.tag_input);
            if entered.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                commit_tag = true;
            }
        });
        if commit_tag {
            let value = self.screens.job_editor.tag_input.trim().to_lowercase();
            self.screens.job_editor.tag_input.clear();
            if !value.is_empty() {
                if let Some(draft) = &mut self.screens.job_editor.draft {
                    if !draft.tags.contains(&value) {
                        draft.tags.push(value);
                    }
                }
            }
        }
        if let Some(index) = remove_tag {
            if let Some(draft) = &mut self.screens.job_editor.draft {
                draft.tags.remove(index);
            }
        }

        // A vault or keys job has nothing to pick, so the folder list is
        // replaced by a description of what it *will* contain. An empty
        // picker with a "choose a folder" empty state would read as a job
        // that is not finished.
        let prepared =
            self.screens.job_editor.draft.as_ref().is_some_and(|d| d.content.is_prepared());
        if prepared {
            self.job_contents(ui);
        } else {
            widgets::form_group(ui, copy::job::SOURCES_TITLE, Some(copy::job::SOURCES_HINT));
            self.source_table(ui, report);
        }

        if new_project {
            self.open_modal(Modal::NewProject(modals::NewProjectState::default()));
        }
    }

    /// What a containers or WSL job covers, and what a run of it would do.
    fn job_covers(&mut self, ui: &mut Ui, content: JobContent) {
        use super::backup::{self, PlanView, Subject};
        use crate::gui::copy_sections::backup as say;
        let t = theme::tokens(ui.ctx());
        let Some(draft) = self.screens.job_editor.draft.as_ref() else { return };
        let mut again = false;
        match content {
            JobContent::Containers => {
                let Some(mut source) = draft.containers.clone() else { return };
                let lists = self.lists_for(&source);
                let shown = self
                    .engines
                    .chosen(&self.sections.prefs.containers)
                    .map(|e| e.name().to_string());
                let engine = source.engine.display().to_string();
                let line = match (&shown, lists.known) {
                    (_, true) => say::editor_engine(&engine),
                    (Some(shown), false)
                        if !self
                            .engines
                            .chosen(&self.sections.prefs.containers)
                            .is_some_and(|e| e.answers_at(&source.engine.endpoint)) =>
                    {
                        say::editor_engine_elsewhere(&engine, shown)
                    }
                    _ => say::editor_engine_off(&engine),
                };
                widgets::paragraph_at(ui, line, Type::Small, t.text_muted, 640.0);
                ui.add_space(space::XL);
                let subject = Subject::Containers(source.clone());
                let view: PlanView<'_> = self.screens.backup.editor.view(Some(&subject));
                let jobs = &self.data.jobs;
                backup::columns(ui, |ui, column| match column {
                    0 => {
                        backup::edit_which(ui, &mut source, &lists, "editor");
                        ui.add_space(space::XL);
                        backup::edit_kept(ui, &mut source, &lists, jobs, "editor");
                        if !source.extra_volumes.is_empty() || source.select.is_empty() {
                            ui.add_space(space::XL);
                            backup::edit_own_volumes(ui, &mut source, &lists, "editor");
                        }
                    }
                    _ => {
                        backup::edit_while(ui, &mut source);
                        ui.add_space(space::XL);
                        again |= backup::plan_panel(ui, view, false);
                        ui.add_space(space::XL);
                        backup::edit_stopping(ui, &mut source);
                    }
                });
                if let Some(draft) = &mut self.screens.job_editor.draft {
                    draft.containers = Some(source);
                }
            }
            _ => {
                let Some(mut source) = draft.wsl.clone() else { return };
                let subject = Subject::Wsl(source.clone());
                let view: PlanView<'_> = self.screens.backup.editor.view(Some(&subject));
                backup::columns(ui, |ui, column| match column {
                    0 => backup::edit_wsl(ui, &mut source),
                    _ => again |= backup::plan_panel(ui, view, false),
                });
                if let Some(draft) = &mut self.screens.job_editor.draft {
                    draft.wsl = Some(source);
                }
            }
        }
        if again {
            self.screens.backup.editor.again();
        }
    }

    /// The presets inside Folders, for a job that has not been created: the
    /// old wizard's templates, less the one that became a kind of its own.
    fn job_presets(&mut self, ui: &mut Ui) {
        const PRESETS: [(Template, &str); 4] = [
            (Template::Blank, words::PRESET_OWN),
            (Template::Documents, words::PRESET_DOCUMENTS),
            (Template::Home, words::PRESET_HOME),
            (Template::Vault, words::PRESET_VAULT),
        ];
        let state = &self.screens.job_editor;
        let Some(current) = state.template.filter(|_| state.creating) else {
            return;
        };
        let Some(mut index) = PRESETS.iter().position(|(template, _)| *template == current) else {
            return;
        };
        let t = theme::tokens(ui.ctx());
        widgets::text(ui, words::START_FROM, Type::H3, t.text_primary);
        ui.add_space(space::S);
        let before = index;
        // A combo in a narrow window; one row where there is room.
        let labels: Vec<&str> = PRESETS.iter().map(|(_, label)| *label).collect();
        if ui.available_width() >= 660.0 {
            widgets::segmented(ui, &mut index, &labels);
        } else {
            let options: Vec<String> = labels.iter().map(|label| label.to_string()).collect();
            widgets::combo(ui, "job-preset", &mut index, &options, 320.0, true);
        }
        ui.add_space(space::S);
        widgets::paragraph_at(ui, PRESETS[index].0.detail(), Type::Small, t.text_muted, 560.0);
        ui.add_space(space::XL);
        if index == before {
            return;
        }
        let template = PRESETS[index].0;
        let state = &mut self.screens.job_editor;
        let Some(draft) = &mut state.draft else {
            return;
        };
        // A name the user typed is theirs; one a preset proposed follows the
        // preset.
        let proposed = state.original.as_ref().map(|o| o.name.clone()).unwrap_or_default();
        let typed = (draft.name != proposed).then(|| draft.name.clone());
        new_job::apply_template(draft, template, &self.data);
        if template == Template::Blank {
            draft.schedule = new_job::blank_job().schedule;
        }
        state.patterns_text = draft.exclusions.patterns.join("\n");
        state.template = Some(template);
        state.original = Some(draft.clone());
        if let Some(name) = typed {
            draft.name = name;
        }
    }

    /// What a vault or keys job will contain, in place of the folder list.
    ///
    /// It names the files, says they are encrypted before they leave, and says
    /// the one condition that can make the job fail — a locked vault, or no
    /// keys ticked. Saying so here costs a paragraph; finding out from a
    /// failed scheduled run costs a night.
    fn job_contents(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let Some(content) = self.screens.job_editor.draft.as_ref().map(|d| d.content) else {
            return;
        };
        widgets::form_group(ui, copy::protected::CONTENTS_TITLE, None);
        // A containers or WSL job: what it covers is edited here, with what a
        // run of it would do beside it, as the background service works it
        // out for exactly what is on screen (`screens::backup`). Nothing the
        // page does not show is lost by a save: the source is edited in
        // place, so what was set from a terminal stays as it was.
        if matches!(content, JobContent::Containers | JobContent::Wsl) {
            widgets::paragraph_at(ui, content.summary(), Type::Small, t.text_secondary, 640.0);
            ui.add_space(space::L);
            self.job_covers(ui, content);
            return;
        }
        let (what, also) = match content {
            JobContent::Vault => (copy::protected::VAULT_WHAT, Some(copy::protected::VAULT_ALSO)),
            JobContent::Keys => (copy::protected::KEYS_WHAT, None),
            JobContent::Files | JobContent::Containers | JobContent::Wsl => ("", None),
        };
        widgets::paragraph_at(ui, what, Type::Small, t.text_secondary, 640.0);
        if let Some(also) = also {
            ui.add_space(space::M);
            widgets::paragraph_at(ui, also, Type::Small, t.text_secondary, 640.0);
        }
        ui.add_space(space::L);
        widgets::paragraph_at(ui, copy::protected::NO_FOLDERS, Type::Small, t.text_muted, 640.0);
        ui.add_space(space::XL);
        widgets::banner(ui, widgets::BannerKind::Info, copy::protected::NEEDS_UNLOCK, None, |_| {});
    }

    fn source_table(&mut self, ui: &mut Ui, report: &validation::Report) {
        let t = theme::tokens(ui.ctx());
        let sources: Vec<Source> =
            self.screens.job_editor.draft.as_ref().map(|d| d.sources.clone()).unwrap_or_default();

        if sources.is_empty() {
            widgets::table_frame(ui, |ui| {
                // Fixed height first; see the same construction in the wizard.
                // Centring against `available_height` inside a growing layout
                // measures the wrong box and lands the content near the bottom.
                const BOX_H: f32 = 180.0;
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), BOX_H),
                    Layout::top_down(Align::Center),
                    |ui| {
                        ui.set_min_height(BOX_H);
                        widgets::empty_state(ui, Icon::Folder, &copy::empty::SOURCES, None);
                    },
                );
            });
            // The empty state no longer carries its own button, and this branch
            // returns before reaching the one below the populated list — so the
            // single "Add folder…" has to be offered here too, in the same
            // place it appears once a folder exists.
            ui.add_space(space::M);
            if Button::secondary(copy::job::SOURCES_ADD).icon(Icon::Plus).show(ui).clicked() {
                self.add_source_via_picker();
            }
            return;
        }

        let mut remove: Option<usize> = None;
        let mut toggle_symlinks: Option<usize> = None;
        let mut toggle_onefs: Option<usize> = None;

        widgets::table_frame(ui, |ui| {
            let gap = ui.spacing().item_spacing.x;
            let path_width =
                (ui.available_width() - 110.0 - 90.0 - 90.0 - 32.0 - gap * 5.0).max(200.0);
            egui_extras::TableBuilder::new(ui)
                .id_salt("job-sources")
                .cell_layout(Layout::left_to_right(Align::Center))
                .column(egui_extras::Column::exact(path_width))
                .column(egui_extras::Column::exact(110.0))
                .column(egui_extras::Column::exact(90.0))
                .column(egui_extras::Column::exact(90.0))
                .column(egui_extras::Column::exact(32.0))
                .header(size::TABLE_HEADER_H, |mut header| {
                    header.col(|ui| {
                        widgets::table_header(ui, "Path", None);
                    });
                    header.col(|ui| {
                        widgets::table_header(ui, copy::col::SIZE, None);
                    });
                    header.col(|ui| {
                        widgets::table_header(ui, "Symlinks", None);
                    });
                    header.col(|ui| {
                        widgets::table_header(ui, "One FS", None);
                    });
                    header.col(|_| {});
                })
                .body(|body| {
                    body.rows(size::TABLE_ROW_H, sources.len(), |mut row| {
                        let index = row.index();
                        let Some(source) = sources.get(index) else {
                            return;
                        };
                        let display = source.path.to_string_lossy().into_owned();
                        let exists = source.path.exists();
                        row.col(|ui| {
                            if !exists {
                                let (rect, response) =
                                    ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                Icon::AlertTriangle.paint(ui.painter(), rect, t.warning.mark);
                                response.on_hover_text(copy::job::SOURCES_MISSING);
                                ui.add_space(space::XS);
                            }
                            let width = ui.available_width();
                            widgets::elided(ui, &display, Type::Mono, t.text_primary, width, false);
                        });
                        row.col(|ui| {
                            // The walk is a daemon-side job; until the protocol
                            // exposes it, the interface says so rather than
                            // inventing a number.
                            widgets::text(ui, "—", Type::MonoSmall, t.text_muted);
                        });
                        row.col(|ui| {
                            let mut on = source.follow_symlinks;
                            if widgets::toggle(ui, &mut on, "", None, true)
                                .on_hover_text(copy::job::FOLLOW_TOOLTIP)
                                .clicked()
                            {
                                toggle_symlinks = Some(index);
                            }
                        });
                        row.col(|ui| {
                            let mut on = source.one_filesystem;
                            if widgets::toggle(ui, &mut on, "", None, true)
                                .on_hover_text(copy::job::ONE_FS_TOOLTIP)
                                .clicked()
                            {
                                toggle_onefs = Some(index);
                            }
                        });
                        row.col(|ui| {
                            if widgets::icon_button_compact(
                                ui,
                                Icon::Trash,
                                copy::action::REMOVE,
                                true,
                            )
                            .clicked()
                            {
                                remove = Some(index);
                            }
                        });
                    });
                });
        });

        if let Some(draft) = &mut self.screens.job_editor.draft {
            if let Some(index) = remove {
                draft.sources.remove(index);
            }
            if let Some(index) = toggle_symlinks {
                if let Some(source) = draft.sources.get_mut(index) {
                    source.follow_symlinks = !source.follow_symlinks;
                }
            }
            if let Some(index) = toggle_onefs {
                if let Some(source) = draft.sources.get_mut(index) {
                    source.one_filesystem = !source.one_filesystem;
                }
            }
        }

        ui.add_space(space::L);
        ui.horizontal(|ui| {
            if Button::secondary(copy::job::SOURCES_ADD).icon(Icon::Plus).show(ui).clicked() {
                self.add_source_via_picker();
            }
        });
        if let Some(message) = report.for_field(Field::Sources) {
            ui.add_space(space::M);
            widgets::text(ui, message, Type::Small, t.danger.tint_text);
        }
    }

    fn add_source_via_picker(&mut self) {
        let picked = rfd::FileDialog::new().set_title(copy::job::SOURCES_ADD).pick_folders();
        let Some(paths) = picked else {
            return;
        };
        let existing: Vec<Source> =
            self.screens.job_editor.draft.as_ref().map(|d| d.sources.clone()).unwrap_or_default();
        let mut rejected: Vec<String> = Vec::new();
        let mut added: Vec<Source> = Vec::new();
        for path in paths {
            if existing.iter().any(|s| s.path == path) {
                rejected.push(copy::job::SOURCES_DUP.to_string());
                continue;
            }
            if let Some(parent) = existing.iter().find(|s| path.starts_with(&s.path)) {
                rejected.push(copy::job_sources_child(&parent.path.to_string_lossy()));
                continue;
            }
            added.push(Source::new(path));
        }
        if let Some(draft) = &mut self.screens.job_editor.draft {
            draft.sources.extend(added);
        }
        for message in rejected {
            self.toasts.warning(message);
        }
    }

    /// Folders dropped onto the window land in the open job's source list.
    /// An additive affordance only (L15) — never the only way to add one.
    pub fn accept_dropped_folders(&mut self, paths: Vec<std::path::PathBuf>) {
        let Some(draft) = &mut self.screens.job_editor.draft else {
            return;
        };
        let mut added = 0;
        for path in paths {
            if path.is_dir() && !draft.sources.iter().any(|s| s.path == path) {
                draft.sources.push(Source::new(path));
                added += 1;
            }
        }
        if added > 0 {
            self.toasts.success(format!("{added} folders added"));
        }
    }

    // -- tab 2: destinations, the fan-out ----------------------------------

    fn job_tab_destinations(&mut self, ui: &mut Ui, report: &validation::Report) {
        let t = theme::tokens(ui.ctx());
        let now = Utc::now();

        if self.data.destinations.is_empty() {
            let (add, _) =
                widgets::empty_state(ui, Icon::HardDrive, &copy::empty::DESTINATIONS_INJOB, None);
            if add {
                self.go(Route::NewDestination);
            }
            return;
        }

        let ticked: Vec<Uuid> = self
            .screens
            .job_editor
            .draft
            .as_ref()
            .map(|d| d.destination_ids.clone())
            .unwrap_or_default();
        let ordered: Vec<superbackup_core::model::Destination> =
            viewmodel::order_destinations(&self.data.destinations, &ticked)
                .into_iter()
                .cloned()
                .collect();

        let mut toggled: Option<Uuid> = None;
        let mut menu: Option<(&'static str, Uuid)> = None;
        for destination in &ordered {
            let checked = ticked.contains(&destination.id);
            let enabled = destination.enabled;
            let alpha = if enabled { 1.0 } else { 0.6 };
            let frame = widgets::card_tinted(ui, None, None, |ui| {
                ui.set_height(32.0);
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let mut on = checked;
                    if widgets::checkbox(ui, &mut on, "", None, enabled).clicked() {
                        toggled = Some(destination.id);
                    }
                    ui.add_space(space::M);
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                    Icon::for_destination_kind(&destination.kind).paint(
                        ui.painter(),
                        rect,
                        theme::alpha(t.text_secondary, alpha),
                    );
                    ui.add_space(space::L);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = space::XXS;
                        widgets::text(
                            ui,
                            &destination.name,
                            Type::BodyStrong,
                            theme::alpha(t.text_primary, alpha),
                        );
                        let location = destination_location(&self.data, destination);
                        let width = (ui.available_width() - 220.0).max(120.0);
                        widgets::elided(ui, &location, Type::MonoSmall, t.text_muted, width, false);
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        widgets::overflow_menu(
                            ui,
                            ("job-dest", destination.id),
                            "More actions for this destination",
                            |ui| {
                                if widgets::menu_item(ui, copy::action::VERIFY_NOW, true) {
                                    menu = Some(("verify", destination.id));
                                }
                                if widgets::menu_item(ui, "Edit destination…", true) {
                                    menu = Some(("edit", destination.id));
                                }
                                if widgets::menu_item(ui, "Browse snapshots…", true) {
                                    menu = Some(("browse", destination.id));
                                }
                            },
                        );
                        // A destination that is filled by copying another is
                        // not doing the same work as the rest of the list, and
                        // the difference decides whether ticking it is even
                        // valid on its own.
                        if let Some(source_id) = destination.replicate_from {
                            let source = self
                                .data
                                .destination(&source_id)
                                .map(|d| d.name.clone())
                                .unwrap_or_else(|| copy::chain::CHAIN_BADGE.to_string());
                            widgets::neutral_badge(
                                ui,
                                &copy::chain::chain_line(&source),
                                Some(Icon::Copy),
                            );
                        }
                        if !enabled {
                            widgets::neutral_badge(ui, copy::badge::DISABLED, Some(Icon::Pause));
                        } else {
                            let failed = self.screens.destinations.failed_probe(destination.id);
                            match viewmodel::verification(destination, now, failed) {
                                viewmodel::Verification::Recent(label) => {
                                    widgets::badge(ui, t.success, Some(Icon::CheckCircle), &label);
                                }
                                viewmodel::Verification::Old(label) => {
                                    widgets::neutral_badge(ui, &label, None);
                                }
                                viewmodel::Verification::Never => {
                                    widgets::badge(
                                        ui,
                                        t.warning,
                                        Some(Icon::AlertTriangle),
                                        copy::job::DEST_NEVER_VERIFIED,
                                    );
                                }
                                viewmodel::Verification::Unreachable => {
                                    widgets::badge(
                                        ui,
                                        t.danger,
                                        Some(Icon::XOctagon),
                                        copy::job::DEST_UNREACHABLE,
                                    );
                                }
                            }
                        }
                    });
                });
            });
            if !enabled {
                frame.response.on_hover_text(copy::job::DEST_DISABLED_ROW);
            }
            ui.add_space(space::M);
        }

        if let Some(id) = toggled {
            // Ticking a replica pulls in the chain it depends on. Without it
            // the copy would be made from whatever the previous run left
            // behind and still report success, so the alternative to adding
            // the source is refusing to save — and telling someone to go and
            // tick another box is worse than ticking it and saying so.
            let mut chain: Vec<Uuid> = Vec::new();
            let mut cursor = Some(id);
            for _ in 0..=superbackup_core::model::MAX_REPLICATION_DEPTH {
                let Some(current) = cursor else { break };
                let Some(destination) = self.data.destination(&current) else { break };
                let Some(parent) = destination.replicate_from else { break };
                if chain.contains(&parent) {
                    break;
                }
                chain.push(parent);
                cursor = Some(parent);
            }

            let mut added: Vec<String> = Vec::new();
            if let Some(draft) = &mut self.screens.job_editor.draft {
                if draft.destination_ids.contains(&id) {
                    // Removing only removes what was asked for. A source may
                    // well be wanted for its own sake.
                    draft.destination_ids.retain(|d| d != &id);
                } else {
                    draft.destination_ids.push(id);
                    for parent in chain {
                        if !draft.destination_ids.contains(&parent) {
                            draft.destination_ids.push(parent);
                            added.push(parent.to_string());
                        }
                    }
                }
            }
            for parent in added {
                if let Ok(uuid) = parent.parse::<Uuid>() {
                    let name = self
                        .data
                        .destination(&uuid)
                        .map(|d| d.name.clone())
                        .unwrap_or_else(|| uuid.to_string());
                    self.toasts.info(copy::toast_chain_source_added(&name));
                }
            }
        }

        if let Some(message) = report.for_field(Field::Destinations) {
            ui.add_space(space::M);
            widgets::banner(ui, widgets::BannerKind::Danger, message, None, |_| {});
        }

        // A job that writes to both a repository and a mirror is worth one
        // sentence, because the two are not the same kind of copy.
        let ticked_kinds: Vec<&superbackup_core::model::DestinationKind> = self
            .data
            .destinations
            .iter()
            .filter(|d| ticked.contains(&d.id))
            .map(|d| &d.kind)
            .collect();
        let has_repo = ticked_kinds.iter().any(|k| k.is_repository());
        let has_mirror = ticked_kinds.iter().any(|k| !k.is_repository());
        // A containers or WSL backup is refused by a plain copy, before
        // anything is stopped: say so here, where it is ticked.
        let guarded = self.screens.job_editor.draft.as_ref().is_some_and(|d| {
            matches!(
                d.content,
                superbackup_core::model::JobContent::Containers
                    | superbackup_core::model::JobContent::Wsl
            )
        });
        let plain = self
            .data
            .destinations
            .iter()
            .find(|d| ticked.contains(&d.id) && !d.kind.is_repository())
            .map(|d| d.name.clone());
        if let (true, Some(name)) = (guarded, &plain) {
            ui.add_space(space::L);
            widgets::banner(
                ui,
                widgets::BannerKind::Danger,
                &crate::gui::copy_sections::backup::plain_ticked(name),
                None,
                |_| {},
            );
        } else if has_repo && has_mirror {
            ui.add_space(space::L);
            widgets::banner(
                ui,
                widgets::BannerKind::Info,
                copy::job::DEST_MIXED_WARNING,
                None,
                |_| {},
            );
        }

        ui.add_space(space::XL);
        if Button::secondary(copy::job::DEST_NEW).icon(Icon::Plus).show(ui).clicked() {
            self.go(Route::NewDestination);
        }

        widgets::form_group(ui, "When a destination fails", None);
        if let Some(draft) = &mut self.screens.job_editor.draft {
            let mut on = draft.continue_on_destination_error;
            if widgets::toggle(
                ui,
                &mut on,
                copy::job::DEST_CONTINUE_ON_ERROR,
                Some(copy::job::DEST_CONTINUE_BODY),
                true,
            )
            .clicked()
            {
                draft.continue_on_destination_error = on;
            }
        }

        match menu {
            Some(("verify", id)) => self.request_verify(id),
            Some(("edit", id)) => self.go(Route::DestinationEditor(id)),
            Some(("browse", _)) => self.go(Route::Restore),
            _ => {}
        }
    }

    // -- tab 3: schedule ----------------------------------------------------

    fn job_tab_schedule(&mut self, ui: &mut Ui, report: &validation::Report) {
        let t = theme::tokens(ui.ctx());
        let now = Utc::now();
        let global_metered = self.data.settings.skip_on_metered;
        let global_battery = self.data.settings.skip_on_battery;
        let capabilities = superbackup_core::platform::capabilities();
        let limitations = superbackup_core::platform::limitations();
        let mut cron_help = false;

        let Some(draft) = &mut self.screens.job_editor.draft else {
            return;
        };

        // In the order they are drawn; the number is the schedule's index.
        // Work hours was the wizard's, and is a cron expression underneath.
        let options: [(usize, &str, Option<&str>); 7] = [
            (0, copy::job::SCHEDULE_MANUAL, Some(copy::job::SCHEDULE_MANUAL_BODY)),
            (1, copy::job::SCHEDULE_INTERVAL, None),
            (WORK_HOURS, copy::job::SCHEDULE_WORKHOURS, Some(words::WORK_HOURS_CRON_NOTE)),
            (2, copy::job::SCHEDULE_DAILY, None),
            (3, copy::job::SCHEDULE_WEEKLY, None),
            (4, copy::job::SCHEDULE_CRON, None),
            (5, copy::job::SCHEDULE_ONCHANGE, Some(copy::job::SCHEDULE_ONCHANGE_BODY)),
        ];
        let current = schedule_index(&draft.schedule);

        for (index, label, helper) in options {
            if widgets::radio(ui, current == index, label, helper, true).clicked() {
                draft.schedule = default_schedule(index, &draft.schedule);
            }
            if current == index && index != WORK_HOURS {
                ui.horizontal(|ui| {
                    ui.add_space(28.0);
                    ui.vertical(|ui| {
                        schedule_controls(
                            ui,
                            &mut draft.schedule,
                            report,
                            &mut self.screens.job_editor.schedule_time,
                            &mut cron_help,
                        );
                    });
                });
            }
            ui.add_space(space::M);
        }

        // The always-visible summary strip: computed from the edited schedule,
        // not the saved one.
        ui.add_space(space::L);
        let runs = viewmodel::next_runs(&draft.schedule, now, 5);
        let summary = if runs.is_empty() {
            copy::job::SCHEDULE_NEXT_NONE.to_string()
        } else {
            copy::job_schedule_next_five(
                &runs.iter().map(|r| format::absolute(*r)).collect::<Vec<_>>().join(", "),
            )
        };
        egui::Frame::new()
            .fill(t.bg_raised)
            .corner_radius(crate::gui::theme::radius::CONTROL)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                widgets::paragraph(ui, summary, Type::Small, t.text_secondary);
            });

        widgets::form_group(ui, copy::job::CONDITIONS_TITLE, None);

        // Honest platform behaviour: a switch that does nothing here is greyed
        // out with the reason, not offered.
        let metered_reason = if capabilities.metered_detection {
            None
        } else {
            limitations.iter().find(|l| l.area == "power").map(|l| l.message.clone())
        };
        let mut metered = global_metered;
        match &metered_reason {
            Some(reason) => {
                ui.add_enabled_ui(false, |ui| {
                    widgets::toggle(
                        ui,
                        &mut metered,
                        copy::job::CONDITIONS_METERED,
                        Some(reason),
                        false,
                    );
                });
            }
            None => {
                widgets::toggle(
                    ui,
                    &mut metered,
                    copy::job::CONDITIONS_METERED,
                    Some(copy::job::CONDITIONS_USING_GLOBAL),
                    true,
                );
            }
        }
        ui.add_space(space::L);
        let mut battery = global_battery;
        widgets::toggle(
            ui,
            &mut battery,
            copy::job::CONDITIONS_BATTERY,
            Some(copy::job::CONDITIONS_USING_GLOBAL),
            capabilities.battery_detection,
        );

        if cron_help {
            self.open_modal(Modal::CronHelp);
        }
    }

    // -- tab 4: exclusions --------------------------------------------------

    fn job_tab_exclusions(&mut self, ui: &mut Ui, report: &validation::Report) {
        let t = theme::tokens(ui.ctx());
        let mut apply_defaults = false;
        let mut clear_all = false;
        ui.horizontal(|ui| {
            if Button::ghost(copy::job::EXCL_SELECT_DEFAULTS).show(ui).clicked() {
                apply_defaults = true;
            }
            if Button::ghost(copy::job::EXCL_CLEAR_ALL).show(ui).clicked() {
                clear_all = true;
            }
        });
        ui.add_space(space::L);

        let expanded = self.screens.job_editor.expanded_preset;
        let mut toggle_expanded: Option<usize> = None;
        let mut toggle_preset: Option<ExclusionPreset> = None;

        let selected: Vec<ExclusionPreset> = self
            .screens
            .job_editor
            .draft
            .as_ref()
            .map(|d| d.exclusions.presets.clone())
            .unwrap_or_default();

        for (index, preset) in ExclusionPreset::all().iter().enumerate() {
            let checked = selected.contains(preset);
            let risky = preset.is_risky();
            widgets::row_card(ui, risky.then(|| theme::alpha(t.warning.tint_bg, 0.3)), |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.horizontal_top(|ui| {
                    let mut on = checked;
                    if widgets::checkbox(ui, &mut on, "", None, true).clicked() {
                        toggle_preset = Some(*preset);
                    }
                    ui.add_space(space::M);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.horizontal(|ui| {
                            if risky {
                                let (rect, response) =
                                    ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                Icon::AlertTriangle.paint(ui.painter(), rect, t.warning.mark);
                                response.on_hover_text(copy::job::EXCL_RISKY);
                                ui.add_space(space::XS);
                            }
                            widgets::text(ui, preset.title(), Type::BodyStrong, t.text_primary);
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let label = copy::job_excl_patterns_count(preset.patterns().len());
                                if widgets::link(ui, &label).clicked() {
                                    toggle_expanded = Some(index);
                                }
                            });
                        });
                        // The rationale is the model's own string, verbatim,
                        // so the CLI and the window never disagree.
                        widgets::paragraph_at(
                            ui,
                            preset.matches_description(),
                            Type::Small,
                            t.text_secondary,
                            (ui.available_width() - 8.0).max(200.0),
                        );
                        widgets::paragraph_at(
                            ui,
                            preset.rationale(),
                            Type::Small,
                            t.text_muted,
                            (ui.available_width() - 8.0).max(200.0),
                        );
                        widgets::paragraph_at(
                            ui,
                            preset.patterns().join("   "),
                            Type::MonoSmall,
                            t.text_muted,
                            (ui.available_width() - 8.0).max(200.0),
                        );
                        if expanded == Some(index) {
                            ui.add_space(space::XS);
                            for pattern in preset.patterns() {
                                widgets::text(ui, *pattern, Type::MonoSmall, t.text_muted);
                            }
                        }
                    });
                });
            });
            ui.add_space(space::M);
        }

        if let Some(index) = toggle_expanded {
            self.screens.job_editor.expanded_preset =
                if expanded == Some(index) { None } else { Some(index) };
        }

        if let Some(draft) = &mut self.screens.job_editor.draft {
            if let Some(preset) = toggle_preset {
                if draft.exclusions.presets.contains(&preset) {
                    draft.exclusions.presets.retain(|p| p != &preset);
                } else {
                    draft.exclusions.presets.push(preset);
                }
            }
            if apply_defaults {
                let patterns = draft.exclusions.patterns.clone();
                draft.exclusions = ExclusionSet::developer_defaults();
                draft.exclusions.patterns = patterns;
            }
            if clear_all {
                draft.exclusions.presets.clear();
            }
        }
        if apply_defaults {
            let count = self
                .screens
                .job_editor
                .draft
                .as_ref()
                .map(|d| d.exclusions.effective_patterns().len())
                .unwrap_or(0);
            self.toasts.success(copy::job_excl_defaults_applied(count));
        }

        widgets::form_group(ui, "Additional options", None);
        if let Some(draft) = &mut self.screens.job_editor.draft {
            let mut gitignore = draft.exclusions.use_gitignore;
            if widgets::toggle(
                ui,
                &mut gitignore,
                copy::job::EXCL_GITIGNORE,
                Some(copy::job::EXCL_GITIGNORE_BODY),
                true,
            )
            .clicked()
            {
                draft.exclusions.use_gitignore = gitignore;
            }
            ui.add_space(space::L);
            let mut unreadable = draft.exclusions.skip_unreadable_files;
            if widgets::toggle(
                ui,
                &mut unreadable,
                copy::job::EXCL_UNREADABLE,
                Some(copy::job::EXCL_UNREADABLE_BODY),
                true,
            )
            .clicked()
            {
                draft.exclusions.skip_unreadable_files = unreadable;
            }
            ui.add_space(space::L);
            let mut cachedir = draft.exclusions.respect_cachedir_tag;
            if widgets::toggle(
                ui,
                &mut cachedir,
                copy::job::EXCL_CACHEDIR,
                Some(copy::job::EXCL_CACHEDIR_BODY),
                true,
            )
            .clicked()
            {
                draft.exclusions.respect_cachedir_tag = cachedir;
            }
            ui.add_space(space::L);
            let mut limit_on = draft.exclusions.max_file_size_mb.is_some();
            if widgets::checkbox(
                ui,
                &mut limit_on,
                copy::job::EXCL_MAX_SIZE,
                Some(copy::job::EXCL_MAX_SIZE_BODY),
                true,
            )
            .clicked()
            {
                draft.exclusions.max_file_size_mb = if limit_on { Some(1024) } else { None };
            }
            if let Some(mb) = &mut draft.exclusions.max_file_size_mb {
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    let mut value = (*mb).min(u32::MAX as u64) as u32;
                    widgets::number(
                        ui,
                        &mut value,
                        1..=1_048_576,
                        copy::job::EXCL_MAX_SIZE_UNIT,
                        true,
                        copy::job::EXCL_MAX_SIZE,
                    );
                    *mb = value as u64;
                });
            }
        }

        widgets::form_group(ui, copy::job::EXCL_CUSTOM, Some(copy::job::EXCL_CUSTOM_BODY));
        let mut patterns_text = self.screens.job_editor.patterns_text.clone();
        widgets::Field::new()
            .width(ui.available_width().min(819.0))
            .rows(6)
            .mono()
            .placeholder(copy::job::EXCL_CUSTOM_PLACEHOLDER)
            .error(report.for_field(Field::Patterns))
            .show(ui, &mut patterns_text);
        if patterns_text != self.screens.job_editor.patterns_text {
            self.screens.job_editor.patterns_text = patterns_text.clone();
            if let Some(draft) = &mut self.screens.job_editor.draft {
                draft.exclusions.patterns = patterns_text
                    .lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect();
            }
        }

        let effective: Vec<String> = self
            .screens
            .job_editor
            .draft
            .as_ref()
            .map(|d| d.exclusions.effective_patterns())
            .unwrap_or_default();
        ui.add_space(space::XL);
        let label = copy::job_excl_show_effective(effective.len());
        if widgets::link(ui, &label).clicked() {
            self.screens.job_editor.show_effective = !self.screens.job_editor.show_effective;
        }
        if self.screens.job_editor.show_effective {
            ui.add_space(space::M);
            widgets::code_block(ui, &effective.join("\n"), 240.0, None);
        }

        // The impact strip. The estimate is a daemon-side walk, so until the
        // protocol carries one this states what it can rather than guessing.
        ui.add_space(space::XL);
        egui::Frame::new()
            .fill(t.bg_raised)
            .corner_radius(crate::gui::theme::radius::CONTROL)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                widgets::text(ui, copy::job::EXCL_IMPACT_FAILED, Type::Small, t.text_muted);
            });
    }

    // -- section 5: retention ------------------------------------------------

    fn job_tab_retention(&mut self, ui: &mut Ui, report: &validation::Report) {
        let t = theme::tokens(ui.ctx());
        let Some(draft) = &mut self.screens.job_editor.draft else {
            return;
        };
        let per_destination = draft.retention.is_none();
        if widgets::radio(ui, per_destination, copy::job::RETENTION_PER_DEST, None, true).clicked()
        {
            draft.retention = None;
        }
        if widgets::radio(ui, !per_destination, copy::job::RETENTION_CUSTOM, None, true).clicked() {
            draft.retention = Some(RetentionPolicy::default());
        }
        if let Some(policy) = &mut draft.retention {
            ui.horizontal(|ui| {
                ui.add_space(28.0);
                ui.vertical(|ui| {
                    retention_grid(ui, policy);
                    ui.add_space(space::M);
                    widgets::paragraph_at(
                        ui,
                        copy::job_retention_summary(
                            policy.keep_latest,
                            policy.keep_hourly,
                            policy.keep_daily,
                            policy.keep_weekly,
                            policy.keep_monthly,
                            policy.keep_annual,
                        ),
                        Type::Small,
                        t.text_secondary,
                        520.0,
                    );
                    if let Some(message) = report.for_field(Field::Retention) {
                        ui.add_space(space::S);
                        widgets::text(ui, message, Type::Small, t.danger.tint_text);
                    }
                    ui.add_space(space::S);
                    widgets::paragraph_at(
                        ui,
                        copy::job::RETENTION_MIRROR_NOTE,
                        Type::Small,
                        t.text_muted,
                        520.0,
                    );
                });
            });
        }
    }

    // -- section 6: retry, and what else decides how a run goes ---------------

    fn job_tab_retry(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let global = self.data.settings.bandwidth.clone();

        // Coming back for what a run could not read.
        widgets::text(ui, copy::job::RETRY_GROUP, Type::H3, t.text_primary);
        ui.add_space(space::M);
        if let Some(draft) = &mut self.screens.job_editor.draft {
            let mut on = draft.retry.enabled;
            if widgets::toggle(ui, &mut on, copy::job::RETRY_ON, Some(copy::job::RETRY_BODY), true)
                .clicked()
            {
                draft.retry.enabled = on;
            }
            if draft.retry.enabled {
                ui.add_space(space::M);
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    widgets::text(ui, copy::job::RETRY_EVERY, Type::Body, t.text_secondary);
                    ui.add_space(space::M);
                    widgets::number(
                        ui,
                        &mut draft.retry.after_minutes,
                        1..=1440,
                        copy::job::RETRY_EVERY_UNIT,
                        true,
                        copy::job::RETRY_EVERY,
                    );
                });
                ui.add_space(space::M);
                ui.horizontal(|ui| {
                    ui.add_space(24.0);
                    widgets::text(ui, copy::job::RETRY_ATTEMPTS, Type::Body, t.text_secondary);
                    ui.add_space(space::M);
                    widgets::number(
                        ui,
                        &mut draft.retry.max_attempts,
                        0..=100,
                        copy::job::RETRY_ATTEMPTS_UNIT,
                        true,
                        copy::job::RETRY_ATTEMPTS,
                    );
                });
                ui.add_space(space::S);
                widgets::paragraph_at(
                    ui,
                    copy::job::RETRY_ATTEMPTS_BODY,
                    Type::Small,
                    t.text_muted,
                    560.0,
                );
            }
        }

        let Some(draft) = &mut self.screens.job_editor.draft else {
            return;
        };

        widgets::form_group(ui, words::TIMEOUT_GROUP, None);
        let mut timeout_on = draft.timeout_minutes.is_some();
        if widgets::checkbox(ui, &mut timeout_on, copy::job::TIMEOUT, None, true).clicked() {
            draft.timeout_minutes = if timeout_on { Some(120) } else { None };
        }
        if let Some(minutes) = &mut draft.timeout_minutes {
            ui.horizontal(|ui| {
                ui.add_space(24.0);
                widgets::number(
                    ui,
                    minutes,
                    1..=1440,
                    copy::job::TIMEOUT_UNIT,
                    true,
                    copy::job::TIMEOUT,
                );
            });
        }
        ui.add_space(space::S);
        widgets::paragraph_at(ui, copy::job::TIMEOUT_BODY, Type::Small, t.text_muted, 560.0);

        widgets::form_group(ui, copy::job::BANDWIDTH_TITLE, None);
        let overriding = draft.bandwidth.is_some();
        if widgets::radio(ui, !overriding, copy::job::BANDWIDTH_GLOBAL, None, true).clicked() {
            draft.bandwidth = None;
        }
        if widgets::radio(ui, overriding, copy::job::BANDWIDTH_CUSTOM, None, true).clicked() {
            draft.bandwidth = Some(global.clone());
        }
        if let Some(bandwidth) = &mut draft.bandwidth {
            ui.horizontal(|ui| {
                ui.add_space(28.0);
                ui.vertical(|ui| {
                    // The same control Settings uses. This screen kept its own
                    // plain number box when the slider was added, so a limit
                    // set here was still typed rather than dragged.
                    widgets::bandwidth_control(
                        ui,
                        "job-bw-up",
                        copy::job::BANDWIDTH_UPLOAD,
                        &mut bandwidth.upload_kbps,
                    );
                    ui.add_space(space::L);
                    widgets::bandwidth_control(
                        ui,
                        "job-bw-down",
                        copy::job::BANDWIDTH_DOWNLOAD,
                        &mut bandwidth.download_kbps,
                    );
                });
            });
        }
        ui.add_space(space::M);
        widgets::text(
            ui,
            copy::job_bandwidth_current_global(
                &format::kbps(global.upload_kbps),
                &format::kbps(global.download_kbps),
            ),
            Type::Small,
            t.text_muted,
        );
        ui.add_space(space::XS);
        widgets::paragraph_at(ui, copy::job::BANDWIDTH_NO_WINDOW, Type::Small, t.text_muted, 560.0);

        widgets::form_group(ui, copy::job::HOOKS_TITLE, None);
        widgets::banner(ui, widgets::BannerKind::Warning, copy::job::HOOKS_WARNING, None, |_| {});
        ui.add_space(space::L);
        let mut before = draft.hooks.before.clone().unwrap_or_default();
        widgets::Field::new().label(copy::job::HOOKS_BEFORE).mono().show(ui, &mut before);
        draft.hooks.before = (!before.trim().is_empty()).then_some(before);
        ui.add_space(space::M);
        let mut abort = draft.hooks.abort_on_before_failure;
        if widgets::checkbox(ui, &mut abort, copy::job::HOOKS_ABORT, None, true).clicked() {
            draft.hooks.abort_on_before_failure = abort;
        }
        ui.add_space(space::L);
        let mut success = draft.hooks.after_success.clone().unwrap_or_default();
        widgets::Field::new().label(copy::job::HOOKS_AFTER_SUCCESS).mono().show(ui, &mut success);
        draft.hooks.after_success = (!success.trim().is_empty()).then_some(success);
        ui.add_space(space::L);
        let mut failure = draft.hooks.after_failure.clone().unwrap_or_default();
        widgets::Field::new().label(copy::job::HOOKS_AFTER_FAILURE).mono().show(ui, &mut failure);
        draft.hooks.after_failure = (!failure.trim().is_empty()).then_some(failure);
        ui.add_space(space::L);
        widgets::paragraph_at(ui, copy::job::HOOKS_ENV, Type::Small, t.text_muted, 560.0);
    }
}

/// A row of the sub-navigation that destroys something: the icon and the
/// label in the danger colour.
fn danger_row(ui: &mut Ui, icon: Icon, label: &str) -> egui::Response {
    let t = theme::tokens(ui.ctx());
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), size::RAIL_ITEM_H), Sense::click());
    if ui.is_rect_visible(rect) {
        if response.hovered() {
            ui.painter().rect_filled(rect, radius::CONTROL, t.bg_surface_hover);
        }
        if response.has_focus() {
            widgets::focus_ring(ui, rect, radius::CONTROL);
        }
        icon.paint(
            ui.painter(),
            Rect::from_min_size(
                Pos2::new(rect.left() + 10.0, rect.center().y - 8.0),
                Vec2::splat(16.0),
            ),
            t.danger.mark,
        );
        let galley = widgets::galley(ui, label, Type::Body, t.danger.tint_text);
        let height = galley.size().y;
        ui.painter().galley(
            Pos2::new(rect.left() + 10.0 + 16.0 + 10.0, rect.center().y - height / 2.0),
            galley,
            t.danger.tint_text,
        );
    }
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    response
}

pub fn retention_grid(ui: &mut Ui, policy: &mut RetentionPolicy) {
    let fields: [(&str, &mut u32); 6] = [
        (copy::job::RETENTION_LATEST, &mut policy.keep_latest),
        (copy::job::RETENTION_HOURLY, &mut policy.keep_hourly),
        (copy::job::RETENTION_DAILY, &mut policy.keep_daily),
        (copy::job::RETENTION_WEEKLY, &mut policy.keep_weekly),
        (copy::job::RETENTION_MONTHLY, &mut policy.keep_monthly),
        (copy::job::RETENTION_ANNUAL, &mut policy.keep_annual),
    ];
    let t = theme::tokens(ui.ctx());
    let mut iter = fields.into_iter();
    for _ in 0..2 {
        ui.horizontal(|ui| {
            for _ in 0..3 {
                if let Some((label, value)) = iter.next() {
                    ui.allocate_ui_with_layout(
                        Vec2::new(120.0, 52.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            widgets::text(ui, label, Type::Small, t.text_secondary);
                            widgets::number(ui, value, 0..=10_000, "", true, label);
                        },
                    );
                }
            }
        });
        ui.add_space(space::M);
    }
    ui.horizontal(|ui| {
        widgets::number(
            ui,
            &mut policy.maintenance_every_n_runs,
            0..=1_000,
            copy::job::RETENTION_MAINTENANCE_UNIT,
            true,
            copy::job::RETENTION_MAINTENANCE,
        );
    });
}

/// The index of "work hours" among the schedules: after the six the model
/// has, because it is one of them — cron — with a particular expression.
const WORK_HOURS: usize = 6;

fn schedule_index(schedule: &Schedule) -> usize {
    match schedule {
        Schedule::Manual => 0,
        Schedule::Interval { .. } => 1,
        Schedule::Daily { .. } => 2,
        Schedule::Weekly { .. } => 3,
        // Recognised by its shape, or selecting it would not stick.
        Schedule::Cron { expression } if expression == WORK_HOURS_CRON => WORK_HOURS,
        Schedule::Cron { .. } => 4,
        Schedule::OnChange { .. } => 5,
    }
}

fn default_schedule(index: usize, current: &Schedule) -> Schedule {
    let times = match current {
        Schedule::Daily { times } | Schedule::Weekly { times, .. } => times.clone(),
        _ => vec![TimeOfDay { hour: 2, minute: 0 }],
    };
    match index {
        0 => Schedule::Manual,
        1 => Schedule::Interval { minutes: 60 },
        2 => Schedule::Daily { times },
        3 => Schedule::Weekly { weekdays: vec![0], times },
        4 => Schedule::Cron { expression: "0 2 * * *".into() },
        5 => Schedule::OnChange { debounce_seconds: 120, min_interval_minutes: 30 },
        _ => Schedule::Cron { expression: WORK_HOURS_CRON.into() },
    }
}

fn schedule_controls(
    ui: &mut Ui,
    schedule: &mut Schedule,
    report: &validation::Report,
    time_input: &mut (u32, u32),
    cron_help: &mut bool,
) {
    let t = theme::tokens(ui.ctx());
    match schedule {
        Schedule::Manual => {}
        Schedule::Interval { minutes } => {
            ui.horizontal(|ui| {
                widgets::number(
                    ui,
                    minutes,
                    1..=10_080,
                    copy::job::SCHEDULE_INTERVAL_UNIT,
                    true,
                    copy::job::SCHEDULE_INTERVAL,
                );
                for (label, value) in [("15m", 15u32), ("30m", 30), ("1h", 60), ("4h", 240)] {
                    if Button::ghost(label).compact().show(ui).clicked() {
                        *minutes = value;
                    }
                }
            });
            if *minutes < 15 {
                ui.add_space(space::S);
                widgets::text(
                    ui,
                    copy::job::SCHEDULE_INTERVAL_WARN,
                    Type::Small,
                    t.warning.tint_text,
                );
            }
        }
        Schedule::Daily { times } => time_chips(ui, times, time_input, report),
        Schedule::Weekly { weekdays, times } => {
            ui.horizontal(|ui| {
                for (index, label) in format::WEEKDAY_SHORT.iter().enumerate() {
                    let on = weekdays.contains(&(index as u8));
                    let button = if on {
                        Button::primary(&label[..2])
                    } else {
                        Button::secondary(&label[..2])
                    };
                    if button.min_width(36.0).show(ui).clicked() {
                        if on {
                            weekdays.retain(|d| *d != index as u8);
                        } else {
                            weekdays.push(index as u8);
                        }
                    }
                }
            });
            if let Some(message) = report.for_field(Field::ScheduleWeekdays) {
                ui.add_space(space::S);
                widgets::text(ui, message, Type::Small, t.danger.tint_text);
            }
            ui.add_space(space::M);
            time_chips(ui, times, time_input, report);
        }
        Schedule::Cron { expression } => {
            widgets::Field::new()
                .width(400.0)
                .mono()
                .error(report.for_field(Field::Cron))
                .show(ui, expression);
            ui.add_space(space::S);
            match validation::parse_cron(expression) {
                Ok(()) => {
                    let runs = viewmodel::next_runs(schedule, Utc::now(), 5);
                    let text = if runs.is_empty() {
                        "The daemon works out when a cron schedule fires.".to_string()
                    } else {
                        copy::job_schedule_next_five(
                            &runs
                                .iter()
                                .map(|r| format::absolute(*r))
                                .collect::<Vec<_>>()
                                .join(", "),
                        )
                    };
                    widgets::paragraph_at(ui, text, Type::Small, t.text_muted, 520.0);
                }
                Err(message) => {
                    widgets::paragraph_at(ui, message, Type::Small, t.danger.tint_text, 520.0);
                }
            }
            ui.add_space(space::S);
            if widgets::link(ui, copy::job::SCHEDULE_CRON_HELP).clicked() {
                *cron_help = true;
            }
        }
        Schedule::OnChange { debounce_seconds, min_interval_minutes } => {
            ui.horizontal(|ui| {
                widgets::text(ui, copy::job::SCHEDULE_DEBOUNCE, Type::Small, t.text_secondary);
                widgets::number(
                    ui,
                    debounce_seconds,
                    5..=3_600,
                    copy::job::SCHEDULE_DEBOUNCE_UNIT,
                    true,
                    copy::job::SCHEDULE_DEBOUNCE,
                );
            });
            ui.add_space(space::M);
            ui.horizontal(|ui| {
                widgets::text(ui, copy::job::SCHEDULE_MIN_INTERVAL, Type::Small, t.text_secondary);
                widgets::number(
                    ui,
                    min_interval_minutes,
                    1..=1_440,
                    copy::job::SCHEDULE_MIN_UNIT,
                    true,
                    copy::job::SCHEDULE_MIN_INTERVAL,
                );
            });
        }
    }
}

fn time_chips(
    ui: &mut Ui,
    times: &mut Vec<TimeOfDay>,
    input: &mut (u32, u32),
    report: &validation::Report,
) {
    let t = theme::tokens(ui.ctx());
    let mut remove: Option<usize> = None;
    ui.horizontal_wrapped(|ui| {
        for (index, time) in times.iter().enumerate() {
            let label = time.to_string();
            if Button::secondary(&label).compact().icon(Icon::Clock).show(ui).clicked() {
                remove = Some(index);
            }
        }
    });
    if let Some(index) = remove {
        times.remove(index);
    }
    ui.add_space(space::M);
    ui.horizontal(|ui| {
        widgets::number(ui, &mut input.0, 0..=23, "h", true, "Hour");
        widgets::number(ui, &mut input.1, 0..=59, "m", true, "Minute");
        if Button::secondary(copy::job::SCHEDULE_ADD_TIME).show(ui).clicked() {
            let candidate = TimeOfDay { hour: input.0 as u8, minute: input.1 as u8 };
            if times.len() < 24 && !times.contains(&candidate) {
                times.push(candidate);
                times.sort();
            }
        }
    });
    if let Some(message) = report.for_field(Field::ScheduleTimes) {
        ui.add_space(space::S);
        widgets::text(ui, message, Type::Small, t.danger.tint_text);
    }
}

/// `S3 bucket · storj-backups / superbackup/andreas-pc/` or the path.
pub fn destination_location(
    data: &crate::gui::data::Data,
    destination: &superbackup_core::model::Destination,
) -> String {
    use superbackup_core::model::DestinationKind as K;
    match &destination.kind {
        K::S3 { provider_id, bucket, prefix, .. } => {
            let provider = data
                .provider(provider_id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| copy::state::UNKNOWN.to_string());
            format!("{} · {} / {}{}", destination.kind.label(), provider, bucket, prefix)
        }
        other => match other.local_path() {
            Some(path) => format!("{} · {}", other.label(), path.to_string_lossy()),
            None => other.label().to_string(),
        },
    }
}
