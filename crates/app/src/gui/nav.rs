//! Where the window is, and how it got there.
//!
//! The sidebar is grouped (`design/redesign/sections/SECTIONS_SPEC.md` §2):
//! Dashboard on its own, then BACKUP, CONTAINERS, WSL and DEVELOPER, and
//! Settings pinned to the foot. A [`Section`] is one row of it; a [`Route`] is
//! a screen, including the sub-screens that push on top of a row's own.
//! Projects are deliberately not a row: a project groups jobs, it does not own
//! anything, and making it a destination would imply that it does.
//!
//! Two things that were rows are not any more. Storage providers is the
//! second tab of Destinations, and About is the last category of Settings.
//! [`route_named`] keeps their old names resolving.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]
use uuid::Uuid;

use super::copy;
use super::copy_sections as words;
use super::icons::Icon;

/// The screens of the CONTAINERS group, in sidebar order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ContainersPage {
    Containers,
    Compose,
    Images,
    Volumes,
    Networks,
    Snapshots,
}

impl ContainersPage {
    pub const ALL: [ContainersPage; 6] = [
        ContainersPage::Containers,
        ContainersPage::Compose,
        ContainersPage::Images,
        ContainersPage::Volumes,
        ContainersPage::Networks,
        ContainersPage::Snapshots,
    ];

    /// The pages that have a row in the sidebar: all of them. Snapshots was
    /// left out while nothing could make a snapshot of a container; a job
    /// can now, and the page lists what such jobs have made.
    pub const LISTED: [ContainersPage; 6] = ContainersPage::ALL;

    pub fn title(self) -> &'static str {
        match self {
            ContainersPage::Containers => words::nav::CONTAINERS,
            ContainersPage::Compose => words::nav::COMPOSE,
            ContainersPage::Images => words::nav::IMAGES,
            ContainersPage::Volumes => words::nav::VOLUMES,
            ContainersPage::Networks => words::nav::NETWORKS,
            ContainersPage::Snapshots => words::nav::SNAPSHOTS,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            ContainersPage::Containers => Icon::Container,
            ContainersPage::Compose => Icon::Layers,
            ContainersPage::Images => Icon::Disc3,
            ContainersPage::Volumes => Icon::Database,
            ContainersPage::Networks => Icon::Network,
            ContainersPage::Snapshots => Icon::GalleryVerticalEnd,
        }
    }
}

/// The screens of the WSL group. The group exists only on Windows; the type
/// exists everywhere so that a route is the same value on every platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WslPage {
    Distributions,
    Snapshots,
}

impl WslPage {
    pub const ALL: [WslPage; 2] = [WslPage::Distributions, WslPage::Snapshots];

    /// The pages that have a row in the sidebar: see
    /// [`ContainersPage::LISTED`].
    pub const LISTED: [WslPage; 2] = WslPage::ALL;

    pub fn title(self) -> &'static str {
        match self {
            WslPage::Distributions => words::nav::DISTRIBUTIONS,
            WslPage::Snapshots => words::nav::SNAPSHOTS,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            WslPage::Distributions => Icon::SquareTerminal,
            WslPage::Snapshots => Icon::GalleryVerticalEnd,
        }
    }
}

/// The four folding groups of the sidebar. Dashboard and Settings belong to
/// none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Backup,
    Containers,
    Wsl,
    Developer,
}

impl Group {
    pub const ALL: [Group; 4] = [Group::Backup, Group::Containers, Group::Wsl, Group::Developer];

    /// The header, as written. It is drawn in capitals; a screen reader and a
    /// tooltip get it as a word.
    pub fn title(self) -> &'static str {
        match self {
            Group::Backup => words::nav::GROUP_BACKUP,
            Group::Containers => words::nav::GROUP_CONTAINERS,
            Group::Wsl => words::nav::GROUP_WSL,
            Group::Developer => words::nav::GROUP_DEVELOPER,
        }
    }

    /// The name the folded state is saved under. Never shown, never renamed.
    pub fn key(self) -> &'static str {
        match self {
            Group::Backup => "backup",
            Group::Containers => "containers",
            Group::Wsl => "wsl",
            Group::Developer => "developer",
        }
    }

    pub fn sections(self) -> Vec<Section> {
        match self {
            Group::Backup => {
                vec![Section::Jobs, Section::Destinations, Section::Restore, Section::Activity]
            }
            Group::Containers => {
                ContainersPage::LISTED.iter().map(|p| Section::Containers(*p)).collect()
            }
            Group::Wsl => WslPage::LISTED.iter().map(|p| Section::Wsl(*p)).collect(),
            Group::Developer => vec![Section::Git, Section::Credentials],
        }
    }
}

