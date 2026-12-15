//! An offscreen rasteriser, so the interface can be looked at rather than
//! merely compiled.
//!
//! egui is a tessellator: `Context::run` produces triangle meshes and a texture
//! atlas, and a backend turns those into pixels. This module is a small
//! software backend — barycentric triangle fill, bilinear texture sampling, and
//! premultiplied blending in linear space, which is what `egui_glow`'s shader
//! does — so a screenshot can be produced with no window, no GPU and no
//! display server.
//!
//! It exists for the design review: `cargo test -p superbackup --test gui_app
//! -- --ignored screenshots` writes `design/screenshots/`.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use egui::{Color32, Context, Pos2, Rect, Vec2};

use super::app::App;
use super::daemon::MockDaemon;
use super::fixtures;
use super::icons::Icon;
use super::nav::{Route, SettingsSection};
use super::screens::google_setup;
use super::theme;
use superbackup_core::google::SetupStep;

/// A bucket listing for the gallery.
///
/// `listed` false with `credentials_ok` true is the scoped-key case: the
/// endpoint verified the signature and then declined to enumerate buckets.
fn sample_buckets(
    listed: bool,
    credentials_ok: bool,
) -> superbackup_core::ipc::protocol::BucketsReply {
    use superbackup_core::ipc::protocol::{BucketInfo, BucketsReply};
    BucketsReply {
        provider_id: fixtures::PROVIDER_STORJ,
        buckets: if listed {
            // `storj-backups` is the fixture destination's own bucket, so the
            // picker reads as "this one is selected" rather than as a list
            // that happens not to contain what the field says.
            ["storj-backups", "dev-backups", "photos-archive", "scratch"]
                .into_iter()
                .map(|name| BucketInfo { name: name.into(), created_at: None })
                .collect()
        } else {
            Vec::new()
        },
        listed,
        credentials_ok,
        detail: (!listed).then(|| {
            "The credentials were accepted, but this key is not allowed to list the buckets \
             in this account. That is normal for a key scoped to a single bucket, and it \
             does not mean the key is wrong."
                .to_string()
        }),
        latency_ms: Some(96),
    }
}

fn sample_objects(holds_repository: bool) -> superbackup_core::ipc::protocol::ObjectsReply {
    use superbackup_core::ipc::protocol::{ObjectInfo, ObjectsReply};
    ObjectsReply {
        bucket: "dev-backups".into(),
        prefix: "superbackup/andreas-pc/".into(),
        keys: vec![ObjectInfo {
            key: "superbackup/andreas-pc/kopia.repository".into(),
            size: 661,
            last_modified: None,
        }],
        truncated: false,
        holds_repository,
        listed: true,
        detail: None,
    }
}

/// One image in the gallery.
pub struct Shot {
    pub name: &'static str,
    pub size: [f32; 2],
    pub dark: bool,
    /// Put the window into the state this shot is about.
    pub setup: fn(&mut App),
    /// Applied again *after* the first frame.
    ///
    /// Editors load their draft from `Data` on their first frame and reset
    /// their per-screen flags while doing it, so anything `setup` sets that an
    /// editor owns is wiped before it is ever drawn. This hook runs on the far
    /// side of that, which is the only place a "the panel is open" or "the
    /// list is expanded" state can be established for a screenshot.
    pub refine: Option<fn(&mut App)>,
}

