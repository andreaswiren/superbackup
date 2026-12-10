//! Settings › About and Settings › Updates.
//!
//! About was a sidebar row and is now the last settings category
//! (`SECTIONS_SPEC.md` §2.2): one 560px column. The Kopia attribution is
//! mandatory and appears here, in the onboarding welcome, and in the
//! diagnostic bundle.
//!
//! The updates card was on About and has the Updates category to itself,
//! with the version it is about and the way to the releases page.

use egui::{Align, Layout, Ui, Vec2};

use superbackup_core::ipc::protocol::{AppUpdateReply, Request};
use superbackup_core::update::UpdateStatus;

use crate::gui::app::App;
use crate::gui::components::{self, SettingsCard};
use crate::gui::copy;
use crate::gui::copy_sections as words;
use crate::gui::daemon::Intent;
use crate::gui::icons::Icon;
use crate::gui::theme::{self, space, Type};
use crate::gui::widgets::{self, Button};

const WEBSITE: &str = "https://github.com/andreaswiren/superbackup";
const DOCS: &str = "https://github.com/andreaswiren/superbackup/tree/main/docs";
const ISSUES: &str = "https://github.com/andreaswiren/superbackup/issues/new";
const KOPIA_DOCS: &str = "https://kopia.io/docs/";
const RELEASES: &str = "https://github.com/andreaswiren/superbackup/releases";

/// One column for the whole page: the header block and the cards under it
/// share this so they have a single left edge.
const COLUMN_W: f32 = 560.0;

/// What the About page knows about updates.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// The last answer from `app.update_check`, or `app.update_install`.
    pub update: Option<AppUpdateReply>,
    pub checking: bool,
    pub installing: bool,
    /// Why the last check or install refused, when one did.
    pub error: Option<String>,
    /// Set once a new binary is in place: it is not running until superbackup
    /// is started again, and saying "updated" without saying that would leave
    /// somebody looking at the old version wondering what happened.
    pub restart_required: bool,
}