/// One row of the sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Dashboard,
    Jobs,
    /// Destinations, and — as its second tab — the storage providers that
    /// exist to make S3 destinations.
    Destinations,
    Restore,
    Activity,
    Containers(ContainersPage),
    Wsl(WslPage),
    /// Which backed-up folders are git repositories, and whether their work
    /// exists anywhere but this disk.
    Git,
    /// The keys and tokens this machine signs in with.
    Credentials,
    Settings,
}

impl Section {
    /// Every row there can be, top to bottom: sixteen. Which of them are on
    /// screen is decided by [`sections`](super::sections), not here.
    pub fn all() -> Vec<Section> {
        let mut all = vec![Section::Dashboard];
        for group in Group::ALL {
            all.extend(group.sections());
        }
        all.push(Section::Settings);
        all
    }

    pub fn title(self) -> &'static str {
        match self {
            Section::Dashboard => "Dashboard",
            Section::Jobs => copy::jobs::TITLE,
            Section::Destinations => copy::dest::TITLE,
            Section::Restore => copy::restore::TITLE,
            Section::Activity => copy::activity::TITLE,
            Section::Containers(page) => page.title(),
            Section::Wsl(page) => page.title(),
            Section::Git => copy::git::TITLE,
            Section::Credentials => copy::cred::TITLE,
            Section::Settings => copy::settings::TITLE,
        }
    }

    /// The collapsed sidebar shows only this, so the label lives in the
    /// tooltip. `SECTIONS_SPEC.md` §14.1.
    pub fn icon(self) -> Icon {
        match self {
            Section::Dashboard => Icon::LayoutDashboard,
            Section::Jobs => Icon::Repeat,
            Section::Destinations => Icon::HardDrive,
            Section::Restore => Icon::History,
            Section::Activity => Icon::List,
            Section::Containers(page) => page.icon(),
            Section::Wsl(page) => page.icon(),
            Section::Git => Icon::GitBranch,
            Section::Credentials => Icon::KeySquare,
            Section::Settings => Icon::Settings,
        }
    }

    /// The group this row is listed under, if any.
    pub fn group(self) -> Option<Group> {
        match self {
            Section::Dashboard | Section::Settings => None,
            Section::Jobs | Section::Destinations | Section::Restore | Section::Activity => {
                Some(Group::Backup)
            }
            Section::Containers(_) => Some(Group::Containers),
            Section::Wsl(_) => Some(Group::Wsl),
            Section::Git | Section::Credentials => Some(Group::Developer),
        }
    }

    /// `Ctrl/Cmd + 1…9` (`SECTIONS_SPEC.md` §15.1): the numbers follow the
    /// sidebar from the top, one per group after BACKUP. Credentials and
    /// every Containers and WSL row but the first have none.
    pub fn shortcut(self) -> Option<egui::Key> {
        match self {
            Section::Dashboard => Some(egui::Key::Num1),
            Section::Jobs => Some(egui::Key::Num2),
            Section::Destinations => Some(egui::Key::Num3),
            Section::Restore => Some(egui::Key::Num4),
            Section::Activity => Some(egui::Key::Num5),
            Section::Containers(ContainersPage::Containers) => Some(egui::Key::Num6),
            Section::Wsl(WslPage::Distributions) => Some(egui::Key::Num7),
            Section::Git => Some(egui::Key::Num8),
            Section::Settings => Some(egui::Key::Num9),
            Section::Containers(_) | Section::Wsl(_) | Section::Credentials => None,
        }
    }

    pub fn route(self) -> Route {
        match self {
            Section::Dashboard => Route::Dashboard,
            Section::Jobs => Route::Jobs,
            Section::Destinations => Route::Destinations,
            Section::Restore => Route::Restore,
            Section::Activity => Route::Activity,
            Section::Containers(page) => Route::Containers(page),
            Section::Wsl(page) => Route::Wsl(page),
            Section::Git => Route::Git,
            Section::Credentials => Route::Credentials,
            Section::Settings => Route::Settings(SettingsSection::General),
        }
    }
}