/// The screens the review looks at, in the order it looks at them.
pub fn gallery() -> Vec<Shot> {
    vec![
        Shot {
            name: "01-dashboard-dark",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| app.go(Route::Dashboard),
        },
        Shot {
            name: "02-dashboard-light",
            size: [1100.0, 720.0],
            dark: false,
            refine: None,
            setup: |app| app.go(Route::Dashboard),
        },
        Shot {
            name: "03-dashboard-locked",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                if let Some(s) = &mut app.data.snapshot {
                    s.unlocked = false;
                    s.health = superbackup_core::state::Health::Attention;
                    s.active_runs.clear();
                }
                app.go(Route::Dashboard);
            },
        },
        Shot {
            name: "04-dashboard-900",
            size: [900.0, 600.0],
            dark: true,
            refine: None,
            setup: |app| app.go(Route::Dashboard),
        },
        Shot {
            name: "05-jobs",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| app.go(Route::Jobs),
        },
        Shot {
            name: "06-job-editor-destinations",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.screens.job_editor.open_tab(1);
                app.go(Route::JobEditor(fixtures::JOB_DEV));
            },
        },
        Shot {
            name: "07-job-editor-exclusions",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.screens.job_editor.open_tab(3);
                app.go(Route::JobEditor(fixtures::JOB_DEV));
            },
        },
        Shot {
            name: "08-job-editor-schedule",
            size: [1100.0, 720.0],
            dark: false,
            refine: None,
            setup: |app| {
                app.screens.job_editor.open_tab(2);
                app.go(Route::JobEditor(fixtures::JOB_DEV));
            },
        },
        Shot {
            name: "09-destinations",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| app.go(Route::Destinations),
        },
        Shot {
            name: "10-destination-editor-s3",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| app.go(Route::DestinationEditor(fixtures::DEST_S3)),
        },
        Shot {
            name: "11-destination-editor-mirror",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| app.go(Route::DestinationEditor(fixtures::DEST_MIRROR)),
        },
        Shot {
            name: "12-encryption-panel",
            size: [1100.0, 720.0],
            dark: true,
            setup: |app| new_destination(app, 0),
            // After the first frame, as for an editor that loads on it.
            refine: Some(|app| app.screens.destination_editor.encryption_open = true),
        },
        Shot {
            name: "13-providers",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| app.go(Route::Providers),
        },
        Shot {
            name: "14-provider-editor",
            size: [1100.0, 720.0],
            dark: false,
            refine: None,
            setup: |app| app.go(Route::ProviderEditor(fixtures::PROVIDER_STORJ)),
        },
        Shot {
            name: "14b-provider-editor-tested",
            // Tall on purpose: the panel this shot is about sits below the
            // fold of a 720-pixel window, and a review screenshot that shows
            // only the top of the form reviews nothing.
            size: [1100.0, 1800.0],
            dark: true,
            setup: |app| app.go(Route::ProviderEditor(fixtures::PROVIDER_STORJ)),
            // After the editor has loaded its draft, or the load resets it.
            refine: Some(|app| {
                // The outcome the whole feature exists to produce: the
                // credentials were accepted, and here is what they can see.
                app.screens
                    .provider_editor
                    .probe(fixtures::PROVIDER_STORJ, &sample_buckets(true, true));
            }),
        },
        Shot {
            name: "14c-provider-editor-scoped-key",
            // Tall on purpose: the panel this shot is about sits below the
            // fold of a 720-pixel window, and a review screenshot that shows
            // only the top of the form reviews nothing.
            size: [1100.0, 1800.0],
            dark: true,
            setup: |app| app.go(Route::ProviderEditor(fixtures::PROVIDER_STORJ)),
            refine: Some(|app| {
                // The case that must not read as a failure: a key that is
                // correct and simply may not enumerate buckets.
                app.screens
                    .provider_editor
                    .probe(fixtures::PROVIDER_STORJ, &sample_buckets(false, true));
            }),
        },
        Shot {
            name: "10b-destination-editor-bucket-picker",
            // Tall on purpose: the panel this shot is about sits below the
            // fold of a 720-pixel window, and a review screenshot that shows
            // only the top of the form reviews nothing.
            size: [1100.0, 1800.0],
            dark: true,
            setup: |app| app.go(Route::DestinationEditor(fixtures::DEST_S3)),
            refine: Some(|app| {
                app.screens
                    .destination_editor
                    .buckets_arrived(fixtures::PROVIDER_STORJ, &sample_buckets(true, true));
                app.screens
                    .destination_editor
                    .objects_arrived(fixtures::PROVIDER_STORJ, &sample_objects(true));
            }),
        },
        Shot {
            name: "10c-destination-editor-bucket-typing",
            // Tall on purpose: the panel this shot is about sits below the
            // fold of a 720-pixel window, and a review screenshot that shows
            // only the top of the form reviews nothing.
            size: [1100.0, 1800.0],
            dark: true,
            setup: |app| app.go(Route::DestinationEditor(fixtures::DEST_S3)),
            // Listing unavailable — offline, or a scoped key. Typing must
            // still be fully available, and nothing may be blocked.
            refine: Some(|app| {
                app.screens
                    .destination_editor
                    .buckets_arrived(fixtures::PROVIDER_STORJ, &sample_buckets(false, true));
            }),
        },
        Shot {
            name: "15-activity",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.screens.activity.range = super::viewmodel::TimeRange::All;
                app.go(Route::Activity);
            },
        },
        Shot {
            name: "16-run-detail-partial-failure",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.screens.run_detail.expanded_details = Some(fixtures::DEST_S3);
                app.go(Route::RunDetail(fixtures::RUN_PARTIAL));
            },
        },
        Shot {
            name: "17-restore",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.screens.restore.select(fixtures::DEST_LOCAL);
                app.screens.restore.snapshots_arrived(fixtures::DEST_LOCAL, sample_snapshots());
                app.go(Route::Restore);
            },
        },
        Shot {
            name: "18-restore-browser",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.screens.restore.select(fixtures::DEST_LOCAL);
                app.screens.restore.snapshots_arrived(fixtures::DEST_LOCAL, sample_snapshots());
                app.screens.restore.selected_snapshot = Some("k9f2ab7c31de4f0a".into());
                app.screens.restore.listing_arrived(
                    fixtures::DEST_LOCAL,
                    "Users/andreas/dev".into(),
                    sample_listing(),
                );
                app.screens.restore.selection =
                    vec!["Users/andreas/dev/web".into(), "Users/andreas/dev/api".into()];
                app.go(Route::Restore);
            },
        },
        Shot {
            name: "19-restore-locked",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                if let Some(s) = &mut app.data.snapshot {
                    s.unlocked = false;
                }
                app.go(Route::Restore);
            },
        },
        Shot {
            name: "20-settings-general",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| app.go(Route::Settings(SettingsSection::General)),
        },
        Shot {
            name: "21-settings-security",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| app.go(Route::Settings(SettingsSection::Security)),
        },
        Shot {
            name: "22-settings-bandwidth",
            size: [1100.0, 720.0],
            dark: false,
            refine: None,
            setup: |app| {
                app.data.settings.bandwidth.upload_kbps = Some(2000);
                app.data.settings.bandwidth.schedule =
                    Some(superbackup_core::model::BandwidthWindow {
                        start_minute: 9 * 60,
                        end_minute: 18 * 60,
                        upload_kbps: Some(500),
                        download_kbps: None,
                        weekdays: vec![0, 1, 2, 3, 4],
                    });
                app.go(Route::Settings(SettingsSection::Bandwidth));
            },
        },
        Shot {
            name: "23-about",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| app.go(Route::Settings(SettingsSection::About)),
        },
        Shot {
            name: "24-unlock-modal",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                if let Some(s) = &mut app.data.snapshot {
                    s.unlocked = false;
                }
                app.go(Route::Dashboard);
                app.open_modal(
                    super::modals::Modal::Unlock(super::modals::UnlockState::blocking()),
                );
            },
        },
        Shot {
            name: "26-write-it-down",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.go(Route::Destinations);
                app.open_modal(super::modals::Modal::WriteDown(super::modals::WriteDownState {
                    purpose: super::modals::WriteDownPurpose::Repository(fixtures::DEST_LOCAL),
                    location: "D:\\superbackup\\andreas-pc\\repository".into(),
                    passphrase: "kX7fQ2mNbR4tYw8ZaP1sDv6HgJ3eLc0UqT5xWn9BiM2r".into(),
                    acknowledged: false,
                    copied: false,
                }));
            },
        },
        Shot {
            name: "27-remove-destination-confirm",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.go(Route::Destinations);
                let confirm =
                    super::modals::remove_destination_confirm(&app.data, fixtures::DEST_LOCAL);
                app.open_modal(super::modals::Modal::Confirm(confirm));
            },
        },
        Shot {
            name: "28-onboarding-passphrase",
            size: [880.0, 640.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.begin_onboarding();
                app.onboarding_goto(super::validation::OnboardingStep::Passphrase);
                if let Some(o) = &mut app.onboarding {
                    o.passphrase = "correct-horse-battery-staple".into();
                    o.confirm = "correct-horse-battery-staple".into();
                }
            },
        },
        Shot {
            name: "29-onboarding-no-recovery",
            size: [880.0, 640.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.begin_onboarding();
                app.onboarding_goto(super::validation::OnboardingStep::NoRecovery);
                if let Some(o) = &mut app.onboarding {
                    o.passphrase = "correct-horse-battery-staple".into();
                }
            },
        },
        Shot {
            name: "30-onboarding-welcome",
            size: [880.0, 640.0],
            dark: false,
            refine: None,
            setup: |app| {
                app.begin_onboarding();
                app.onboarding_goto(super::validation::OnboardingStep::Welcome);
            },
        },
        Shot {
            name: "31-empty-dashboard",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.data.jobs.clear();
                if let Some(s) = &mut app.data.snapshot {
                    s.active_runs.clear();
                    s.jobs.clear();
                }
                app.go(Route::Dashboard);
            },
        },
        Shot {
            name: "33-settings-kopia",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.screens.settings.kopia_probe = Some(sample_kopia_probe());
                app.go(Route::Settings(SettingsSection::Kopia));
            },
        },
        Shot {
            name: "34-settings-kopia-light",
            size: [1100.0, 720.0],
            dark: false,
            refine: None,
            setup: |app| {
                app.screens.settings.kopia_probe = Some(sample_kopia_probe());
                app.go(Route::Settings(SettingsSection::Kopia));
            },
        },
        Shot {
            name: "35-job-preview",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                let run = sample_preview_run();
                let run_id = run.run_id;
                app.data.history.insert(0, run);
                app.screens.preview.started(fixtures::JOB_DEV, "Dev folders".into());
                app.screens.preview.accepted(fixtures::JOB_DEV, run_id);
                app.go(Route::Preview(fixtures::JOB_DEV));
            },
        },
        Shot {
            name: "36-export-encryption-keys",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.go(Route::Settings(SettingsSection::Security));
                app.open_modal(super::modals::Modal::ExportKeys(
                    super::modals::ExportKeysState::default(),
                ));
            },
        },
        Shot {
            name: "37-export-encryption-keys-ready",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.go(Route::Settings(SettingsSection::Security));
                let mut state = super::modals::ExportKeysState::default();
                state.document_arrived(sample_key_export());
                app.open_modal(super::modals::Modal::ExportKeys(state));
            },
        },
        Shot {
            name: "38-destination-key-check",
            // Taller than the rest on purpose: the encryption panel this shot
            // is about sits below the folder and validation sections.
            size: [1100.0, 1500.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.screens.destination_editor.key_check = Some((
                    fixtures::DEST_LOCAL,
                    super::screens::destination_editor::KeyCheckOutcome::Opened,
                ));
                app.go(Route::DestinationEditor(fixtures::DEST_LOCAL));
            },
        },
        Shot {
            // The whole window when the vault is locked: one unlock control,
            // and the one question worth answering without a passphrase.
            name: "39-locked",
            size: [1100.0, 820.0],
            dark: false,
            refine: None,
            setup: |app| {
                if let Some(s) = &mut app.data.snapshot {
                    s.unlocked = false;
                    s.active_runs.clear();
                }
                app.data.loading = false;
                app.data.link_up = true;
            },
        },
        Shot {
            name: "39b-locked-dark",
            size: [1100.0, 820.0],
            dark: true,
            refine: None,
            setup: |app| {
                if let Some(s) = &mut app.data.snapshot {
                    s.unlocked = false;
                    s.active_runs.clear();
                }
                app.data.loading = false;
                app.data.link_up = true;
                // Three attempts is where the "no recovery" line appears; it
                // is the state most worth looking at, because it is the one
                // where someone is in trouble.
                app.screens.locked.attempts = 3;
                app.screens.locked.error = Some("That passphrase did not open the vault.".into());
            },
        },
        Shot {
            name: "40-settings-appearance",
            size: [1280.0, 1040.0],
            dark: true,
            refine: None,
            setup: |app| {
                with_a_custom_theme(app);
                app.go(Route::Settings(SettingsSection::Appearance));
            },
        },
        Shot {
            name: "40b-settings-appearance-paper",
            size: [1280.0, 1040.0],
            dark: false,
            refine: None,
            setup: |app| {
                with_a_custom_theme(app);
                app.go(Route::Settings(SettingsSection::Appearance));
            },
        },
        Shot {
            name: "40c-settings-appearance-accent",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                // An accent override in force, at the default window size:
                // every miniature, and the window itself, in teal.
                let _ = app.look.set_accent(crate::gui::appearance::Accent::Swatch("teal".into()));
                app.go(Route::Settings(SettingsSection::Appearance));
            },
        },
        Shot {
            name: "41-theme-editor",
            size: [1440.0, 900.0],
            dark: true,
            refine: None,
            setup: |app| {
                with_a_custom_theme(app);
                edit_the_custom_theme(app, Some(7));
            },
        },
        Shot {
            name: "41b-theme-editor-adjusted",
            size: [1440.0, 900.0],
            dark: true,
            refine: None,
            setup: |app| {
                // An accent too dark to read on this theme: the Readability
                // card says which colours were moved, and to what.
                with_a_custom_theme(app);
                edit_the_custom_theme(app, None);
                if let Some(editor) = &mut app.screens.appearance.editor {
                    if let Ok(brown) = crate::gui::theme::parse_hex("#7A4A2E") {
                        editor.set_seed(7, brown);
                    }
                }
            },
        },
        Shot {
            name: "41c-theme-editor-900",
            size: [900.0, 600.0],
            dark: true,
            refine: None,
            setup: |app| {
                // The smallest window: one column.
                with_a_custom_theme(app);
                edit_the_custom_theme(app, None);
            },
        },
        Shot {
            name: "32-daemon-unreachable",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.data.link_up = false;
                if let Some(s) = &mut app.data.snapshot {
                    s.active_runs.clear();
                }
                app.go(Route::Jobs);
            },
        },
        // -- terminal dock. Every terminal here is a scripted one: see
        // `gui::terminal::demo`.
        Shot {
            name: "50-terminal-dark",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.go(Route::Dashboard);
                app.terminal.open_profile("wsl:Ubuntu", false);
                app.terminal.open_profile("pwsh", false);
            },
        },
        Shot {
            name: "51-terminal-split-light",
            size: [1100.0, 720.0],
            dark: false,
            setup: |app| {
                app.go(Route::Jobs);
                app.terminal.set_height(400.0);
                app.terminal.open_profile("cmd", false);
                app.terminal.open_profile("wsl:Ubuntu", false);
            },
            // Splitting needs to know how much room there is, which is known
            // once the dock has been drawn.
            refine: Some(|app| {
                app.terminal.split(crate::gui::terminal::layout::Axis::SideBySide);
                app.terminal.split(crate::gui::terminal::layout::Axis::Stacked);
            }),
        },
        Shot {
            name: "52-terminal-empty-dark",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.go(Route::Dashboard);
                app.terminal.set_open(true);
            },
        },
        Shot {
            name: "53-terminal-maximised-dark",
            size: [1100.0, 720.0],
            dark: true,
            setup: |app| {
                app.go(Route::Dashboard);
                app.terminal.open_profile("pwsh", false);
                app.terminal.maximise(true);
            },
            refine: Some(|app| {
                app.terminal.split(crate::gui::terminal::layout::Axis::SideBySide);
            }),
        },
        // An administrator pane, and beside it what splitting one gives:
        // an ordinary shell.
        Shot {
            name: "54-terminal-administrator-dark",
            size: [1100.0, 720.0],
            dark: true,
            setup: |app| {
                app.go(Route::Dashboard);
                app.terminal.demo_elevation();
                app.terminal.set_height(480.0);
                app.terminal.open_profile("pwsh", false);
                app.terminal.open_profile("pwsh", true);
            },
            refine: Some(|app| {
                app.terminal.split(crate::gui::terminal::layout::Axis::Stacked);
            }),
        },
        Shot {
            name: "55-terminal-administrator-light",
            size: [1100.0, 720.0],
            dark: false,
            refine: None,
            setup: |app| {
                app.go(Route::Jobs);
                app.terminal.demo_elevation();
                app.terminal.open_profile("cmd", false);
                app.terminal.open_profile("powershell", true);
            },
        },
        // The menu an administrator shell is chosen from, and the dock
        // waiting for Windows to answer about one.
        Shot {
            name: "56-terminal-new-menu-dark",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.go(Route::Dashboard);
                app.terminal.demo_elevation();
                app.terminal.set_height(460.0);
                app.terminal.open_profile("pwsh", false);
                app.terminal.demo_elevation_pending();
                app.terminal.demo_menu();
            },
        },
        // -- Google Drive: the chooser, every step of the setup, and what
        //    is left on screen afterwards ---------------------------------
        Shot {
            name: "60-gdrive-chooser",
            size: [1100.0, 1150.0],
            dark: true,
            setup: |app| new_destination(app, 4),
            refine: Some(|app| google_kind(app, None)),
        },
        Shot {
            name: "60b-gdrive-chooser-saved-connection",
            size: [1100.0, 1250.0],
            dark: false,
            setup: |app| {
                fixtures::add_google(&mut app.data, false);
                new_destination(app, 4);
            },
            refine: Some(|app| google_kind(app, None)),
        },
        Shot {
            name: "61-gdrive-step1-project",
            size: [1100.0, 820.0],
            dark: true,
            refine: None,
            setup: |app| google_step(app, SetupStep::Project),
        },
        Shot {
            name: "62-gdrive-step2-drive-api",
            size: [1100.0, 820.0],
            dark: true,
            refine: None,
            setup: |app| google_step(app, SetupStep::DriveApi),
        },
        Shot {
            name: "63-gdrive-step3-consent",
            size: [1100.0, 900.0],
            dark: true,
            refine: None,
            setup: |app| google_step(app, SetupStep::Consent),
        },
        Shot {
            name: "64-gdrive-step4-publish",
            size: [1100.0, 900.0],
            dark: true,
            refine: None,
            setup: |app| google_step(app, SetupStep::Publish),
        },
        Shot {
            name: "64b-gdrive-step4-publish-light",
            size: [1100.0, 900.0],
            dark: false,
            refine: None,
            setup: |app| google_step(app, SetupStep::Publish),
        },
        Shot {
            name: "65-gdrive-step5-client",
            size: [1100.0, 900.0],
            dark: true,
            refine: None,
            setup: |app| google_step(app, SetupStep::Client),
        },
        Shot {
            name: "66-gdrive-step6-paste",
            size: [1100.0, 820.0],
            dark: true,
            refine: None,
            setup: |app| {
                google_step(app, SetupStep::Paste);
                let state = &mut app.screens.google_setup;
                state.client_id = SAMPLE_CLIENT_ID.into();
                state.client_secret = "GOCSPX-ExampleOnlyNotReal_0123456789".into();
                state.name = "Google Drive (personal)".into();
            },
        },
        Shot {
            name: "66b-gdrive-step6-secret-in-the-wrong-box",
            size: [1100.0, 820.0],
            dark: true,
            refine: None,
            setup: |app| {
                google_step(app, SetupStep::Paste);
                // The commonest slip: the secret pasted where the ID goes.
                app.screens.google_setup.client_id = "GOCSPX-ExampleOnlyNotReal_0123456789".into();
            },
        },
        Shot {
            name: "67-gdrive-step7-sign-in",
            size: [1100.0, 1000.0],
            dark: true,
            refine: None,
            setup: |app| google_step(app, SetupStep::SignIn),
        },
        Shot {
            name: "67b-gdrive-step7-waiting",
            size: [1100.0, 1000.0],
            dark: true,
            refine: None,
            setup: |app| {
                google_step(app, SetupStep::SignIn);
                app.screens.google_setup.sign_in = google_setup::SignIn::Waiting {
                    session: "screenshot".into(),
                    auth_url: "http://127.0.0.1:9/o/oauth2/v2/auth".into(),
                    gives_up_at: None,
                };
                // Far enough in the future that the shot never polls.
                app.screens.google_setup.last_poll =
                    Some(std::time::Instant::now() + std::time::Duration::from_secs(3600));
            },
        },
        Shot {
            name: "67c-gdrive-sent-back-to-step2",
            size: [1100.0, 900.0],
            dark: true,
            refine: None,
            setup: |app| {
                google_step(app, SetupStep::SignIn);
                // What the daemon reports when the Drive API was never
                // enabled, taken from the error type itself so the shot
                // shows the wording a person would really get.
                let error = superbackup_core::google::GoogleError::DriveApiDisabled {
                    project: Some("482913057746".into()),
                };
                let state = &mut app.screens.google_setup;
                state.sent_back = Some((&error).into());
                state.goto(SetupStep::DriveApi);
            },
        },
        Shot {
            name: "68-gdrive-step8-done",
            size: [1100.0, 900.0],
            dark: true,
            refine: None,
            setup: |app| google_done(app, false),
        },
        Shot {
            name: "68b-gdrive-step8-done-sign-in-expires",
            size: [1100.0, 1000.0],
            dark: true,
            refine: None,
            setup: |app| google_done(app, true),
        },
        Shot {
            name: "69-gdrive-destination-editor",
            size: [1100.0, 900.0],
            dark: true,
            refine: None,
            setup: |app| {
                fixtures::add_google(&mut app.data, false);
                app.go(Route::DestinationEditor(fixtures::DEST_GOOGLE));
            },
        },
        Shot {
            name: "69b-gdrive-account",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                fixtures::add_google(&mut app.data, true);
                app.go(Route::ProviderEditor(fixtures::PROVIDER_GOOGLE));
            },
        },
        Shot {
            name: "69c-gdrive-providers-list",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                fixtures::add_google(&mut app.data, false);
                app.go(Route::Providers);
            },
        },
        // -- the grouped sidebar and structured Settings (70-79) --------------
        Shot {
            name: "70-sidebar-groups",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.go(Route::Dashboard);
            },
        },
        Shot {
            name: "71-settings-general",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.go(Route::Settings(SettingsSection::General));
            },
        },
        Shot {
            name: "72-settings-containers-wsl",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.data.settings.containers.staging_dir =
                    Some(std::path::PathBuf::from(r"D:\superbackup-staging"));
                app.go(Route::Settings(SettingsSection::Containers));
            },
        },
        Shot {
            name: "72b-settings-containers-wsl-one-column",
            size: [1100.0, 720.0],
            dark: false,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.go(Route::Settings(SettingsSection::Containers));
            },
        },
        Shot {
            name: "73-settings-vault",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.screens.settings.passkeys_preview =
                    Some(vec![("YubiKey on my keyring".into(), "Added 14 Nov 2026".into())]);
                app.go(Route::Settings(SettingsSection::Security));
            },
        },
        Shot {
            name: "74-sidebar-narrow",
            size: [1000.0, 700.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.go(Route::Jobs);
            },
        },
        Shot {
            name: "75-sidebar-engine-off",
            size: [1280.0, 800.0],
            dark: false,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines_off());
                app.go(Route::Containers(super::nav::ContainersPage::Containers));
            },
        },
        Shot {
            name: "76-sidebar-folded-and-tabs",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.sections.prefs.set_folded(super::nav::Group::Containers, true);
                app.sections.prefs.set_folded(super::nav::Group::Wsl, true);
                app.go(Route::Providers);
            },
        },
        Shot {
            name: "77-settings-terminal",
            size: [1100.0, 720.0],
            dark: false,
            refine: None,
            setup: |app| app.go(Route::Settings(SettingsSection::Terminal)),
        },
        Shot {
            name: "78-settings-advanced-remote",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| app.go_setting(super::nav::SettingsAnchor::Remote),
        },
        Shot {
            name: "78b-settings-updates",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| app.go(Route::Settings(SettingsSection::Updates)),
        },
        Shot {
            name: "78c-settings-machine-service",
            size: [1100.0, 720.0],
            dark: false,
            refine: None,
            setup: |app| app.go(Route::Settings(SettingsSection::Service)),
        },
        Shot {
            name: "78d-settings-notifications",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| app.go(Route::Settings(SettingsSection::Notifications)),
        },
        Shot {
            name: "79-containers-no-engine",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                // Nothing found, and the section asked for anyway.
                app.sections.prefs.show_containers = super::sections::Visibility::Always;
                app.go(Route::Containers(super::nav::ContainersPage::Containers));
            },
        },
        // -- 80–89: the choosers and the job editor with its sections
        //    (`SECTIONS_SPEC.md` §11 and §12, mockups S15–S17) -------------
        Shot {
            name: "80-new-job",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                new_job_machine(app);
                app.begin_new_job();
            },
        },
        Shot {
            name: "80b-new-job-engine-off",
            size: [1280.0, 800.0],
            dark: false,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines_off());
                new_job_machine(app);
                app.begin_new_job();
                app.screens.new_job.selected = super::screens::new_job::Kind::DevWorkspace;
            },
        },
        Shot {
            name: "81-new-job-nothing-found",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| app.begin_new_job(),
        },
        Shot {
            name: "82-new-job-900",
            size: [900.0, 600.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                new_job_machine(app);
                app.begin_new_job();
            },
        },
        Shot {
            name: "83-job-editor-sources",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| app.go(Route::JobEditor(fixtures::JOB_DEV)),
        },
        Shot {
            name: "84-job-editor-unsaved",
            size: [1280.0, 800.0],
            dark: true,
            setup: |app| {
                app.screens.job_editor.open_tab(4);
                app.go(Route::JobEditor(fixtures::JOB_DEV));
            },
            // After the editor has loaded the job: two sections changed.
            refine: Some(|app| {
                if let Some(draft) = &mut app.screens.job_editor.draft {
                    draft.retention = Some(superbackup_core::model::RetentionPolicy {
                        keep_daily: 30,
                        ..Default::default()
                    });
                    draft.schedule = superbackup_core::model::Schedule::Daily {
                        times: vec![superbackup_core::model::TimeOfDay { hour: 3, minute: 30 }],
                    };
                }
            }),
        },
        Shot {
            name: "85-job-editor-retry-light",
            size: [1100.0, 900.0],
            dark: false,
            refine: None,
            setup: |app| {
                app.screens.job_editor.open_tab(5);
                app.go(Route::JobEditor(fixtures::JOB_DEV));
            },
        },
        Shot {
            name: "86-job-draft",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                new_job_machine(app);
                app.begin_new_job();
                app.screens.new_job.selected = super::screens::new_job::Kind::DevWorkspace;
                app.new_job_continue();
            },
        },
        Shot {
            name: "86b-job-editor-900",
            size: [900.0, 600.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.screens.job_editor.open_tab(2);
                app.go(Route::JobEditor(fixtures::JOB_DEV));
            },
        },
        Shot {
            name: "87-new-destination",
            size: [1280.0, 1000.0],
            dark: true,
            refine: None,
            setup: |app| {
                new_destination_machine(app);
                app.go(Route::NewDestination);
            },
        },
        Shot {
            name: "87b-new-destination-light",
            size: [1280.0, 1000.0],
            dark: false,
            refine: None,
            setup: |app| {
                new_destination_machine(app);
                app.screens.new_destination.selected = super::screens::new_destination::Kind::S3;
                app.go(Route::NewDestination);
            },
        },
        Shot {
            name: "88-new-destination-first",
            size: [1100.0, 1000.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.data.destinations.clear();
                app.data.providers.clear();
                app.go(Route::NewDestination);
            },
        },
        Shot {
            name: "88b-new-destination-copy",
            size: [1280.0, 1000.0],
            dark: true,
            refine: None,
            setup: |app| {
                new_destination_machine(app);
                app.screens.new_destination.copy_of = Some(fixtures::DEST_LOCAL);
                app.go(Route::NewDestination);
            },
        },
        Shot {
            name: "89-new-destination-900",
            size: [900.0, 600.0],
            dark: true,
            refine: None,
            setup: |app| {
                new_destination_machine(app);
                app.go(Route::NewDestination);
            },
        },
        Shot {
            name: "89b-destination-draft-google",
            size: [1100.0, 720.0],
            dark: true,
            refine: None,
            setup: |app| {
                fixtures::add_google(&mut app.data, false);
                app.data.destinations.retain(|d| d.id != fixtures::DEST_GOOGLE);
                new_destination(app, 4);
                google_kind(app, Some(fixtures::PROVIDER_GOOGLE));
            },
        },
        // -- Containers and WSL, from the daemon (90-99) ----------------------
        Shot {
            name: "90-containers",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.go(Route::Containers(super::nav::ContainersPage::Containers));
            },
        },
        Shot {
            name: "90b-containers-selected-light",
            size: [1280.0, 800.0],
            dark: false,
            refine: None,
            setup: |app| {
                let machine = fixtures::engines();
                let ticked: Vec<String> =
                    machine.containers.iter().take(3).map(|c| c.id.clone()).collect();
                app.show_machine(machine);
                app.screens.containers.containers.ticked.extend(ticked);
                app.go(Route::Containers(super::nav::ContainersPage::Containers));
            },
        },
        Shot {
            name: "90c-containers-narrow",
            size: [1000.0, 700.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.go(Route::Containers(super::nav::ContainersPage::Containers));
            },
        },
        Shot {
            name: "91-container-overview",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.go(Route::Container(fixtures::CONTAINER_DEV.to_string()));
            },
        },
        Shot {
            name: "91b-container-mounts",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.open_container(fixtures::CONTAINER_DEV, super::screens::containers::TAB_MOUNTS);
            },
        },
        Shot {
            name: "91c-container-environment",
            size: [1280.0, 800.0],
            dark: false,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.open_container(fixtures::CONTAINER_DEV, super::screens::containers::TAB_ENV);
            },
        },
        Shot {
            name: "91d-container-logs",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.open_container(fixtures::CONTAINER_DEV, super::screens::containers::TAB_LOGS);
            },
        },
        Shot {
            name: "92-compose",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.go(Route::Containers(super::nav::ContainersPage::Compose));
            },
        },
        Shot {
            name: "93-images",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.go(Route::Containers(super::nav::ContainersPage::Images));
            },
        },
        Shot {
            name: "94-volumes",
            size: [1280.0, 800.0],
            dark: false,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.go(Route::Containers(super::nav::ContainersPage::Volumes));
            },
        },
        Shot {
            name: "95-networks",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.go(Route::Containers(super::nav::ContainersPage::Networks));
            },
        },
        Shot {
            name: "96-wsl-distributions",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.go(Route::Wsl(super::nav::WslPage::Distributions));
            },
        },
        Shot {
            name: "96b-wsl-distribution",
            size: [1280.0, 800.0],
            dark: false,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                app.go(Route::Distribution(fixtures::DISTRO.to_string()));
            },
        },
        Shot {
            name: "97-containers-200",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines_with(200));
                app.go(Route::Containers(super::nav::ContainersPage::Containers));
            },
        },
        Shot {
            name: "98-containers-service-account",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                let mut machine = super::engines::Engines::frozen();
                machine.service_account = true;
                app.show_machine(machine);
                app.sections.prefs.show_containers = super::sections::Visibility::Always;
                app.go(Route::Containers(super::nav::ContainersPage::Containers));
            },
        },
        Shot {
            name: "98b-containers-permission-denied",
            size: [1280.0, 800.0],
            dark: false,
            refine: None,
            setup: |app| {
                let mut machine = fixtures::engines_off();
                for engine in &mut machine.engines {
                    if engine.summary.current {
                        engine.summary.status =
                            superbackup_core::containers::view::EngineStatus::PermissionDenied;
                    }
                }
                app.show_machine(machine);
                app.go(Route::Containers(super::nav::ContainersPage::Containers));
            },
        },
        Shot {
            name: "98c-wsl-not-installed",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                let mut machine = fixtures::engines();
                if let Some(wsl) = &mut machine.wsl {
                    wsl.availability =
                        superbackup_core::containers::view::WslAvailability::NotInstalled;
                    wsl.distros.clear();
                }
                app.show_machine(machine);
                app.sections.prefs.show_wsl = super::sections::Visibility::Always;
                app.go(Route::Wsl(super::nav::WslPage::Distributions));
            },
        },
        Shot {
            name: "99-containers-stop-several",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                let machine = fixtures::engines();
                let ticked: Vec<String> =
                    machine.containers.iter().take(3).map(|c| c.id.clone()).collect();
                app.show_machine(machine);
                app.screens.containers.containers.ticked.extend(ticked.iter().cloned());
                app.screens.containers.confirm =
                    Some((superbackup_core::ipc::protocol::ContainerVerb::Stop, ticked));
                app.go(Route::Containers(super::nav::ContainersPage::Containers));
            },
        },
        // -- Backing up containers and distributions (100-109) ---------------
        Shot {
            name: "100-backup-containers-include",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                containers_sheet(app, None);
            },
        },
        Shot {
            name: "101-backup-containers-where-and-when",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                containers_sheet(app, None);
                if let Some(sheet) = &mut app.screens.backup.sheet {
                    sheet.step = 1;
                    sheet.destinations = vec![fixtures::DEST_LOCAL, fixtures::DEST_S3];
                }
            },
        },
        Shot {
            name: "102-backup-containers-refused",
            size: [1280.0, 800.0],
            dark: false,
            refine: None,
            setup: |app| {
                // What the daemon says when the staging folder has no room, in the
                // sentence `containers::backup::refusal` writes.
                containers_sheet(
                    app,
                    Some(
                        "This backup needs 1.4 GB free in the staging folder \
                         C:\\Users\\Andreas\\AppData\\Roaming\\superbackup\\data\\staging\\containers-5 and 1.1 GB is \
                         available. Nothing was stopped. Free some space, or choose another \
                         staging folder in Settings.",
                    ),
                );
            },
        },
        Shot {
            name: "103-backup-distribution",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                use super::screens::backup::{Answer, Planner, Subject};
                app.show_machine(fixtures::engines());
                app.go(Route::Wsl(super::nav::WslPage::Distributions));
                app.back_up_distribution(Some("proxyman-dev"));
                if let Some(sheet) = &mut app.screens.backup.sheet {
                    sheet.destinations = vec![fixtures::DEST_LOCAL];
                    sheet.plan = Planner::holding(
                        Subject::Wsl(sheet.wsl.clone()),
                        Answer::Wsl(Box::new(fixtures::wsl_plan())),
                    );
                }
            },
        },
        Shot {
            name: "104-jobs-with-types",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                fixtures::add_container_jobs(&mut app.data);
                app.go(Route::Jobs);
            },
        },
        Shot {
            name: "105-job-editor-containers",
            // Tall: what the job covers is under the name and the tags.
            size: [1280.0, 1500.0],
            dark: true,
            // The editor has no draft, and so nothing to ask about, until its
            // first frame: the answer is put in its hands after that.
            refine: Some(|app| {
                use super::screens::backup::{Answer, Planner, Subject};
                app.screens.backup.editor = Planner::holding(
                    Subject::Containers(fixtures::containers_source()),
                    Answer::Containers(Box::new(fixtures::containers_plan())),
                );
            }),
            setup: |app| {
                app.show_machine(fixtures::engines());
                fixtures::add_container_jobs(&mut app.data);
                app.go(Route::JobEditor(fixtures::JOB_CONTAINERS));
            },
        },
        Shot {
            name: "106-job-editor-wsl",
            // Tall: what the job covers is under the name and the tags.
            size: [1280.0, 1500.0],
            dark: false,
            refine: Some(|app| {
                use super::screens::backup::{Answer, Planner, Subject};
                app.screens.backup.editor = Planner::holding(
                    Subject::Wsl(fixtures::wsl_source()),
                    Answer::Wsl(Box::new(fixtures::wsl_plan())),
                );
            }),
            setup: |app| {
                app.show_machine(fixtures::engines());
                fixtures::add_container_jobs(&mut app.data);
                app.go(Route::JobEditor(fixtures::JOB_WSL));
            },
        },
        Shot {
            name: "107-containers-job-running",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                containers_running(app);
                app.go(Route::JobDetail(fixtures::JOB_CONTAINERS));
            },
        },
        Shot {
            name: "108-left-stopped",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                fixtures::add_container_jobs(&mut app.data);
                app.data.events.insert(0, fixtures::left_stopped_event());
                app.go(Route::Dashboard);
            },
        },
        Shot {
            name: "109-container-snapshots",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                app.show_machine(fixtures::engines());
                fixtures::add_container_jobs(&mut app.data);
                app.screens.backup.snapshots = super::screens::backup::Snapshots::holding(
                    false,
                    fixtures::container_snapshots(),
                );
                app.go(Route::Containers(super::nav::ContainersPage::Snapshots));
            },
        },
        Shot {
            name: "110-restore-containers-as-new",
            // Tall: the plan is the whole of what the daemon said.
            size: [1440.0, 1280.0],
            dark: true,
            refine: None,
            setup: |app| {
                restore_containers(app, |open| {
                    // Two of the project's four containers.
                    for (name, on) in &mut open.containers.held {
                        *on = matches!(name.as_str(), "proxyman/dev" | "proxyman/haproxy");
                    }
                    open.containers.start = true;
                    Answer::Containers(Box::new(fixtures::restore_plan_as_new()))
                });
            },
        },
        Shot {
            name: "111-restore-containers-replace",
            size: [1440.0, 1280.0],
            dark: true,
            refine: None,
            setup: |app| {
                restore_containers(app, |open| {
                    for (name, on) in &mut open.containers.held {
                        *on = name == "proxyman/dev";
                    }
                    open.containers.choice = RestoreChoice::Replace;
                    open.containers.start = true;
                    Answer::Containers(Box::new(fixtures::restore_plan_replace()))
                });
            },
        },
        Shot {
            name: "112-restore-containers-extract",
            // Two columns at this width, and tall enough that the chosen
            // way, the last of the five, is in the picture.
            size: [1280.0, 1500.0],
            dark: false,
            refine: None,
            setup: |app| {
                restore_containers(app, |open| {
                    for (name, on) in &mut open.containers.held {
                        *on = matches!(name.as_str(), "proxyman/dev" | "proxyman/haproxy");
                    }
                    open.containers.choice = RestoreChoice::Extract;
                    open.containers.target = fixtures::restore_folder();
                    Answer::Containers(Box::new(fixtures::restore_plan_extract()))
                });
            },
        },
        Shot {
            name: "113-restore-containers-refused",
            size: [1280.0, 1400.0],
            dark: true,
            refine: None,
            setup: |app| {
                restore_containers(app, |open| {
                    open.containers.choice = RestoreChoice::VolumesOnly;
                    open.containers.replace_volumes = true;
                    Answer::Containers(Box::new(fixtures::restore_plan_refused()))
                });
            },
        },
        Shot {
            name: "114-restore-wsl-as-new",
            size: [1440.0, 1000.0],
            dark: true,
            refine: None,
            setup: |app| {
                restore_distro(app, |_| Answer::Wsl(Box::new(fixtures::wsl_restore_plan(false))));
            },
        },
        Shot {
            name: "115-restore-wsl-replace",
            size: [1440.0, 1100.0],
            dark: false,
            // What is typed is thrown away when the list it was typed under
            // changes, and the first frame is when this list arrives.
            refine: Some(|app| {
                if let Some(open) = &mut app.screens.engine_restore.open {
                    open.typed = "proxyman-dev".into();
                }
            }),
            setup: |app| {
                restore_distro(app, |open| {
                    open.distro.choice = WslRestoreChoice::Replace;
                    Answer::Wsl(Box::new(fixtures::wsl_restore_plan(true)))
                });
            },
        },
        Shot {
            name: "116-restore-running",
            size: [1280.0, 800.0],
            dark: true,
            refine: None,
            setup: |app| {
                restore_ran(app, fixtures::restore_running_events());
                if let Some(run) =
                    app.screens.engine_restore.open.as_mut().and_then(|open| open.run.as_mut())
                {
                    run.progress = Some(fixtures::restore_progress());
                }
            },
        },
        Shot {
            name: "117-restore-done",
            size: [1280.0, 1000.0],
            dark: true,
            refine: None,
            setup: |app| restore_ran(app, fixtures::restore_done_events()),
        },
        Shot {
            name: "118-restore-failed",
            size: [1280.0, 900.0],
            dark: false,
            refine: None,
            setup: |app| restore_ran(app, fixtures::restore_failed_events()),
        },
        Shot {
            // The same page as 111 in a window of the usual size: the
            // snapshots go above the choices, and the plan keeps its column.
            name: "119-restore-containers-replace-1280",
            size: [1280.0, 800.0],
            dark: true,
            refine: Some(|app| {
                if let Some(open) = &mut app.screens.engine_restore.open {
                    open.typed = "proxyman-dev-1".into();
                }
            }),
            setup: |app| {
                restore_containers(app, |open| {
                    for (name, on) in &mut open.containers.held {
                        *on = name == "proxyman/dev";
                    }
                    open.containers.choice = RestoreChoice::Replace;
                    open.containers.start = true;
                    Answer::Containers(Box::new(fixtures::restore_plan_replace()))
                });
            },
        },
    ]
}

