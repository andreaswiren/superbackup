//! What the Containers and WSL sections say before there is a list to show
//! (`SECTIONS_SPEC.md` §13, mockup S18).
//!
//! The lists themselves — containers, images, volumes, distributions — are
//! other screens, built elsewhere. What is here is every state in which there
//! is no list: no engine on this PC, an engine that is installed and not
//! running, one that refuses this account, and WSL not being installed. Each
//! says what is wrong in the user's terms and offers only things that work.
//!
//! With an engine that answers, the page says how much of the thing there is
//! and nothing more; the list replaces that sentence when it arrives.

use egui::{Align, Layout, Sense, Ui, Vec2};

use crate::gui::app::App;
use crate::gui::copy_sections as words;
use crate::gui::icons::Icon;
use crate::gui::nav::{ContainersPage, Route, SettingsAnchor, WslPage};
use crate::gui::sections::{EngineState, Visibility};
use crate::gui::theme::{self, space, Type};
use crate::gui::widgets::{self, Button};

/// One state: an icon, what is the matter, what it means, and what to do.
struct Notice<'a> {
    icon: Icon,
    title: String,
    body: String,
    /// Consequences, one a line, each with a small mark before it.
    points: Vec<String>,
    /// The first is the primary button.
    actions: Vec<&'a str>,
    foot: Option<&'a str>,
}

/// Draw a notice in the middle of the screen. Returns the index of the
/// action that was pressed.
fn notice(ui: &mut Ui, notice: &Notice) -> Option<usize> {
    const WIDTH: f32 = 460.0;
    let t = theme::tokens(ui.ctx());
    let mut pressed = None;
    let available = ui.available_size();
    let width = WIDTH.min(available.x);

    // Measured first, so the block sits in the true middle.
    let body_h =
        widgets::galley_wrapped(ui, &notice.body, Type::Body, t.text_secondary, width).size().y;
    let mut height = 32.0 + space::XL + 24.0 + space::M + body_h;
    height += notice.points.len() as f32 * 22.0;
    if !notice.actions.is_empty() {
        height += space::XXL + 30.0;
    }
    if notice.foot.is_some() {
        height += space::XL + 18.0;
    }
    let top = ((available.y - height) / 2.0).max(0.0);

    ui.allocate_ui_with_layout(available, Layout::top_down(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(top);
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover());
        notice.icon.paint(ui.painter(), rect, t.text_muted);
        ui.add_space(space::XL);
        widgets::text(ui, &notice.title, Type::H2, t.text_primary);
        ui.add_space(space::M);
        ui.allocate_ui_with_layout(Vec2::new(width, 0.0), Layout::top_down(Align::Center), |ui| {
            let g = widgets::galley_wrapped(ui, &notice.body, Type::Body, t.text_secondary, width);
            let (rect, _) = ui.allocate_exact_size(g.size(), Sense::hover());
            ui.painter().galley(rect.min, g, t.text_secondary);
        });
        if !notice.points.is_empty() {
            // One block, centred as a whole, with its lines starting on one
            // edge: points centred one by one read as a ragged poem.
            let points: Vec<_> = notice
                .points
                .iter()
                .map(|p| {
                    widgets::galley_wrapped(ui, p, Type::Small, t.text_secondary, width - 20.0)
                })
                .collect();
            let block = points.iter().map(|g| g.size().x).fold(0.0_f32, f32::max) + 20.0;
            ui.allocate_ui_with_layout(Vec2::new(block, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for g in points {
                    ui.add_space(space::S);
                    let (rect, _) =
                        ui.allocate_exact_size(Vec2::new(block, g.size().y), Sense::hover());
                    ui.painter().circle_filled(
                        egui::Pos2::new(rect.left() + 6.0, rect.top() + 8.0),
                        2.0,
                        t.text_muted,
                    );
                    ui.painter().galley(
                        egui::Pos2::new(rect.left() + 20.0, rect.top()),
                        g,
                        t.text_secondary,
                    );
                }
            });
        }
        if !notice.actions.is_empty() {
            ui.add_space(space::XXL);
            // Centre the row: measure it, then indent by half of what is left.
            let widths: f32 = notice
                .actions
                .iter()
                .map(|a| widgets::galley(ui, *a, Type::BodyStrong, t.text_primary).size().x + 26.0)
                .sum::<f32>()
                + space::M * (notice.actions.len().saturating_sub(1)) as f32;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = space::M;
                ui.add_space(((ui.available_width() - widths) / 2.0).max(0.0));
                for (index, label) in notice.actions.iter().enumerate() {
                    let button =
                        if index == 0 { Button::primary(label) } else { Button::secondary(label) };
                    if button.show(ui).clicked() {
                        pressed = Some(index);
                    }
                }
            });
        }
        if let Some(foot) = notice.foot {
            ui.add_space(space::XL);
            widgets::text(ui, foot, Type::Small, t.text_muted);
        }
    });
    pressed
}