/// The four groups of the Settings sub-navigation (`SECTIONS_SPEC.md` §10.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsGroup {
    App,
    Backups,
    Integrations,
    System,
}

impl SettingsGroup {
    pub const ALL: [SettingsGroup; 4] = [
        SettingsGroup::App,
        SettingsGroup::Backups,
        SettingsGroup::Integrations,
        SettingsGroup::System,
    ];

    pub fn title(self) -> &'static str {
        match self {
            SettingsGroup::App => words::settings::GROUP_APP,
            SettingsGroup::Backups => words::settings::GROUP_BACKUPS,
            SettingsGroup::Integrations => words::settings::GROUP_INTEGRATIONS,
            SettingsGroup::System => words::settings::GROUP_SYSTEM,
        }
    }
}

/// The twelve settings categories of `SECTIONS_SPEC.md` §10.1.
///
/// What used to be ten flat sections became these. Three of the old ones are
/// cards now rather than pages — Scheduling on General, Remote configuration
/// and Reset on Advanced. [`SettingsAnchor`] names those cards, and
/// [`route_named`] keeps the old names pointing at them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsSection {
    General,
    Appearance,
    Notifications,
    Updates,
    /// Vault & security.
    Security,
    Bandwidth,
    /// Backup engine: which kopia is run, and why.
    Kopia,
    /// Containers & WSL.
    Containers,
    Terminal,
    /// Machine service.
    Service,
    Advanced,
    About,
}

impl SettingsSection {
    pub const ALL: [SettingsSection; 12] = [
        SettingsSection::General,
        SettingsSection::Appearance,
        SettingsSection::Notifications,
        SettingsSection::Updates,
        SettingsSection::Security,
        SettingsSection::Bandwidth,
        SettingsSection::Kopia,
        SettingsSection::Containers,
        SettingsSection::Terminal,
        SettingsSection::Service,
        SettingsSection::Advanced,
        SettingsSection::About,
    ];

    pub fn title(self) -> &'static str {
        use words::settings as s;
        match self {
            SettingsSection::General => copy::settings::SECTION_GENERAL,
            SettingsSection::Appearance => super::copy_appearance::TITLE,
            SettingsSection::Notifications => copy::settings::SECTION_NOTIFICATIONS,
            SettingsSection::Updates => s::UPDATES,
            SettingsSection::Security => s::VAULT,
            SettingsSection::Bandwidth => copy::settings::SECTION_BANDWIDTH,
            SettingsSection::Kopia => s::ENGINE,
            SettingsSection::Containers => s::CONTAINERS,
            SettingsSection::Terminal => s::TERMINAL,
            SettingsSection::Service => s::SERVICE,
            SettingsSection::Advanced => copy::settings::SECTION_ADVANCED,
            SettingsSection::About => s::ABOUT,
        }
    }

    /// The one sentence under the category's title.
    pub fn lead(self) -> &'static str {
        use words::settings as s;
        match self {
            SettingsSection::General => s::GENERAL_LEAD,
            SettingsSection::Appearance => s::APPEARANCE_LEAD,
            SettingsSection::Notifications => s::NOTIFICATIONS_LEAD,
            SettingsSection::Updates => s::UPDATES_LEAD,
            SettingsSection::Security => s::VAULT_LEAD,
            SettingsSection::Bandwidth => s::BANDWIDTH_LEAD,
            SettingsSection::Kopia => s::ENGINE_LEAD,
            SettingsSection::Containers => s::CONTAINERS_LEAD,
            SettingsSection::Terminal => s::TERMINAL_LEAD,
            SettingsSection::Service => s::SERVICE_LEAD,
            SettingsSection::Advanced => s::ADVANCED_LEAD,
            SettingsSection::About => s::ABOUT_LEAD,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            SettingsSection::General => Icon::SlidersHorizontal,
            SettingsSection::Appearance => Icon::Palette,
            SettingsSection::Notifications => Icon::Bell,
            SettingsSection::Updates => Icon::Download,
            SettingsSection::Security => Icon::LockKeyhole,
            SettingsSection::Bandwidth => Icon::Gauge,
            SettingsSection::Kopia => Icon::Package,
            SettingsSection::Containers => Icon::Container,
            SettingsSection::Terminal => Icon::SquareTerminal,
            SettingsSection::Service => Icon::ServerCog,
            SettingsSection::Advanced => Icon::Wrench,
            SettingsSection::About => Icon::Info,
        }
    }

    pub fn group(self) -> SettingsGroup {
        match self {
            SettingsSection::General
            | SettingsSection::Appearance
            | SettingsSection::Notifications
            | SettingsSection::Updates => SettingsGroup::App,
            SettingsSection::Security | SettingsSection::Bandwidth | SettingsSection::Kopia => {
                SettingsGroup::Backups
            }
            SettingsSection::Containers | SettingsSection::Terminal => SettingsGroup::Integrations,
            SettingsSection::Service | SettingsSection::Advanced | SettingsSection::About => {
                SettingsGroup::System
            }
        }
    }
}