use super::screens::engine_restore::{Answer, Open, Planner as RestorePlanner, Run};
use superbackup_core::containers::restore::RestoreChoice;
use superbackup_core::containers::wsl_restore::WslRestoreChoice;

/// The page for restoring the containers job's newest snapshot, with what
/// `choose` chose and the answer the daemon would give to it in hand.
fn restore_containers(app: &mut App, choose: fn(&mut Open) -> Answer) {
    app.show_machine(fixtures::engines());
    fixtures::add_container_jobs(&mut app.data);
    let timeline = fixtures::container_snapshots();
    restore_page(app, Open::new(false, fixtures::JOB_CONTAINERS, timeline, Some(0)), choose);
    app.go(Route::ContainerRestore);
}

/// The same for the distribution's job.
fn restore_distro(app: &mut App, choose: fn(&mut Open) -> Answer) {
    app.show_machine(fixtures::engines());
    fixtures::add_container_jobs(&mut app.data);
    let timeline = fixtures::wsl_snapshots();
    restore_page(app, Open::new(true, fixtures::JOB_WSL, timeline, Some(0)), choose);
    app.go(Route::WslRestore);
}

fn restore_page(app: &mut App, mut open: Open, choose: fn(&mut Open) -> Answer) {
    let answer = choose(&mut open);
    open.plan = RestorePlanner::holding(open.subject(), answer);
    app.screens.engine_restore.open = Some(open);
}