impl App {
    pub(crate) fn show_containers(&mut self, ui: &mut Ui, page: ContainersPage) {
        let Some(docker) = self.found.docker.clone() else {
            // Reached with the section set to Always, or by a link: there is
            // no engine, and the page says so rather than showing an empty
            // list as though one had been asked.
            let pressed = notice(
                ui,
                &Notice {
                    icon: Icon::Container,
                    title: words::state::NO_ENGINE_TITLE.to_string(),
                    body: words::state::NO_ENGINE_BODY.to_string(),
                    points: Vec::new(),
                    actions: vec![words::state::SECTION_SETTINGS, words::state::HIDE_CONTAINERS],
                    foot: Some(words::state::NO_ENGINE_FOOT),
                },
            );
            match pressed {
                Some(0) => self.go_setting(SettingsAnchor::ShowContainers),
                Some(_) => {
                    self.sections.prefs.show_containers = Visibility::Never;
                    self.go(Route::Dashboard);
                }
                None => {}
            }
            return;
        };

        match docker.state {
            EngineState::NotRunning => {
                let mut points = vec![words::state::OFF_SKIPPED.to_string()];
                if docker.snapshots > 0 {
                    points.push(words::state::off_snapshots(docker.snapshots));
                }
                let start = words::engine::start(&docker.engine);
                let mut actions = Vec::new();
                if docker.can_start {
                    actions.push(start.as_str());
                }
                actions.push(words::state::TRY_AGAIN);
                actions.push(words::state::OPEN_TERMINAL);
                let pressed = notice(
                    ui,
                    &Notice {
                        icon: Icon::Unplug,
                        title: words::state::off_title(&docker.engine),
                        body: words::state::off_body(
                            &docker.context,
                            &docker.endpoint,
                            &docker.engine,
                        ),
                        points,
                        actions: actions.clone(),
                        foot: None,
                    },
                );
                match pressed.and_then(|index| actions.get(index).copied()) {
                    Some(label) if label == words::state::TRY_AGAIN => self.refresh(),
                    Some(label) if label == words::state::OPEN_TERMINAL => {
                        self.terminal.set_open(true)
                    }
                    Some(_) => self.request_engine_start(),
                    None => {}
                }
            }
            EngineState::PermissionDenied => {
                let title = if cfg!(windows) {
                    words::state::DENIED_TITLE_WINDOWS
                } else {
                    words::state::DENIED_TITLE
                };
                let pressed = notice(
                    ui,
                    &Notice {
                        icon: Icon::Unplug,
                        title: title.to_string(),
                        body: words::state::denied_body(&docker.endpoint),
                        points: Vec::new(),
                        actions: vec![words::state::TRY_AGAIN],
                        foot: Some(words::state::DENIED_FOOT),
                    },
                );
                if pressed.is_some() {
                    self.refresh();
                }
            }
            EngineState::Running => {
                let body = match page {
                    ContainersPage::Containers => words::state::containers_summary(
                        docker.running,
                        docker.containers,
                        &docker.context,
                    ),
                    ContainersPage::Snapshots => words::state::snapshots_summary(docker.snapshots),
                    other => words::state::count_on(
                        docker.count(other).unwrap_or(0),
                        &other.title().to_lowercase(),
                        &docker.context,
                    ),
                };
                notice(
                    ui,
                    &Notice {
                        icon: page.icon(),
                        title: page.title().to_string(),
                        body,
                        points: Vec::new(),
                        actions: Vec::new(),
                        foot: None,
                    },
                );
            }
        }
    }

    pub(crate) fn show_wsl(&mut self, ui: &mut Ui, page: WslPage) {
        let Some(wsl) = self.found.wsl.clone() else {
            let pressed = notice(
                ui,
                &Notice {
                    icon: Icon::SquareTerminal,
                    title: words::state::NO_WSL_TITLE.to_string(),
                    body: words::state::NO_WSL_BODY.to_string(),
                    points: Vec::new(),
                    actions: vec![words::state::SECTION_SETTINGS, words::state::HIDE_WSL],
                    foot: None,
                },
            );
            match pressed {
                Some(0) => self.go_setting(SettingsAnchor::ShowWsl),
                Some(_) => {
                    self.sections.prefs.show_wsl = Visibility::Never;
                    self.go(Route::Dashboard);
                }
                None => {}
            }
            return;
        };
        let body = match page {
            WslPage::Distributions => {
                words::state::wsl_summary(wsl.running, wsl.distributions, wsl.version)
            }
            WslPage::Snapshots => words::state::snapshots_summary(wsl.snapshots),
        };
        notice(
            ui,
            &Notice {
                icon: page.icon(),
                title: page.title().to_string(),
                body,
                points: Vec::new(),
                actions: Vec::new(),
                foot: None,
            },
        );
    }
}