/// A card inside a settings category that something outside Settings links
/// to. Going to one opens its category, scrolls the card into view and marks
/// it once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsAnchor {
    /// General › Scheduling. Was the Scheduling page.
    Scheduling,
    /// Advanced › Remote configuration. Was the Remote configuration page.
    Remote,
    /// Advanced › Reset. Was the Reset page.
    Reset,
    /// Containers & WSL › Docker engine, where "Show the Containers section" is.
    ShowContainers,
    /// Containers & WSL › WSL, where "Show the WSL section" is.
    ShowWsl,
}

impl SettingsAnchor {
    pub const ALL: [SettingsAnchor; 5] = [
        SettingsAnchor::Scheduling,
        SettingsAnchor::Remote,
        SettingsAnchor::Reset,
        SettingsAnchor::ShowContainers,
        SettingsAnchor::ShowWsl,
    ];

    /// The category the card is in.
    pub fn section(self) -> SettingsSection {
        match self {
            SettingsAnchor::Scheduling => SettingsSection::General,
            SettingsAnchor::Remote | SettingsAnchor::Reset => SettingsSection::Advanced,
            SettingsAnchor::ShowContainers | SettingsAnchor::ShowWsl => SettingsSection::Containers,
        }
    }
}

/// Where a screen name lands: the `--screen` names the tray and the command
/// line use, old and new.
///
/// Deliberately forgiving, and the one place the old names are kept alive.
/// `providers` and `about` were sidebar rows; `scheduling`, `remote` and
/// `reset` were settings pages. Each still goes somewhere, and the somewhere
/// is where the thing now lives. The second value is the card to reveal when
/// the destination is a card rather than a whole page.
pub fn route_named(name: &str) -> Option<(Route, Option<SettingsAnchor>)> {
    let settings = |section| Some((Route::Settings(section), None));
    let card = |anchor: SettingsAnchor| Some((Route::Settings(anchor.section()), Some(anchor)));
    let plain = |route| Some((route, None));
    match name.trim().to_ascii_lowercase().as_str() {
        "dashboard" | "home" => plain(Route::Dashboard),
        "jobs" => plain(Route::Jobs),
        "activity" => plain(Route::Activity),
        "destinations" => plain(Route::Destinations),
        // The tab, not a screen of its own any more.
        "providers" | "storage" => plain(Route::Providers),
        "git" => plain(Route::Git),
        "credentials" | "keys" => plain(Route::Credentials),
        "restore" => plain(Route::Restore),
        "containers" => plain(Route::Containers(ContainersPage::Containers)),
        "compose" => plain(Route::Containers(ContainersPage::Compose)),
        "images" => plain(Route::Containers(ContainersPage::Images)),
        "volumes" => plain(Route::Containers(ContainersPage::Volumes)),
        "networks" => plain(Route::Containers(ContainersPage::Networks)),
        "container-snapshots" => plain(Route::Containers(ContainersPage::Snapshots)),
        "wsl" | "distributions" => plain(Route::Wsl(WslPage::Distributions)),
        "wsl-snapshots" => plain(Route::Wsl(WslPage::Snapshots)),
        "settings" | "general" => settings(SettingsSection::General),
        "appearance" => settings(SettingsSection::Appearance),
        "notifications" => settings(SettingsSection::Notifications),
        "updates" => settings(SettingsSection::Updates),
        "security" | "vault" => settings(SettingsSection::Security),
        "bandwidth" => settings(SettingsSection::Bandwidth),
        "kopia" | "engine" => settings(SettingsSection::Kopia),
        "containers-wsl" | "integrations" => settings(SettingsSection::Containers),
        "terminal" => settings(SettingsSection::Terminal),
        "service" => settings(SettingsSection::Service),
        "advanced" => settings(SettingsSection::Advanced),
        "about" => settings(SettingsSection::About),
        "scheduling" => card(SettingsAnchor::Scheduling),
        "remote" => card(SettingsAnchor::Remote),
        "reset" => card(SettingsAnchor::Reset),
        _ => None,
    }
}