/// A containers restore that was started, and what the daemon has said
/// about it since.
fn restore_ran(app: &mut App, events: Vec<superbackup_core::state::Event>) {
    app.show_machine(fixtures::engines());
    fixtures::add_container_jobs(&mut app.data);
    let timeline = fixtures::container_snapshots();
    let mut open = Open::new(false, fixtures::JOB_CONTAINERS, timeline, Some(0));
    let mut run = Run::new(fixtures::RUN_RESTORE);
    for event in &events {
        run.take(event);
    }
    open.run = Some(run);
    app.screens.engine_restore.open = Some(open);
    app.go(Route::ContainerRestore);
}

/// The containers sheet over the Containers list, for the fixture's Compose
/// project, with the answer the daemon would give already in hand — and,
/// with `refusal`, that answer being that a run would stop at once.
fn containers_sheet(app: &mut App, refusal: Option<&str>) {
    use super::screens::backup::{Answer, Planner, Subject};
    app.show_machine(fixtures::engines());
    app.go(Route::Containers(super::nav::ContainersPage::Containers));
    app.back_up_project("proxyman");
    let mut plan = fixtures::containers_plan();
    if let Some(refusal) = refusal {
        plan.refusal = Some(refusal.to_string());
        plan.staging_free_bytes = Some(1126 * 1024 * 1024);
    }
    if let Some(sheet) = &mut app.screens.backup.sheet {
        sheet.plan = Planner::holding(
            Subject::Containers(sheet.containers.clone()),
            Answer::Containers(Box::new(plan)),
        );
        if refusal.is_some() {
            sheet.step = 1;
            sheet.destinations = vec![fixtures::DEST_LOCAL];
        }
    }
}

