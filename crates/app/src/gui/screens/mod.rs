//! One module per screen. Each owns its own ephemeral state — search text,
//! sort order, expanded rows — and reads everything else from `Data`.
//!
//! Screens are written as `impl App` blocks so that a screen can call the
//! app's own intents (`request_run`, `go`, `open_modal`) without threading a
//! second borrow through every function.

pub mod about;
pub mod activity;
pub mod appearance;
pub mod backup;
pub mod containers;
pub mod credentials;
pub mod dashboard;
pub mod destination_editor;
pub mod destinations;
pub mod engine_restore;
pub mod engines;
pub mod git;
pub mod google_setup;
pub mod job_detail;
pub mod job_editor;
pub mod jobs;
pub mod locked;
pub mod new_destination;
pub mod new_job;
pub mod onboarding;
pub mod preview;
pub mod provider_editor;
pub mod providers;
pub mod restore;
pub mod run_detail;
pub mod settings;
pub mod settings_integrations;
pub mod wsl;

/// Every screen's state, owned by the app.
#[derive(Default)]
pub struct Screens {
    pub jobs: jobs::State,
    pub job_editor: job_editor::State,
    pub destinations: destinations::State,
    pub destination_editor: destination_editor::State,
    pub providers: providers::State,
    pub git: git::State,
    pub credentials: credentials::State,
    pub provider_editor: provider_editor::State,
    pub activity: activity::State,
    pub restore: restore::State,
    pub locked: locked::State,
    pub settings: settings::State,
    pub preview: preview::State,
    pub run_detail: run_detail::State,
    pub job_detail: job_detail::State,
    pub about: about::State,
    pub appearance: appearance::State,
    pub google_setup: google_setup::State,
    pub new_job: new_job::State,
    pub new_destination: new_destination::State,
    pub containers: containers::State,
    pub wsl: wsl::State,
    pub backup: backup::State,
    pub engine_restore: engine_restore::State,
}

/// The number keys that pick an option on a chooser page with `Alt`
/// (`SECTIONS_SPEC.md` §15.4).
pub(crate) const OPTION_KEYS: [egui::Key; 6] = [
    egui::Key::Num1,
    egui::Key::Num2,
    egui::Key::Num3,
    egui::Key::Num4,
    egui::Key::Num5,
    egui::Key::Num6,
];

/// The six `keep_*` values plus the maintenance interval, shared by the job
/// editor and the destination editor so one policy is never edited two ways.
pub fn retention_editor(ui: &mut egui::Ui, policy: &mut superbackup_core::model::RetentionPolicy) {
    job_editor::retention_grid(ui, policy);
}

impl Screens {
    /// True while any screen is waiting on the daemon, so the app keeps asking
    /// for frames while a spinner turns and stops the moment it does not.
    pub fn busy(&self) -> bool {
        self.destinations.busy()
            || self.destination_editor.busy()
            || self.provider_editor.busy()
            || self.restore.busy()
            || self.settings.busy()
            || self.preview.busy()
            || self.git.busy()
            || self.credentials.busy()
            || self.google_setup.waiting()
            || self.engine_restore.busy()
    }
}