/// A screen, including the sub-screens that push over a section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Dashboard,
    Jobs,
    /// One job's status page: what it backs up, what it did, and what it has
    /// said for itself. Where a job card goes when clicked.
    JobDetail(Uuid),
    /// The job editor: six sections behind a sub-navigation. An id that names
    /// no job is rendered as an error state rather than a blank screen.
    JobEditor(Uuid),
    /// "What do you want to back up?" — the page every `New job` control
    /// opens (`SECTIONS_SPEC.md` §11.1).
    NewJob,
    /// The job editor over a job that has not been created yet: where the
    /// chooser continues to for the kinds that are folders. The draft is the
    /// editor's own state, not part of the route, for the reason
    /// [`Route::ThemeEditor`] gives.
    JobDraft,
    Destinations,
    DestinationEditor(Uuid),
    /// "Where should backups go?" — the page every `New destination` control
    /// opens (`SECTIONS_SPEC.md` §12).
    NewDestination,
    /// The destination editor over a destination that has not been saved
    /// yet: where the chooser continues to, and where the Google setup and a
    /// provider made on the way come back to.
    DestinationDraft,
    /// The Google sign-in setup: eight steps, pushed over a destination that
    /// is being created or an account being signed in to again.
    GoogleSetup,
    /// The Storage providers tab of Destinations. A route of its own so that
    /// the provider editor has somewhere to go back to and an old link has
    /// somewhere to land; the sidebar row it lights is Destinations.
    Providers,
    ProviderEditor(Uuid),
    NewProvider,
    /// A screen of the CONTAINERS group.
    Containers(ContainersPage),
    /// One container's page, by the id its engine gave it.
    Container(String),
    /// A screen of the WSL group.
    Wsl(WslPage),
    /// One distribution's page, by name.
    Distribution(String),
    /// Restoring a containers backup, pushed over Containers › Snapshots
    /// (`SECTIONS_SPEC.md` §8). Which snapshot, and what has been chosen
    /// about it, is the page's own state, for the reason
    /// [`Route::ThemeEditor`] gives.
    ContainerRestore,
    /// The same for a distribution, pushed over WSL › Snapshots.
    WslRestore,
    Git,
    /// The keys and tokens this machine signs in with.
    Credentials,
    Restore,
    Activity,
    RunDetail(Uuid),
    /// A job's rehearsal: what it would copy, per destination, written
    /// nowhere. Pushed over Jobs, keyed by the job rather than the run so the
    /// screen survives a preview being started twice.
    Preview(Uuid),
    Settings(SettingsSection),
    /// The custom-theme editor, pushed over Settings → Appearance. Which theme
    /// is open is the screen's own state, not part of the route: a route is
    /// somewhere the window can be sent, and an editor with half-typed colours
    /// is not something a link can reconstruct.
    ThemeEditor,
}