/// The containers job in the middle of a run: one container down, its
/// volume being copied.
fn containers_running(app: &mut App) {
    fixtures::add_container_jobs(&mut app.data);
    if let Some(snapshot) = &mut app.data.snapshot {
        snapshot.active_runs = vec![fixtures::containers_run()];
    }
    let mut events = fixtures::containers_run_events();
    events.append(&mut app.data.events);
    app.data.events = events;
}

const SAMPLE_CLIENT_ID: &str = "482913057746-k3f0q9d2m7v1x8b5.apps.googleusercontent.com";

/// Start a destination of one kind (an index into `KIND_CHOICES`), as
/// `Continue` on the New-destination page does.
fn new_destination(app: &mut App, kind: usize) {
    let slug = app.data.machine_slug().to_string();
    let provider = app.data.providers.iter().find(|p| p.s3().is_some()).map(|p| p.id);
    app.screens.destination_editor.begin(kind, Default::default(), provider, None, &slug);
    app.go(Route::DestinationDraft);
}

/// What the New-job page found on the PC of the mockup.
fn new_job_machine(app: &mut App) {
    app.screens.new_job.machine = Some(super::screens::new_job::Machine {
        workspace: Some(std::path::PathBuf::from(if cfg!(windows) {
            r"C:\Users\andreas\workspace"
        } else {
            "/home/andreas/workspace"
        })),
    });
}

/// What the New-destination page found on the PC of the mockup.
fn new_destination_machine(app: &mut App) {
    use super::screens::new_destination::{Drive, Machine};
    const GB: u64 = 1024 * 1024 * 1024;
    app.screens.new_destination.with_machine(Machine {
        drives: vec![
            Drive { label: "C:".into(), free: Some(48 * GB) },
            Drive { label: "D:".into(), free: Some(412 * GB) },
        ],
        onedrive: Some((std::path::PathBuf::from(r"C:\Users\andreas\OneDrive"), Some(612 * GB))),
    });
}

/// Turn the destination being created into a Google Drive one: with no
/// account, which is the route chooser, or with one already chosen.
fn google_kind(app: &mut App, provider: Option<uuid::Uuid>) {
    // No Drive app on the machine taking the screenshot may leak into it.
    app.screens.destination_editor.gdrive = Some(Vec::new());
    if let Some(draft) = &mut app.screens.destination_editor.draft {
        draft.kind = superbackup_core::model::DestinationKind::GoogleDrive {
            provider_id: provider.unwrap_or_else(uuid::Uuid::nil),
            folder_id: String::new(),
            folder_path: String::new(),
        };
    }
}

/// The setup wizard at one step, as a person who walked there would see it.
fn google_step(app: &mut App, step: SetupStep) {
    app.screens.google_setup = google_setup::State::fresh(true);
    app.screens.google_setup.goto(step);
    if step.number() >= SetupStep::SignIn.number() {
        app.screens.google_setup.client_id = SAMPLE_CLIENT_ID.into();
    }
    app.go(Route::GoogleSetup);
}

/// The last step, after a sign-in the daemon reported as complete.
fn google_done(app: &mut App, expires: bool) {
    fixtures::add_google(&mut app.data, expires);
    // The destination is what the wizard is about to create, not something
    // that exists already.
    app.data.destinations.retain(|d| d.id != fixtures::DEST_GOOGLE);
    google_step(app, SetupStep::SignIn);
    let state = &mut app.screens.google_setup;
    state.provider = Some(fixtures::PROVIDER_GOOGLE);
    state.folder =
        google_setup::Folder::Ready(superbackup_core::ipc::protocol::GoogleFolderReply {
            provider_id: fixtures::PROVIDER_GOOGLE,
            folder_id: "1FolderIdExampleOnly_0123456789".into(),
            folder_path: "Superbackup/andreas-pc-a3f9c2d1".into(),
            created: true,
            repository_present: false,
        });
    state.goto(SetupStep::Done);
}

