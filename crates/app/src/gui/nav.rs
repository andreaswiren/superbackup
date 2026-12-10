//! Where the window is, and how it got there.
//!
//! Eight rail items — seven destinations plus About — in the fixed order of
//! `UX_SPEC.md` §1, and the sub-screens that push on top of them. Projects are
//! deliberately not a rail item: a project groups jobs, it does not own
//! anything, and making it a destination would imply that it does.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]
use uuid::Uuid;

use super::copy;
use super::icons::Icon;

/// The eight rail items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Dashboard,
    Jobs,
    Destinations,
    Providers,
    /// Which backed-up folders are git repositories, and whether their work
    /// exists anywhere but this disk.
    Git,
    /// The keys and tokens this machine signs in with.
    Credentials,
    Restore,
    Activity,
    Settings,
    About,
}

impl Section {
    pub const ALL: [Section; 10] = [
        Section::Dashboard,
        Section::Jobs,
        Section::Destinations,
        Section::Providers,
        Section::Git,
        Section::Credentials,
        Section::Restore,
        Section::Activity,
        Section::Settings,
        Section::About,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Section::Dashboard => "Dashboard",
            Section::Jobs => copy::jobs::TITLE,
            Section::Destinations => copy::dest::TITLE,
            Section::Providers => copy::prov::TITLE,
            Section::Git => copy::git::TITLE,
            Section::Credentials => copy::cred::TITLE,
            Section::Restore => copy::restore::TITLE,
            Section::Activity => copy::activity::TITLE,
            Section::Settings => copy::settings::TITLE,
            Section::About => "About",
        }
    }

    /// The collapsed rail shows only this, so the label lives in the tooltip.
    pub fn icon(self) -> Icon {
        match self {
            Section::Dashboard => Icon::LayoutDashboard,
            Section::Jobs => Icon::Repeat,
            Section::Destinations => Icon::HardDrive,
            Section::Providers => Icon::KeyRound,
            Section::Git => Icon::GitBranch,
            Section::Credentials => Icon::KeyRound,
            Section::Restore => Icon::History,
            Section::Activity => Icon::List,
            Section::Settings => Icon::Settings,
            Section::About => Icon::Info,
        }
    }

    /// `Ctrl/Cmd + 1…8`. About has no shortcut, matching the spec's table.
    pub fn shortcut(self) -> Option<egui::Key> {
        match self {
            Section::Dashboard => Some(egui::Key::Num1),
            Section::Jobs => Some(egui::Key::Num2),
            Section::Destinations => Some(egui::Key::Num3),
            Section::Providers => Some(egui::Key::Num4),
            Section::Git => Some(egui::Key::Num5),
            Section::Credentials => Some(egui::Key::Num6),
            Section::Restore => Some(egui::Key::Num7),
            Section::Activity => Some(egui::Key::Num8),
            Section::Settings => Some(egui::Key::Num9),
            Section::About => None,
        }
    }

    /// A 12px gap sits above Settings, separating navigation from preferences.
    pub fn gap_before(self) -> bool {
        self == Section::Settings
    }

    pub fn route(self) -> Route {
        match self {
            Section::Dashboard => Route::Dashboard,
            Section::Jobs => Route::Jobs,
            Section::Destinations => Route::Destinations,
            Section::Providers => Route::Providers,
            Section::Git => Route::Git,
            Section::Credentials => Route::Credentials,
            Section::Restore => Route::Restore,
            Section::Activity => Route::Activity,
            Section::Settings => Route::Settings(SettingsSection::General),
            Section::About => Route::About,
        }
    }
}

/// The settings sections: the nine of `UX_SPEC.md` §12, and Appearance,
/// which the redesign added (`design/redesign/SPEC.md` §6) directly after
/// General. Nothing else was moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SettingsSection {
    General,
    Appearance,
    Scheduling,
    Bandwidth,
    Notifications,
    Security,
    Kopia,
    Remote,
    Advanced,
    Reset,
}

impl SettingsSection {
    pub const ALL: [SettingsSection; 10] = [
        SettingsSection::General,
        SettingsSection::Appearance,
        SettingsSection::Scheduling,
        SettingsSection::Bandwidth,
        SettingsSection::Notifications,
        SettingsSection::Security,
        SettingsSection::Kopia,
        SettingsSection::Remote,
        SettingsSection::Advanced,
        SettingsSection::Reset,
    ];
    pub fn title(self) -> &'static str {
        use copy::settings as s;
        match self {
            SettingsSection::General => s::SECTION_GENERAL,
            SettingsSection::Appearance => super::copy_appearance::TITLE,
            SettingsSection::Scheduling => s::SECTION_SCHEDULING,
            SettingsSection::Bandwidth => s::SECTION_BANDWIDTH,
            SettingsSection::Notifications => s::SECTION_NOTIFICATIONS,
            SettingsSection::Security => s::SECTION_SECURITY,
            SettingsSection::Kopia => s::SECTION_KOPIA,
            SettingsSection::Remote => s::SECTION_REMOTE,
            SettingsSection::Advanced => s::SECTION_ADVANCED,
            SettingsSection::Reset => s::SECTION_RESET,
        }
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
    /// The five-tab editor. `None` is a job that no longer exists, which the
    /// editor renders as an error state rather than a blank screen.
    JobEditor(Uuid),
    Destinations,
    DestinationEditor(Uuid),
    /// A destination being created, not yet saved.
    NewDestination,
    /// The Google sign-in setup: eight steps, pushed over a destination that
    /// is being created or an account being signed in to again.
    GoogleSetup,
    Providers,
    ProviderEditor(Uuid),
    NewProvider,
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
    About,
}