impl Route {
    /// The rail item this route belongs to, so a pushed sub-screen keeps its
    /// section marked as current.
    pub fn section(&self) -> Section {
        match self {
            Route::Dashboard => Section::Dashboard,
            Route::Jobs
            | Route::JobDetail(_)
            | Route::JobEditor(_)
            | Route::NewJob
            | Route::JobDraft
            | Route::Preview(_) => Section::Jobs,
            Route::Destinations
            | Route::DestinationEditor(_)
            | Route::NewDestination
            | Route::DestinationDraft
            | Route::GoogleSetup
            | Route::Providers
            | Route::ProviderEditor(_)
            | Route::NewProvider => Section::Destinations,
            // A page with no row of its own lights the row it belongs
            // under: there is always exactly one row lit.
            Route::Container(_) => Section::Containers(ContainersPage::Containers),
            Route::Containers(page) => Section::Containers(*page),
            Route::Wsl(page) => Section::Wsl(*page),
            Route::Distribution(_) => Section::Wsl(WslPage::Distributions),
            Route::ContainerRestore => Section::Containers(ContainersPage::Snapshots),
            Route::WslRestore => Section::Wsl(WslPage::Snapshots),
            Route::Git => Section::Git,
            Route::Credentials => Section::Credentials,
            Route::Restore => Section::Restore,
            Route::Activity | Route::RunDetail(_) => Section::Activity,
            Route::Settings(_) | Route::ThemeEditor => Section::Settings,
        }
    }

    /// True for the pushed screens, which show a breadcrumb and a back button.
    pub fn is_sub_screen(&self) -> bool {
        matches!(
            self,
            Route::JobDetail(_)
                | Route::JobEditor(_)
                | Route::NewJob
                | Route::JobDraft
                | Route::DestinationEditor(_)
                | Route::NewDestination
                | Route::DestinationDraft
                | Route::GoogleSetup
                | Route::ProviderEditor(_)
                | Route::NewProvider
                | Route::RunDetail(_)
                | Route::Preview(_)
                | Route::ThemeEditor
                | Route::Container(_)
                | Route::Distribution(_)
                | Route::ContainerRestore
                | Route::WslRestore
        )
    }

    /// Where the back button goes.
    pub fn parent(&self) -> Route {
        match self {
            // Two levels down: back is the page it was opened from, not the
            // first page of Settings.
            Route::ThemeEditor => Route::Settings(SettingsSection::Appearance),
            // Back from a provider is the providers tab, not the first tab.
            Route::ProviderEditor(_) | Route::NewProvider => Route::Providers,
            _ => self.section().route(),
        }
    }

    /// Every route the interface can be in, for the render smoke tests. The
    /// editor routes appear twice: once against the fixture ids, and once
    /// against an id that does not exist, because a job deleted in another
    /// window must not take the interface down.
    pub fn every() -> Vec<Route> {
        let mut routes = vec![
            Route::Dashboard,
            Route::Jobs,
            Route::JobEditor(super::fixtures::JOB_DEV),
            Route::JobEditor(Uuid::nil()),
            Route::NewJob,
            // With no draft begun: the editor's own "nothing is open" state.
            Route::JobDraft,
            Route::Destinations,
            Route::DestinationEditor(super::fixtures::DEST_LOCAL),
            Route::DestinationEditor(super::fixtures::DEST_S3),
            Route::DestinationEditor(super::fixtures::DEST_MIRROR),
            Route::DestinationEditor(super::fixtures::DEST_ONEDRIVE),
            Route::DestinationEditor(Uuid::nil()),
            Route::NewDestination,
            Route::DestinationDraft,
            Route::GoogleSetup,
            Route::Providers,
            Route::ProviderEditor(super::fixtures::PROVIDER_STORJ),
            Route::ProviderEditor(Uuid::nil()),
            Route::NewProvider,
            Route::Restore,
            Route::Activity,
            Route::RunDetail(super::fixtures::RUN_PARTIAL),
            Route::RunDetail(Uuid::nil()),
            Route::Preview(super::fixtures::JOB_DEV),
            Route::Preview(Uuid::nil()),
            Route::Git,
            Route::Credentials,
            // With no theme open: the editor's own "nothing is open" state.
            Route::ThemeEditor,
        ];
        routes.extend(ContainersPage::ALL.iter().map(|p| Route::Containers(*p)));
        routes.extend(WslPage::ALL.iter().map(|p| Route::Wsl(*p)));
        routes.push(Route::Container(super::fixtures::CONTAINER_DEV.to_string()));
        // One that is not there: the page's own "no longer exists" state.
        routes.push(Route::Container("0".repeat(64)));
        routes.push(Route::Distribution(super::fixtures::DISTRO.to_string()));
        routes.push(Route::Distribution("gone".to_string()));
        // With no restore open: the page's own "nothing is open" state.
        routes.push(Route::ContainerRestore);
        routes.push(Route::WslRestore);
        routes.extend(SettingsSection::ALL.iter().map(|s| Route::Settings(*s)));
        routes
    }
}