/// A kopia probe that found a system binary and ran both commands.
fn sample_kopia_probe() -> superbackup_core::ipc::protocol::KopiaProbeReply {
    use superbackup_core::ipc::protocol::{
        KopiaInvocation, KopiaProbeReply, KopiaProvenance, KopiaRoute,
    };
    let exe =
        if cfg!(windows) { r"C:\Program Files\kopia\kopia.exe" } else { "/usr/local/bin/kopia" };
    KopiaProbeReply {
        path: Some(exe.to_string()),
        provenance: KopiaProvenance::SystemPath,
        version: Some("0.21.1".into()),
        banner: Some("0.21.1 build: 8f0e1c2d from: kopia/kopia".into()),
        routes: vec![
            KopiaRoute {
                provenance: KopiaProvenance::Configured,
                path: None,
                outcome: "No path is pinned in Settings, so discovery continues.".into(),
                chosen: false,
            },
            KopiaRoute {
                provenance: KopiaProvenance::SystemPath,
                path: Some(exe.to_string()),
                outcome: "Found on PATH, and preferred over the managed build.".into(),
                chosen: true,
            },
            KopiaRoute {
                provenance: KopiaProvenance::Bundled,
                path: Some(if cfg!(windows) {
                    r"C:\Users\andreas\AppData\Local\superbackup\kopia\kopia.exe".into()
                } else {
                    "/home/andreas/.local/share/superbackup/kopia/kopia".to_string()
                }),
                outcome: "Not installed yet.".into(),
                chosen: false,
            },
        ],
        managed_path: if cfg!(windows) {
            r"C:\Users\andreas\AppData\Local\superbackup\kopia\kopia.exe".into()
        } else {
            "/home/andreas/.local/share/superbackup/kopia/kopia".to_string()
        },
        managed_version: None,
        update_policy: "notify".into(),
        update_available: None,
        update_summary: Some("kopia 0.21.1 is up to date.".into()),
        minimum_version: "0.17.0".into(),
        invocations: vec![
            KopiaInvocation {
                label: "--version".into(),
                command_line: format!("\"{exe}\" --version"),
                secret_env: vec![],
                exit_code: Some(0),
                stdout: "0.21.1 build: 8f0e1c2d from: kopia/kopia".into(),
                stderr: String::new(),
                duration_ms: 38,
                ok: true,
            },
            KopiaInvocation {
                label: "repository status".into(),
                command_line: format!(
                    "\"{exe}\" --config-file=repository.config --log-level=warning \
                     --persist-credentials=false repository status --json"
                ),
                secret_env: vec!["KOPIA_PASSWORD".into()],
                exit_code: Some(0),
                stdout: "{\n  \"configFile\": \"repository.config\",\n  \"uniqueId\": \
                         \"5f2a9c31de4f0a8c\",\n  \"hash\": \"BLAKE2B-256-128\",\n  \
                         \"encryption\": \"AES256-GCM-HMAC-SHA256\",\n  \"splitter\": \
                         \"DYNAMIC-4M-BUZHASH\",\n  \"formatVersion\": \"3\"\n}"
                    .into(),
                stderr: String::new(),
                duration_ms: 412,
                ok: true,
            },
        ],
        detail: None,
    }
}

/// A finished rehearsal over three destinations, including one that could not
/// be rehearsed — the case the screen must not round off.
fn sample_preview_run() -> superbackup_core::state::JobRun {
    use superbackup_core::state::{DestinationRun, JobRun, Progress, RunError, RunStatus, Trigger};
    let destination = |id, name: &str, status, progress, error: Option<&str>| DestinationRun {
        destination_id: id,
        destination_name: name.to_string(),
        status,
        started_at: Some(chrono::Utc::now() - chrono::Duration::seconds(40)),
        finished_at: Some(chrono::Utc::now()),
        progress,
        snapshot_id: None,
        error: error.map(|message| RunError {
            code: superbackup_core::error::ErrorCode::RepoNotConnected,
            message: message.to_string(),
            hint: None,
            detail: None,
            occurred_at: chrono::Utc::now(),
        }),
        warnings: vec![],
        notes: Vec::new(),
        replicated_from: None,
        skipped_reason: None,
    };
    JobRun {
        skipped_because: None,
        run_id: uuid::Uuid::new_v4(),
        job_id: fixtures::JOB_DEV,
        job_name: "Dev folders".into(),
        trigger: Trigger::Preview,
        status: RunStatus::SucceededWithWarnings,
        started_at: chrono::Utc::now() - chrono::Duration::seconds(40),
        finished_at: Some(chrono::Utc::now()),
        destinations: vec![
            destination(
                fixtures::DEST_LOCAL,
                "Local repository",
                RunStatus::Succeeded,
                Progress {
                    files_processed: 118_402,
                    files_total: Some(118_402),
                    bytes_processed: 9_770_000_000,
                    bytes_total: Some(9_770_000_000),
                    ..Progress::default()
                },
                None,
            ),
            destination(
                fixtures::DEST_MIRROR,
                "External drive mirror",
                RunStatus::Succeeded,
                Progress {
                    files_processed: 118_402,
                    files_cached: 112_884,
                    bytes_processed: 9_770_000_000,
                    bytes_uploaded: 431_000_000,
                    ..Progress::default()
                },
                None,
            ),
            destination(
                fixtures::DEST_S3,
                "StorJ offsite",
                RunStatus::Failed,
                Progress::default(),
                Some("There is no repository at \"StorJ offsite\" yet."),
            ),
        ],
    }
}

fn sample_key_export() -> superbackup_core::ipc::protocol::KeyExportReply {
    superbackup_core::ipc::protocol::KeyExportReply {
        document: "SUPERBACKUP - REPOSITORY ENCRYPTION KEYS\n\
                   =========================================\n\n\
                   READ THIS FIRST\n\n\
                   This file contains the encryption keys for the backups made by the computer\n\
                   named below. Anyone who has this file AND can reach the storage listed in it\n\
                   can read every file in those backups. Treat it exactly as you would treat the\n\
                   backed-up files themselves: a locked drawer, a safe, or a password manager.\n"
            .into(),
        json: "{
  \"format\": \"superbackup.keys\",
  \"version\": 1
}"
        .into(),
        destinations: 2,
        omitted: vec![
            "External drive mirror: a folder mirror holds plain copies and has no encryption key"
                .into(),
        ],
        suggested_file_name: "superbackup-encryption-keys-andreas-pc-20260831.txt".into(),
        generated_at: chrono::Utc::now(),
    }
}

fn sample_snapshots() -> Vec<superbackup_core::ipc::protocol::SnapshotInfo> {
    use chrono::{Duration, Utc};
    (0..24)
        .map(|i| superbackup_core::ipc::protocol::SnapshotInfo {
            id: format!("k9f2ab7c31de4f0a{i:04x}"),
            destination_id: fixtures::DEST_LOCAL,
            job_id: Some(fixtures::JOB_DEV),
            created_at: Utc::now() - Duration::hours(i * 7),
            source_path: if cfg!(windows) {
                r"C:\Users\andreas\dev".to_string()
            } else {
                "/home/andreas/dev".to_string()
            },
            file_count: Some(120_000 - i as u64 * 37),
            total_bytes: Some(9_770_000_000 - i as u64 * 1_000_000),
            incomplete: false,
            tags: vec![],
        })
        .collect()
}

fn sample_listing() -> superbackup_core::ipc::protocol::ListingReply {
    use chrono::{Duration, Utc};
    use superbackup_core::ipc::protocol::{EntryKind, ListingReply, SnapshotEntry};
    let entry = |name: &str, kind: EntryKind, size: u64, age: i64| SnapshotEntry {
        name: name.to_string(),
        kind,
        size_bytes: size,
        modified_at: Some(Utc::now() - Duration::hours(age)),
        object_id: None,
    };
    ListingReply {
        path: "Users/andreas/dev".into(),
        entries: vec![
            entry("api", EntryKind::Directory, 0, 5),
            entry("web", EntryKind::Directory, 0, 2),
            entry("scripts", EntryKind::Directory, 0, 48),
            entry("infra", EntryKind::Directory, 0, 120),
            entry("README.md", EntryKind::File, 4_812, 30),
            entry("Cargo.toml", EntryKind::File, 1_204, 30),
            entry("docker-compose.yml", EntryKind::File, 2_940, 96),
            entry("notes.txt", EntryKind::File, 812, 5),
            entry(".env.example", EntryKind::File, 402, 400),
            entry("design.excalidraw", EntryKind::File, 1_204_882, 72),
        ],
        truncated: false,
    }
}

/// The name of the sheet that shows one screen in every built-in theme.
pub const THEME_STRIP: &str = "42-theme-strip";
/// The same for the grouped sidebar and a settings page: every row, header,
/// chip, card, switch and combo of the sections redesign in every theme.
pub const SECTIONS_STRIP: &str = "79b-sections-theme-strip";
/// And for the list every Containers and WSL screen is: pills, a group row,
/// state marks, ticked and focused rows and row actions, in every theme.
pub const CONTAINERS_STRIP: &str = "97b-containers-theme-strip";

/// Render every shot into `dir`, with the icon sheets and the theme strip
/// beside them.
pub fn write_gallery(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let save = |name: &str, image: image::RgbaImage| {
        let path = dir.join(format!("{name}.png"));
        image.save(&path).map_err(|e| std::io::Error::other(format!("{}: {e}", path.display())))
    };
    for shot in gallery() {
        save(shot.name, capture(&shot))?;
    }
    for (name, pixels_per_point) in ICON_SHEETS {
        save(name, icon_sheet(pixels_per_point))?;
    }
    save(THEME_STRIP, theme_strip())?;
    save(SECTIONS_STRIP, sections_strip())?;
    save(CONTAINERS_STRIP, containers_strip())
}

/// A custom theme for the Appearance shots: "Graphite Warm", the one the
/// mockups show. Put straight into the library's list, with a folder that is
/// named but never created — the harness draws, it does not click, and
/// nothing here writes.
fn with_a_custom_theme(app: &mut App) {
    use crate::gui::theme::{parse_hex, Seeds};
    use crate::gui::theme_library::{CustomTheme, Library};

    let colours = [
        "#181614", "#201E1B", "#292623", "#33302C", "#3E3A35", "#EFEAE4", "#A39C93", "#D9B24C",
        "#6FC27F", "#E8A33D", "#F26D6D", "#56B9B0",
    ];
    let mut seeds = Seeds::graphite().to_array();
    for (slot, colour) in seeds.iter_mut().zip(colours) {
        if let Ok(colour) = parse_hex(colour) {
            *slot = colour;
        }
    }
    let def = crate::gui::themes::ThemeDef {
        id: "graphite-warm".into(),
        name: "Graphite Warm".into(),
        based_on: Some("graphite".into()),
        description: String::new(),
        seeds: Seeds::from_array(seeds),
        ..crate::gui::themes::graphite()
    };
    let dir = std::env::temp_dir().join("superbackup-gallery-themes-never-created");
    let file = dir.join("graphite-warm.json");
    app.look.library = Library::load(dir);
    app.look.library.custom.push(CustomTheme { def, file, contrast: Vec::new() });
    app.look.library_changed();
}

/// Open the custom theme in the editor, optionally with one seed's colour
/// popover showing.
fn edit_the_custom_theme(app: &mut App, picker: Option<usize>) {
    app.open_theme_editor("graphite-warm");
    if let Some(editor) = &mut app.screens.appearance.editor {
        editor.picker = picker;
    }
}

/// One representative screen — the dashboard, with a job running — in each of
/// the ten built-in themes, as a single sheet: two columns, five rows, in the
/// order the themes ship. Each tile carries its theme's name.
pub fn theme_strip() -> image::RgbaImage {
    strip_of(Shot {
        name: THEME_STRIP,
        size: STRIP_TILE,
        dark: true,
        refine: None,
        setup: |app| app.go(Route::Dashboard),
    })
}