impl Route {
    /// The rail item this route belongs to, so a pushed sub-screen keeps its
    /// section marked as current.
    pub fn section(&self) -> Section {
        match self {
            Route::Dashboard => Section::Dashboard,
            Route::Jobs | Route::JobDetail(_) | Route::JobEditor(_) | Route::Preview(_) => {
                Section::Jobs
            }
            Route::Destinations
            | Route::DestinationEditor(_)
            | Route::NewDestination
            | Route::GoogleSetup => Section::Destinations,
            Route::Providers | Route::ProviderEditor(_) | Route::NewProvider => Section::Providers,
            Route::Git => Section::Git,
            Route::Credentials => Section::Credentials,
            Route::Restore => Section::Restore,
            Route::Activity | Route::RunDetail(_) => Section::Activity,
            Route::Settings(_) | Route::ThemeEditor => Section::Settings,
            Route::About => Section::About,
        }
    }

    /// True for the pushed screens, which show a breadcrumb and a back button.
    pub fn is_sub_screen(&self) -> bool {
        matches!(
            self,
            Route::JobDetail(_)
                | Route::JobEditor(_)
                | Route::DestinationEditor(_)
                | Route::NewDestination
                | Route::GoogleSetup
                | Route::ProviderEditor(_)
                | Route::NewProvider
                | Route::RunDetail(_)
                | Route::Preview(_)
                | Route::ThemeEditor
        )
    }

    /// Where the back button goes.
    pub fn parent(&self) -> Route {
        match self {
            // Two levels down: back is the page it was opened from, not the
            // first page of Settings.
            Route::ThemeEditor => Route::Settings(SettingsSection::Appearance),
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
            Route::Destinations,
            Route::DestinationEditor(super::fixtures::DEST_LOCAL),
            Route::DestinationEditor(super::fixtures::DEST_S3),
            Route::DestinationEditor(super::fixtures::DEST_MIRROR),
            Route::DestinationEditor(super::fixtures::DEST_ONEDRIVE),
            Route::DestinationEditor(Uuid::nil()),
            Route::NewDestination,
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
            Route::About,
            // With no theme open: the editor's own "nothing is open" state.
            Route::ThemeEditor,
        ];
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
}

impl Nav {
    pub fn new() -> Nav {
        Nav { current: Route::Dashboard, history: Vec::new() }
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
        self.current = route;
    }

    /// Back to the previous screen, or to this one's parent when there is no
    /// history — never to nothing.
    pub fn back(&mut self) {
        match self.history.pop() {
            Some(previous) => self.current = previous,
            None => self.current = self.current.parent(),
        }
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
    fn the_rail_is_ten_items_in_the_documented_order() {
        assert_eq!(Section::ALL.len(), 10);
        assert_eq!(Section::ALL[0], Section::Dashboard);
        assert_eq!(Section::ALL[8], Section::Settings);
        assert_eq!(Section::ALL[9], Section::About);
        assert!(Section::Settings.gap_before());
        assert!(Section::About.shortcut().is_none());
    }

    /// Every rail item is reachable by keyboard except About, and no two
    /// share a key — an accelerator that opens the wrong page is worse than
    /// none, and adding a section is exactly when that happens.
    #[test]
    fn each_section_has_its_own_accelerator() {
        let mut seen: Vec<egui::Key> = Vec::new();
        for section in Section::ALL {
            let Some(key) = section.shortcut() else {
                assert_eq!(section, Section::About, "{section:?} has no shortcut");
                continue;
            };
            assert!(!seen.contains(&key), "{section:?} reuses a key");
            seen.push(key);
        }
        assert_eq!(seen.len(), Section::ALL.len() - 1);
    }

    /// Every section leads somewhere, and the route it leads to reports the
    /// section it came from. A mismatch leaves the rail highlighting one page
    /// while another is on screen.
    #[test]
    fn every_section_round_trips_through_its_route() {
        for section in Section::ALL {
            assert_eq!(section.route().section(), section, "{section:?}");
            assert!(!section.title().is_empty(), "{section:?}");
        }
    }

    #[test]
    fn sub_screens_keep_their_section_selected() {
        assert_eq!(Route::JobEditor(Uuid::nil()).section(), Section::Jobs);
        assert_eq!(Route::RunDetail(Uuid::nil()).section(), Section::Activity);
        assert_eq!(Route::NewProvider.section(), Section::Providers);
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