/// A small back-stack, so `Escape` and the breadcrumb go where the user came
/// from rather than always to the section root.
#[derive(Debug, Clone)]
pub struct Nav {
    current: Route,
    history: Vec<Route>,
    /// What Back has stepped away from, nearest last: where Forward goes.
    /// Going anywhere new empties it, as in a browser.
    future: Vec<Route>,
}

impl Nav {
    pub fn new() -> Nav {
        Nav { current: Route::Dashboard, history: Vec::new(), future: Vec::new() }
    }

    pub fn current(&self) -> &Route {
        &self.current
    }

    pub fn go(&mut self, route: Route) {
        if route == self.current {
            return;
        }
        self.history.push(self.current.clone());
        if self.history.len() > 32 {
            self.history.remove(0);
        }
        self.future.clear();
        self.current = route;
    }

    /// Change the screen without it becoming a step in the history: a tab
    /// inside a screen, or a settings category. Back then leaves the screen
    /// rather than walking back through every tab that was looked at.
    pub fn replace(&mut self, route: Route) {
        self.current = route;
    }

    /// Back to the previous screen, or to this one's parent when there is no
    /// history — never to nothing.
    pub fn back(&mut self) {
        let from = self.current.clone();
        match self.history.pop() {
            Some(previous) => self.current = previous,
            None => self.current = self.current.parent(),
        }
        if self.current != from {
            self.future.push(from);
        }
    }

    /// Forward again, to where Back came from.
    pub fn forward(&mut self) {
        if let Some(next) = self.future.pop() {
            self.history.push(self.current.clone());
            self.current = next;
        }
    }