/// Settings › Containers & WSL, with both optional groups in the sidebar and
/// the engine not answering on one tile's worth of states, in each theme.
pub fn sections_strip() -> image::RgbaImage {
    strip_of(Shot {
        name: SECTIONS_STRIP,
        size: STRIP_TILE,
        dark: true,
        refine: None,
        setup: |app| {
            app.show_machine(fixtures::engines());
            app.go(Route::Settings(SettingsSection::Containers));
        },
    })
}

/// The Containers list with one row ticked and the keyboard on another, in
/// each theme.
pub fn containers_strip() -> image::RgbaImage {
    strip_of(Shot {
        name: CONTAINERS_STRIP,
        size: STRIP_TILE,
        dark: true,
        refine: None,
        setup: |app| {
            app.show_machine(fixtures::engines());
            app.go(Route::Containers(super::nav::ContainersPage::Containers));
            let list = &mut app.screens.containers.containers;
            list.ticked.insert(fixtures::CONTAINER_DEV.to_string());
            list.focus = app.engines.containers.last().map(|c| c.id.clone());
        },
    })
}

const STRIP_TILE: [f32; 2] = [1100.0, 720.0];

fn strip_of(shot: Shot) -> image::RgbaImage {
    const TILE: [f32; 2] = STRIP_TILE;
    const COLUMNS: u32 = 2;
    const GAP: u32 = 16;
    let themes = &crate::gui::themes::built_in().themes;
    let (tile_w, tile_h) = (TILE[0] as u32, TILE[1] as u32);
    let rows = (themes.len() as u32).div_ceil(COLUMNS);
    let mut sheet = image::RgbaImage::from_pixel(
        COLUMNS * tile_w + (COLUMNS + 1) * GAP,
        rows * tile_h + (rows + 1) * GAP,
        image::Rgba(crate::gui::theme::BLACK.to_array()),
    );
    for (index, theme) in themes.iter().enumerate() {
        let tile = capture_with(&shot, 1.0, Some(theme));
        let x = GAP + (index as u32 % COLUMNS) * (tile_w + GAP);
        let y = GAP + (index as u32 / COLUMNS) * (tile_h + GAP);
        image::imageops::replace(&mut sheet, &tile, i64::from(x), i64::from(y));
    }
    sheet
}

/// Lay out and rasterise one shot at 2x for a legible screenshot.
pub fn capture(shot: &Shot) -> image::RgbaImage {
    capture_with(shot, 2.0, None)
}

/// The same, at a chosen scale and — for the theme strip — in a named theme,
/// with that theme's name written across the bottom of the image.
fn capture_with(
    shot: &Shot,
    pixels_per_point: f32,
    theme: Option<&crate::gui::themes::ThemeDef>,
) -> image::RgbaImage {
    let dark = theme.map(|t| t.dark).unwrap_or(shot.dark);
    let ctx = Context::default();
    // `Visuals::dark_mode` is what the window reads as "the OS theme".
    ctx.set_visuals(if dark { egui::Visuals::dark() } else { egui::Visuals::light() });

    let handler = Arc::new(superbackup_core::ipc::testing::MockHandler::new());
    let mut app = App::new_with_daemon(&ctx, Arc::new(MockDaemon::new(handler)));
    fixtures::seed(&mut app.data);
    // The old setting, which a window with no appearance file follows: it
    // picks dark or light, and so Graphite or Paper.
    app.data.settings.theme = if dark {
        superbackup_core::model::Theme::Dark
    } else {
        superbackup_core::model::Theme::Light
    };
    if let Some(theme) = theme {
        // This window has no paths, so choosing a theme writes nothing.
        let _ = app.look.set_mode(app.data.settings.theme);
        let _ = app.look.set_theme(&theme.id);
    }
    app.preview_mode();
    (shot.setup)(&mut app);

    // Several frames: fonts, layout and the animation clock all settle.
    let mut refine = shot.refine;
    let mut first = true;
    // A shot that opens Settings on one card is also a shot of the page
    // having scrolled there, which waits for the layout to hold still.
    let frames = if app.screens.settings.reveal.is_some() { 8 } else { 4 };
    rasterise(&ctx, shot.size, pixels_per_point, frames, |ctx| {
        if !first {
            // On the far side of the first frame, which is where an editor
            // has loaded its draft and stopped resetting its own flags.
            if let Some(refine) = refine.take() {
                refine(&mut app);
            }
        }
        first = false;
        app.frame(ctx);
        if let Some(theme) = theme {
            caption(ctx, &theme.name);
        }
    })
}

/// How many more frames a shot with a sheet open is given: the fade is a
/// twelfth of a second, a frame here is a sixtieth, and the first frame of a
/// sheet only measures it.
const MODAL_FADE_FRAMES: usize = 8;

/// Run `frames` passes of an interface at `size` points and rasterise the
/// last of them.
fn rasterise(
    ctx: &Context,
    size: [f32; 2],
    pixels_per_point: f32,
    frames: usize,
    mut pass: impl FnMut(&Context),
) -> image::RgbaImage {
    let width = (size[0] * pixels_per_point) as usize;
    let height = (size[1] * pixels_per_point) as usize;
    let mut canvas = Canvas::new(width, height);
    let mut output = None;
    // The font atlas is built incrementally, so every frame's texture delta is
    // applied - keeping only the last one would leave most glyphs unrasterised.
    let mut left = frames.max(1);
    let mut settled = false;
    while left > 0 {
        left -= 1;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(size[0], size[1]))),
            viewports: std::iter::once((
                egui::ViewportId::ROOT,
                egui::ViewportInfo {
                    native_pixels_per_point: Some(pixels_per_point),
                    ..Default::default()
                },
            ))
            .collect(),
            ..Default::default()
        };
        ctx.set_pixels_per_point(pixels_per_point);
        let frame = ctx.run(input, |ctx| pass(ctx));
        canvas.textures.apply(&frame.textures_delta);
        output = Some(frame);
        // A sheet fades in: egui draws it at a fraction of its opacity for
        // the first twelfth of a second it is on screen, and these frames
        // are a sixtieth apart. Rasterised after four of them it is three
        // quarters there, and the list behind it shows through its surface
        // — which nobody at a real window ever sees, because there the fade
        // is over in five frames. So a shot with a sheet in it is given the
        // frames the fade takes, once.
        if left == 0 && !settled && ctx.memory(|m| m.top_modal_layer().is_some()) {
            settled = true;
            left = MODAL_FADE_FRAMES;
        }
    }

    let output = output.expect("at least one frame was run");
    let primitives = ctx.tessellate(output.shapes, pixels_per_point);
    canvas.draw(&primitives, pixels_per_point);
    canvas.into_image()
}

/// A theme's name, as a tag in the bottom-right corner of its tile.
fn caption(ctx: &Context, name: &str) {
    use crate::gui::theme::{self, radius, Type};
    let t = theme::tokens(ctx);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::new("gallery-theme-caption"),
    ));
    let galley = painter.layout_no_wrap(name.to_string(), Type::H2.font(), t.text_oncolor);
    let size = galley.size() + Vec2::new(24.0, 12.0);
    let screen = ctx.screen_rect();
    let rect = Rect::from_min_size(
        Pos2::new(screen.right() - size.x - 16.0, screen.bottom() - size.y - 40.0),
        size,
    );
    painter.rect_filled(rect, radius::CONTROL, t.accent_fill);
    painter.galley(rect.min + Vec2::new(12.0, 6.0), galley, t.text_oncolor);
}

// ---------------------------------------------------------------------------
// The icon sheet
// ---------------------------------------------------------------------------

/// The icon sheets `write_gallery` produces: a file name and the display
/// scale it is rendered for.
///
/// Two, because they answer different questions. At 2x - what every other
/// screenshot here is - a 16-point icon is 32 pixels of two-pixel stroke, and
/// the sheet shows whether the shapes are right: a mis-parsed arc, a missing
/// subpath, a join that pokes out. At 1x the same icon is sixteen pixels of
/// one-pixel stroke, and the sheet shows the thing the first cannot: whether
/// the strokes land on pixels or between them. That one is meant to be looked
/// at zoomed in, with smoothing off.
pub const ICON_SHEETS: [(&str, f32); 2] = [("icons", 2.0), ("icons-1x", 1.0)];

/// The sizes each icon is shown at: buttons and table cells, card headers,
/// and empty states (`DESIGN_SYSTEM.md` section 5.2).
const SHEET_SIZES: [f32; 3] = [16.0, 20.0, 32.0];
const SHEET_COLUMNS: usize = 4;
const SHEET_CELL: Vec2 = Vec2::new(268.0, 44.0);
const SHEET_MARGIN: f32 = 24.0;
const SHEET_HEADER: f32 = 44.0;

/// The size of the icon sheet in points, which depends on how many icons
/// there are.
pub fn icon_sheet_size() -> [f32; 2] {
    let rows = Icon::ALL.len().div_ceil(SHEET_COLUMNS);
    [
        SHEET_MARGIN * 2.0 + SHEET_CELL.x * SHEET_COLUMNS as f32,
        SHEET_MARGIN * 2.0 + SHEET_HEADER + SHEET_CELL.y * rows as f32,
    ]
}

/// Every icon, at every size it is used at, with the name of the Lucide file
/// it is drawn from. Dark theme, in the colour icons most often carry.
///
/// This goes through the same painter and the same tessellator as the
/// window, so what it shows is what ships: it is a picture of `Icon::paint`,
/// not of the SVG files.
pub fn icon_sheet(pixels_per_point: f32) -> image::RgbaImage {
    let ctx = Context::default();
    let tokens = theme::Tokens::dark();
    ctx.set_fonts(theme::fonts());
    ctx.set_style(theme::style(&tokens));

    rasterise(&ctx, icon_sheet_size(), pixels_per_point, 3, |ctx| {
        theme::install(ctx, tokens);
        let painter = ctx.layer_painter(egui::LayerId::background());
        painter.rect_filled(ctx.screen_rect(), 0.0, tokens.bg_canvas);
        painter.text(
            Pos2::new(SHEET_MARGIN, SHEET_MARGIN + 10.0),
            egui::Align2::LEFT_CENTER,
            format!(
                "{} icons at {} points, {pixels_per_point}x",
                Icon::ALL.len(),
                SHEET_SIZES.map(|size| size.to_string()).join(", "),
            ),
            theme::Type::H3.font(),
            tokens.text_primary,
        );

        for (index, icon) in Icon::ALL.iter().enumerate() {
            let cell = Pos2::new(
                SHEET_MARGIN + SHEET_CELL.x * (index % SHEET_COLUMNS) as f32,
                SHEET_MARGIN + SHEET_HEADER + SHEET_CELL.y * (index / SHEET_COLUMNS) as f32,
            );
            let middle = cell.y + SHEET_CELL.y / 2.0;
            let mut x = cell.x;
            for size in SHEET_SIZES {
                let rect =
                    Rect::from_min_size(Pos2::new(x, middle - size / 2.0), Vec2::splat(size));
                icon.paint(&painter, rect, tokens.text_primary);
                x += size + 12.0;
            }
            painter.text(
                Pos2::new(x + 4.0, middle),
                egui::Align2::LEFT_CENTER,
                icon.lucide_name(),
                theme::Type::Small.font(),
                tokens.text_secondary,
            );
        }
    })
}