impl App {
    pub(crate) fn settings_about(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let info = superbackup_core::build_info();
        // The *build*, not just the release it claims to be. This used to read
        // `info.version` beside a hardcoded "built from source", so a tagged
        // 0.1.0 and a build made from a working tree three commits later were
        // indistinguishable — which is exactly the pair a bug report has to
        // tell apart.
        let build = crate::build::short();
        // The window and the daemon are usually one process, but not when the
        // daemon is the machine-wide service. Where they differ, say so rather
        // than showing one number and letting it stand for both.
        let daemon_build = self
            .data
            .version
            .as_ref()
            .map(|v| if v.build.is_empty() { v.version.clone() } else { v.build.clone() })
            .filter(|reported| *reported != build);
        let mut open: Option<String> = None;

        // No scroll area of its own: the settings page it is in scrolls.
        ui.vertical(|ui| {
            // Left-aligned in the same 560px column the cards below use.
            //
            // It was centred over the full width while everything under it was
            // left-aligned and narrow, so the logo, the name and the version
            // floated off to the right of the page they belonged to. Two
            // alignments on one screen read as a mistake whichever is
            // "correct", and matching the cards is the one that needs no
            // second column.
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width().min(COLUMN_W), 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.add_space(space::M);
                    widgets::app_logo(ui, 96.0);
                    ui.add_space(space::XL);
                    widgets::text(ui, copy::APP_NAME, Type::Display, t.text_primary);
                    ui.add_space(space::XS);
                    widgets::text(ui, copy::about_version(&build), Type::Body, t.text_muted);
                    ui.add_space(space::XXS);
                    widgets::text(
                        ui,
                        copy::about_build(info.target_os, info.target_arch),
                        Type::MonoSmall,
                        t.text_muted,
                    );
                    if let Some(daemon) = &daemon_build {
                        ui.add_space(space::XXS);
                        widgets::text(
                            ui,
                            copy::about_daemon_build(daemon),
                            Type::MonoSmall,
                            t.warning.tint_text,
                        );
                    }
                    ui.add_space(space::XL);
                    widgets::paragraph_at(
                        ui,
                        copy::about::TAGLINE,
                        Type::Body,
                        t.text_secondary,
                        COLUMN_W,
                    );
                },
            );

            ui.add_space(space::H2);
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width().min(COLUMN_W), 0.0),
                Layout::top_down(Align::Min),
                |ui| {
                    widgets::card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let kopia = self
                            .data
                            .snapshot
                            .as_ref()
                            .and_then(|s| s.kopia_version.clone())
                            .unwrap_or_else(|| copy::about::KOPIA_MISSING.to_string());
                        widgets::kv(ui, copy::about::KOPIA, &kopia, false);
                        widgets::kv(
                            ui,
                            copy::about::MACHINE,
                            &format!(
                                "{} ({})",
                                self.data.machine_label(),
                                self.data.machine_slug()
                            ),
                            false,
                        );
                        widgets::kv(
                            ui,
                            copy::about::SCHEMA,
                            &superbackup_core::model::CONFIG_SCHEMA_VERSION.to_string(),
                            false,
                        );
                    });

                    ui.add_space(space::XL);
                    widgets::card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        widgets::text(ui, copy::about::LICENCES, Type::H2, t.text_primary);
                        ui.add_space(space::L);
                        widgets::paragraph_at(
                            ui,
                            copy::about::LICENCE_SELF,
                            Type::Small,
                            t.text_secondary,
                            520.0,
                        );
                        ui.add_space(space::S);
                        widgets::paragraph_at(
                            ui,
                            copy::about::LICENCE_KOPIA,
                            Type::Small,
                            t.text_secondary,
                            520.0,
                        );
                        ui.add_space(space::M);
                        ui.horizontal(|ui| {
                            if widgets::link(ui, copy::about::LICENCE_KOPIA_VIEW).clicked() {
                                open = Some("https://www.apache.org/licenses/LICENSE-2.0".into());
                            }
                            ui.add_space(space::L);
                            if widgets::link(ui, copy::about::LICENCE_KOPIA_SITE).clicked() {
                                open = Some("https://kopia.io".into());
                            }
                        });
                        ui.add_space(space::M);
                        widgets::paragraph_at(
                            ui,
                            copy::about::LICENCE_FONTS,
                            Type::Small,
                            t.text_muted,
                            520.0,
                        );
                        ui.add_space(space::L);
                        if Button::secondary(copy::about::LICENCE_COPY_ALL)
                            .icon(Icon::Copy)
                            .show(ui)
                            .clicked()
                        {
                            let block = format!(
                                "{}\n\n{}\n\n{}",
                                copy::about::LICENCE_SELF,
                                copy::about::LICENCE_KOPIA,
                                copy::about::LICENCE_FONTS
                            );
                            ui.ctx().copy_text(block);
                            self.toasts.success(copy::toast::COPIED_CLIPBOARD);
                        }
                    });

                    ui.add_space(space::XL);
                    ui.horizontal_wrapped(|ui| {
                        for (label, url) in [
                            (copy::about::LINK_WEBSITE, WEBSITE),
                            (copy::about::LINK_DOCS, DOCS),
                            (copy::about::LINK_ISSUE, ISSUES),
                            (copy::about::LINK_KOPIA_DOCS, KOPIA_DOCS),
                            (copy::about::LINK_RELEASES, RELEASES),
                        ] {
                            if Button::ghost(label).icon(Icon::ExternalLink).show(ui).clicked() {
                                let target = if label == copy::about::LINK_ISSUE {
                                    // Pre-fill the version and OS, so a report
                                    // arrives with the two facts it needs.
                                    // The commit goes in the prefill too. A
                                    // report against "0.1.0" cannot be told
                                    // apart from one against any other build
                                    // that also calls itself 0.1.0.
                                    format!(
                                        "{url}?body=superbackup%20{}%20on%20{}-{}",
                                        build, info.target_os, info.target_arch
                                    )
                                } else {
                                    url.to_string()
                                };
                                open = Some(target);
                            }
                        }
                    });

                    ui.add_space(space::XL);
                    widgets::text(ui, copy::about::COPYRIGHT, Type::Small, t.text_muted);
                    ui.add_space(space::H2);
                },
            );
        });

        if let Some(url) = open {
            let _ = open::that_detached(url);
        }
    }

    /// Settings › Updates: the version that is running, whether a newer one
    /// exists, and the releases page.
    pub(crate) fn settings_updates(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let info = superbackup_core::build_info();
        let build = crate::build::short();
        // As on About: where the background service is a different build,
        // say so rather than letting one number stand for both.
        let daemon_build = self
            .data
            .version
            .as_ref()
            .map(|v| if v.build.is_empty() { v.version.clone() } else { v.build.clone() })
            .filter(|reported| *reported != build);

        SettingsCard::new(Icon::Info, words::settings::CARD_VERSION).show(ui, |ui| {
            components::settings_row(ui, words::settings::VERSION, None, |ui| {
                widgets::text(ui, &build, Type::MonoSmall, t.text_secondary);
            });
            components::settings_row(ui, words::settings::BUILT_FOR, None, |ui| {
                widgets::text(
                    ui,
                    format!("{} {}", info.target_os, info.target_arch),
                    Type::MonoSmall,
                    t.text_secondary,
                );
            });
            if let Some(daemon) = &daemon_build {
                components::settings_row(ui, words::settings::DAEMON_BUILD, None, |ui| {
                    widgets::text(ui, daemon, Type::MonoSmall, t.warning.tint_text);
                });
            }
        });

        ui.add_space(12.0);
        self.about_updates(ui);

        ui.add_space(12.0);
        let mut open = false;
        SettingsCard::new(Icon::ExternalLink, words::settings::RELEASES)
            .description(words::settings::RELEASES_BODY)
            .show_with(
                ui,
                |ui| {
                    open = Button::secondary(words::settings::RELEASES_OPEN)
                        .compact()
                        .show(ui)
                        .clicked();
                },
                |_| {},
            );
        if open {
            let _ = open::that_detached(RELEASES);
        }
    }

    /// Whether a newer superbackup exists, and the button that installs it.
    ///
    /// Nothing here happens on its own. The check is on a weekly timer that can
    /// be switched off; the install is a button. This is the process holding
    /// the user's repository keys and quite possibly running a backup, and
    /// replacing its own binary underneath itself has no good failure mode — so
    /// the decision is always theirs.
    fn about_updates(&mut self, ui: &mut Ui) {
        let t = theme::tokens(ui.ctx());
        let mut check = false;
        let mut install = false;
        let mut open_notes: Option<String> = None;
        let mut settings_changed: Option<superbackup_core::update::SelfUpdateSettings> = None;

        SettingsCard::new(Icon::Download, words::settings::CARD_UPDATE).show(ui, |ui| {
            components::settings_rule(ui);

            // The new binary is on disk and the old one is still running. Said
            // first and loudest, because every other line on this card would
            // otherwise describe a version that is not what is executing.
            if self.screens.about.restart_required {
                widgets::banner(
                    ui,
                    widgets::BannerKind::Success,
                    copy::update::RESTART_TITLE,
                    Some(copy::update::RESTART_BODY),
                    |_| {},
                );
                ui.add_space(space::M);
            }

            let reply = self.screens.about.update.clone();
            match reply.as_ref().map(|r| &r.status) {
                Some(UpdateStatus::Available(release)) => {
                    widgets::banner(
                        ui,
                        widgets::BannerKind::Info,
                        &copy::update::available(&release.version),
                        release.name.as_deref(),
                        |_| {},
                    );
                    ui.add_space(space::M);
                    if let Some(notes) = &release.notes {
                        widgets::paragraph_at(
                            ui,
                            notes.clone(),
                            Type::Small,
                            t.text_secondary,
                            COLUMN_W,
                        );
                        ui.add_space(space::M);
                    }
                    // Why it cannot be installed here, when it cannot. A
                    // package-managed copy is not broken and must not be told
                    // it is: it is told to update the way it was installed.
                    if let Some(blocked) = reply.as_ref().and_then(|r| r.blocked.clone()) {
                        widgets::paragraph_at(
                            ui,
                            blocked,
                            Type::Small,
                            t.warning.tint_text,
                            COLUMN_W,
                        );
                        ui.add_space(space::M);
                    }
                    ui.horizontal(|ui| {
                        let installable = reply.as_ref().is_some_and(|r| r.installable)
                            && !self.screens.about.installing;
                        let label = if self.screens.about.installing {
                            copy::update::INSTALLING
                        } else {
                            copy::update::INSTALL
                        };
                        if Button::primary(label).enabled(installable).show(ui).clicked() {
                            install = true;
                        }
                        if Button::ghost(copy::update::NOTES).show(ui).clicked() {
                            open_notes = Some(release.url.clone());
                        }
                    });
                }
                Some(UpdateStatus::UpToDate { current }) => {
                    widgets::text(
                        ui,
                        copy::update::up_to_date(current),
                        Type::Body,
                        t.text_secondary,
                    );
                }
                Some(UpdateStatus::Unreleased { current, .. }) => {
                    widgets::text(
                        ui,
                        copy::update::unreleased(current),
                        Type::Body,
                        t.text_secondary,
                    );
                }
                Some(UpdateStatus::Failed { reason }) => {
                    widgets::paragraph_at(
                        ui,
                        copy::update::failed(reason),
                        Type::Small,
                        t.warning.tint_text,
                        COLUMN_W,
                    );
                }
                Some(UpdateStatus::Disabled) | None => {}
            }

            if let Some(error) = &self.screens.about.error {
                ui.add_space(space::M);
                widgets::paragraph_at(ui, error.clone(), Type::Small, t.danger.tint_text, COLUMN_W);
            }

            ui.add_space(space::L);
            ui.horizontal(|ui| {
                let label = if self.screens.about.checking {
                    copy::update::CHECKING
                } else {
                    copy::update::CHECK
                };
                if Button::secondary(label)
                    .icon(Icon::RefreshCw)
                    .enabled(!self.screens.about.checking)
                    .show(ui)
                    .clicked()
                {
                    check = true;
                }
                if let Some(at) = reply.as_ref().and_then(|r| r.checked_at) {
                    ui.add_space(space::M);
                    widgets::text(
                        ui,
                        copy::update::checked(&crate::gui::format::relative_past(
                            at,
                            chrono::Utc::now(),
                        )),
                        Type::Small,
                        t.text_muted,
                    );
                }
            });

            ui.add_space(space::L);
            widgets::divider(ui);
            ui.add_space(space::L);

            let mut settings = self.data.settings.self_update.clone();
            let before = settings.clone();
            let mut enabled = settings.enabled;
            if widgets::toggle(
                ui,
                &mut enabled,
                copy::update::AUTO,
                Some(copy::update::AUTO_BODY),
                true,
            )
            .clicked()
            {
                settings.enabled = enabled;
            }
            if settings.enabled {
                ui.add_space(space::M);
                let mut prereleases = settings.include_prereleases;
                if widgets::checkbox(
                    ui,
                    &mut prereleases,
                    copy::update::PRERELEASES,
                    Some(copy::update::PRERELEASES_BODY),
                    true,
                )
                .clicked()
                {
                    settings.include_prereleases = prereleases;
                }
            }
            if settings != before {
                settings_changed = Some(settings);
            }
        });

        if let Some(url) = open_notes {
            let _ = open::that_detached(&url);
        }
        if check {
            self.screens.about.checking = true;
            self.screens.about.error = None;
            self.ask(Intent::UpdateCheck, Request::AppUpdateCheck { force: true });
        }
        if install {
            self.screens.about.installing = true;
            self.screens.about.error = None;
            self.ask(Intent::UpdateInstall, Request::AppUpdateInstall { version: None });
        }
        if let Some(settings) = settings_changed {
            let mut all = self.data.settings.clone();
            all.self_update = settings;
            self.ask(Intent::Settings, Request::SettingsUpdate { settings: Box::new(all) });
        }
    }
}