    pub fn can_go_forward(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn can_go_back(&self) -> bool {
        !self.history.is_empty() || self.current.is_sub_screen()
    }
}

impl Default for Nav {
    fn default() -> Self {
        Nav::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sidebar_is_fourteen_rows_in_the_documented_order() {
        let all = Section::all();
        assert_eq!(all.len(), 16, "fourteen grouped rows, Dashboard and Settings");
        assert_eq!(all[0], Section::Dashboard);
        assert_eq!(
            all[1..5],
            [Section::Jobs, Section::Destinations, Section::Restore, Section::Activity]
        );
        assert_eq!(all[5], Section::Containers(ContainersPage::Containers));
        assert_eq!(all[10], Section::Containers(ContainersPage::Snapshots));
        assert_eq!(all[11], Section::Wsl(WslPage::Distributions));
        assert_eq!(all[12], Section::Wsl(WslPage::Snapshots));
        assert_eq!(all[13..15], [Section::Git, Section::Credentials]);
        assert_eq!(all[15], Section::Settings);
        for section in &all {
            match section.group() {
                Some(group) => assert!(group.sections().contains(section), "{section:?}"),
                None => assert!(matches!(section, Section::Dashboard | Section::Settings)),
            }
        }
    }

    /// No two rows share a key — an accelerator that opens the wrong page is
    /// worse than none, and adding a section is exactly when that happens —
    /// and the nine keys are the nine of `SECTIONS_SPEC.md` §15.1.
    #[test]
    fn each_shortcut_is_its_own_and_follows_the_sidebar_from_the_top() {
        let mut seen: Vec<egui::Key> = Vec::new();
        for section in Section::all() {
            if let Some(key) = section.shortcut() {
                assert!(!seen.contains(&key), "{section:?} reuses a key");
                seen.push(key);
            }
        }
        use egui::Key::*;
        assert_eq!(seen, [Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9]);
        assert!(Section::Credentials.shortcut().is_none());
    }

    /// Every row leads somewhere, and the route it leads to reports the row
    /// it came from. A mismatch leaves the sidebar highlighting one page
    /// while another is on screen.
    #[test]
    fn every_section_round_trips_through_its_route() {
        for section in Section::all() {
            assert_eq!(section.route().section(), section, "{section:?}");
            assert!(!section.title().is_empty(), "{section:?}");
        }
    }

    #[test]
    fn sub_screens_keep_their_section_selected() {
        assert_eq!(Route::JobEditor(Uuid::nil()).section(), Section::Jobs);
        assert_eq!(Route::RunDetail(Uuid::nil()).section(), Section::Activity);
        // Storage providers is a tab of Destinations, and so are its editors.
        assert_eq!(Route::Providers.section(), Section::Destinations);
        assert_eq!(Route::NewProvider.section(), Section::Destinations);
        assert_eq!(Route::NewProvider.parent(), Route::Providers);
    }

    /// The names the tray and old links use. `providers` and `about` were
    /// sidebar rows and three more were settings pages; each still lands
    /// where the thing now lives.
    #[test]
    fn the_old_names_resolve_to_the_new_places() {
        assert_eq!(route_named("providers"), Some((Route::Providers, None)));
        assert_eq!(route_named("storage"), Some((Route::Providers, None)));
        assert_eq!(route_named("About"), Some((Route::Settings(SettingsSection::About), None)));
        assert_eq!(
            route_named("scheduling"),
            Some((Route::Settings(SettingsSection::General), Some(SettingsAnchor::Scheduling)))
        );
        assert_eq!(
            route_named("remote"),
            Some((Route::Settings(SettingsSection::Advanced), Some(SettingsAnchor::Remote)))
        );
        assert_eq!(
            route_named("reset"),
            Some((Route::Settings(SettingsSection::Advanced), Some(SettingsAnchor::Reset)))
        );
        assert_eq!(route_named("nonsense"), None);
    }

    #[test]
    fn twelve_settings_categories_in_four_groups() {
        assert_eq!(SettingsSection::ALL.len(), 12);
        let per_group: Vec<usize> = SettingsGroup::ALL
            .iter()
            .map(|g| SettingsSection::ALL.iter().filter(|s| s.group() == *g).count())
            .collect();
        assert_eq!(per_group, [4, 3, 2, 3]);
        assert_eq!(SettingsSection::ALL[11], SettingsSection::About);
        // Grouped runs are contiguous: the sub-navigation draws one header
        // per run, and a category out of place would draw its group twice.
        let mut runs = 1;
        for pair in SettingsSection::ALL.windows(2) {
            if pair[0].group() != pair[1].group() {
                runs += 1;
            }
        }
        assert_eq!(runs, 4);
    }

    #[test]
    fn forward_goes_back_to_where_back_came_from_until_something_new_is_opened() {
        let mut nav = Nav::new();
        nav.go(Route::Jobs);
        nav.go(Route::Activity);
        assert!(!nav.can_go_forward());
        nav.back();
        assert_eq!(*nav.current(), Route::Jobs);
        assert!(nav.can_go_forward());
        nav.forward();
        assert_eq!(*nav.current(), Route::Activity);
        nav.back();
        nav.go(Route::Git);
        assert!(!nav.can_go_forward(), "a new page ends the forward history");
    }

    /// A tab inside a screen is not a step in the history.
    #[test]
    fn replacing_the_route_leaves_the_history_alone() {
        let mut nav = Nav::new();
        nav.go(Route::Destinations);
        nav.replace(Route::Providers);
        nav.back();
        assert_eq!(*nav.current(), Route::Dashboard);
    }

    #[test]
    fn back_falls_through_to_the_parent_rather_than_to_nothing() {
        let mut nav = Nav::new();
        nav.go(Route::RunDetail(Uuid::nil()));
        nav.back();
        assert_eq!(*nav.current(), Route::Dashboard);

        let mut nav = Nav::new();
        nav.current = Route::JobEditor(Uuid::nil());
        nav.back();
        assert_eq!(*nav.current(), Route::Jobs);
    }

    #[test]
    fn navigating_to_the_current_route_does_not_grow_the_history() {
        let mut nav = Nav::new();
        nav.go(Route::Dashboard);
        assert!(!nav.can_go_back());
    }

    #[test]
    fn every_settings_section_is_reachable() {
        let routes = Route::every();
        for section in SettingsSection::ALL {
            assert!(routes.contains(&Route::Settings(section)), "{section:?}");
        }
    }
}