// ---------------------------------------------------------------------------
// The software backend
// ---------------------------------------------------------------------------

#[derive(Default)]
struct Textures {
    images: HashMap<egui::TextureId, Texture>,
}

struct Texture {
    width: usize,
    height: usize,
    pixels: Vec<Color32>,
}

impl Textures {
    fn apply(&mut self, delta: &egui::TexturesDelta) {
        for (id, image) in &delta.set {
            let (size, pixels): ([usize; 2], Vec<Color32>) = match &image.image {
                egui::ImageData::Color(colour) => (colour.size, colour.pixels.clone()),
                egui::ImageData::Font(font) => (font.size, font.srgba_pixels(None).collect()),
            };
            match image.pos {
                None => {
                    self.images.insert(*id, Texture { width: size[0], height: size[1], pixels });
                }
                Some([x, y]) => {
                    if let Some(existing) = self.images.get_mut(id) {
                        for row in 0..size[1] {
                            for column in 0..size[0] {
                                let target = (y + row) * existing.width + (x + column);
                                if let Some(slot) = existing.pixels.get_mut(target) {
                                    *slot = pixels[row * size[0] + column];
                                }
                            }
                        }
                    }
                }
            }
        }
        for id in &delta.free {
            self.images.remove(id);
        }
    }

    fn sample(&self, id: egui::TextureId, uv: Pos2) -> [f32; 4] {
        let Some(texture) = self.images.get(&id) else {
            return [1.0, 1.0, 1.0, 1.0];
        };
        if texture.width == 0 || texture.height == 0 {
            return [1.0, 1.0, 1.0, 1.0];
        }
        // Bilinear, which is what the GPU backends use for the font atlas.
        let x = (uv.x * texture.width as f32 - 0.5).clamp(0.0, texture.width as f32 - 1.0);
        let y = (uv.y * texture.height as f32 - 0.5).clamp(0.0, texture.height as f32 - 1.0);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(texture.width - 1), (y0 + 1).min(texture.height - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let at = |cx: usize, cy: usize| linear(texture.pixels[cy * texture.width + cx]);
        let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
        let mut out = [0.0; 4];
        for i in 0..4 {
            let top = a[i] + (b[i] - a[i]) * fx;
            let bottom = c[i] + (d[i] - c[i]) * fx;
            out[i] = top + (bottom - top) * fy;
        }
        out
    }
}

/// sRGB byte → linear float, matching what egui's shaders do to the
/// premultiplied vertex and texture colours.
fn linear(colour: Color32) -> [f32; 4] {
    let f = |v: u8| {
        let s = v as f32 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    [f(colour.r()), f(colour.g()), f(colour.b()), colour.a() as f32 / 255.0]
}

fn to_srgb(value: f32) -> u8 {
    let v = value.clamp(0.0, 1.0);
    let s = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

struct Canvas {
    width: usize,
    height: usize,
    /// Linear, premultiplied.
    pixels: Vec<[f32; 4]>,
    textures: Textures,
}

impl Canvas {
    fn new(width: usize, height: usize) -> Canvas {
        Canvas {
            width,
            height,
            pixels: vec![[0.0, 0.0, 0.0, 0.0]; width * height],
            textures: Textures::default(),
        }
    }

    fn draw(&mut self, primitives: &[egui::ClippedPrimitive], pixels_per_point: f32) {
        for primitive in primitives {
            let clip = primitive.clip_rect;
            let clip = Rect::from_min_max(
                Pos2::new(clip.min.x * pixels_per_point, clip.min.y * pixels_per_point),
                Pos2::new(clip.max.x * pixels_per_point, clip.max.y * pixels_per_point),
            );
            match &primitive.primitive {
                egui::epaint::Primitive::Mesh(mesh) => {
                    self.mesh(mesh, clip, pixels_per_point);
                }
                // Callbacks are GPU-only; nothing in this interface uses one.
                egui::epaint::Primitive::Callback(_) => {}
            }
        }
    }

    fn mesh(&mut self, mesh: &egui::Mesh, clip: Rect, pixels_per_point: f32) {
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let vertices: Vec<&egui::epaint::Vertex> =
                triangle.iter().filter_map(|i| mesh.vertices.get(*i as usize)).collect();
            if vertices.len() != 3 {
                continue;
            }
            let p: Vec<Pos2> = vertices
                .iter()
                .map(|v| Pos2::new(v.pos.x * pixels_per_point, v.pos.y * pixels_per_point))
                .collect();

            let min_x = p.iter().map(|v| v.x).fold(f32::MAX, f32::min).max(clip.min.x).max(0.0);
            let max_x = p
                .iter()
                .map(|v| v.x)
                .fold(f32::MIN, f32::max)
                .min(clip.max.x)
                .min(self.width as f32);
            let min_y = p.iter().map(|v| v.y).fold(f32::MAX, f32::min).max(clip.min.y).max(0.0);
            let max_y = p
                .iter()
                .map(|v| v.y)
                .fold(f32::MIN, f32::max)
                .min(clip.max.y)
                .min(self.height as f32);
            if max_x <= min_x || max_y <= min_y {
                continue;
            }

            let area = edge(p[0], p[1], p[2]);
            if area.abs() < 1e-6 {
                continue;
            }

            for y in (min_y.floor() as usize)..(max_y.ceil() as usize).min(self.height) {
                for x in (min_x.floor() as usize)..(max_x.ceil() as usize).min(self.width) {
                    let point = Pos2::new(x as f32 + 0.5, y as f32 + 0.5);
                    let w0 = edge(p[1], p[2], point) / area;
                    let w1 = edge(p[2], p[0], point) / area;
                    let w2 = edge(p[0], p[1], point) / area;
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let uv = Pos2::new(
                        w0 * vertices[0].uv.x + w1 * vertices[1].uv.x + w2 * vertices[2].uv.x,
                        w0 * vertices[0].uv.y + w1 * vertices[1].uv.y + w2 * vertices[2].uv.y,
                    );
                    let c0 = linear(vertices[0].color);
                    let c1 = linear(vertices[1].color);
                    let c2 = linear(vertices[2].color);
                    let texel = self.textures.sample(mesh.texture_id, uv);
                    let mut src = [0.0f32; 4];
                    for i in 0..4 {
                        src[i] = (w0 * c0[i] + w1 * c1[i] + w2 * c2[i]) * texel[i];
                    }
                    let dst = &mut self.pixels[y * self.width + x];
                    let inv = 1.0 - src[3];
                    for i in 0..4 {
                        dst[i] = src[i] + dst[i] * inv;
                    }
                }
            }
        }
    }

    fn into_image(self) -> image::RgbaImage {
        let mut buffer = Vec::with_capacity(self.width * self.height * 4);
        for pixel in &self.pixels {
            // Un-premultiply for a PNG, then flatten onto opaque black-free
            // ground: every screen paints its own background, so alpha is 1.
            let alpha = pixel[3].clamp(0.0, 1.0);
            let (r, g, b) = if alpha > 0.0 {
                (pixel[0] / alpha, pixel[1] / alpha, pixel[2] / alpha)
            } else {
                (0.0, 0.0, 0.0)
            };
            buffer.push(to_srgb(r));
            buffer.push(to_srgb(g));
            buffer.push(to_srgb(b));
            buffer.push((alpha * 255.0).round() as u8);
        }
        image::RgbaImage::from_raw(self.width as u32, self.height as u32, buffer)
            .unwrap_or_else(|| image::RgbaImage::new(self.width as u32, self.height as u32))
    }
}

fn edge(a: Pos2, b: Pos2, c: Pos2) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gallery_covers_every_section() {
        let names: Vec<&str> = gallery().iter().map(|s| s.name).collect();
        for needle in [
            "dashboard",
            "jobs",
            "destinations",
            "providers",
            "activity",
            "restore",
            "settings",
            "about",
            "sidebar-groups",
            "sidebar-narrow",
            "settings-containers-wsl",
            "settings-vault",
            "settings-terminal",
            "onboarding",
            "appearance",
            "theme-editor",
        ] {
            assert!(
                names.iter().any(|n| n.contains(needle)),
                "the gallery has no shot of {needle}"
            );
        }
    }

    /// The sheet is drawn by the real painter through the real tessellator,
    /// so this is the one test in which every icon is actually stroked - at
    /// the three sizes the interface uses, at the display scale where a
    /// one-pixel stroke has least room for error.
    #[test]
    fn the_icon_sheet_draws_every_icon() {
        let [width, height] = icon_sheet_size();
        let image = icon_sheet(1.0);
        assert_eq!((image.width(), image.height()), (width as u32, height as u32));

        // Each icon's 32-point drawing put ink in its own cell. A blank cell
        // is an icon that parsed to something and painted nothing.
        let background = image.get_pixel(0, 0).0;
        for (index, icon) in Icon::ALL.iter().enumerate() {
            let left = SHEET_MARGIN
                + SHEET_CELL.x * (index % SHEET_COLUMNS) as f32
                + SHEET_SIZES[0]
                + SHEET_SIZES[1]
                + 24.0;
            let top = SHEET_MARGIN
                + SHEET_HEADER
                + SHEET_CELL.y * (index / SHEET_COLUMNS) as f32
                + (SHEET_CELL.y - SHEET_SIZES[2]) / 2.0;
            let inked = (0..32u32)
                .flat_map(|y| (0..32u32).map(move |x| (x, y)))
                .filter(|(x, y)| image.get_pixel(left as u32 + x, top as u32 + y).0 != background)
                .count();
            assert!(inked > 12, "{} drew {inked} pixels", icon.lucide_name());
        }
    }

    #[test]
    fn a_shot_produces_a_non_empty_image() {
        let shot = Shot {
            name: "test",
            size: [900.0, 600.0],
            dark: true,
            refine: None,
            setup: |app| app.go(Route::Dashboard),
        };
        let image = capture(&shot);
        assert_eq!(image.width(), 1800);
        assert_eq!(image.height(), 1200);
        // Something was actually drawn: the canvas is not uniformly empty.
        let distinct: std::collections::BTreeSet<[u8; 4]> = image.pixels().map(|p| p.0).collect();
        assert!(distinct.len() > 8, "the render produced {} colours", distinct.len());
    }
}
