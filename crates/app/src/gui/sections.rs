//! What the grouped sidebar shows, and what the window remembers about it.
//!
//! Three things live here, none of which draws anything:
//!
//! * [`Found`] — what was found on this machine that the CONTAINERS and WSL
//!   groups, the engine card, the status bar and Settings › Containers & WSL
//!   describe: a Docker engine and its contexts, WSL and its distributions.
//!   It is a view-model and nothing more. **The window does not look for
//!   engines itself**: an engine that is switched off blocks on its pipe for
//!   seconds, and the interface thread must never be the one waiting. The
//!   daemon looks, [`engines::Engines`](super::engines::Engines) keeps what
//!   it said, and this is made from that
//!   ([`Engines::found`](super::engines::Engines::found)). Until the daemon
//!   has answered, [`Found::default`] is "nothing was found", which under
//!   the `Auto` setting hides both groups.
//! * [`Prefs`] — the per-user choices: which groups are folded, whether the
//!   sidebar was forced open or shut, whether the two optional groups are
//!   shown `Auto`, `Always` or `Never`, and the defaults of the Containers &
//!   WSL page. Kept in `window.json` beside `appearance.json`, in the user's
//!   own configuration directory and never the machine-wide one — see
//!   [`appearance::home_for`](super::appearance::home_for).
//! * [`sidebar`] — the rows and headers the sidebar draws, computed from the
//!   two above so that the visibility rules of `SECTIONS_SPEC.md` §2.5 can be
//!   tested without laying out a frame, and identically on every platform.

// The interface is a library-shaped tree inside a binary crate. Its components,
// view models and fixtures are also compiled by `crates/app/tests/gui_app.rs`
// as a separate crate, so items that are used and tested there look unused from
// the binary's side. The allow is scoped to this module rather than the crate.
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::copy_sections as words;
use super::nav::{ContainersPage, Group, Section, WslPage};

/// Whether this build has a WSL group at all. Windows only: on Linux and
/// macOS the group, its settings card, its status segment and its half of the
/// engine card do not exist, whatever the preference file says.
pub const WSL_PLATFORM: bool = cfg!(windows);

// ---------------------------------------------------------------------------
// What was found
// ---------------------------------------------------------------------------

/// Whether an engine answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineState {
    Running,
    /// Installed and selected, but nothing answers at its endpoint.
    NotRunning,
    /// Something answers and refuses this account.
    PermissionDenied,
}

/// One Docker context, as `docker context ls` would list it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerContext {
    pub name: String,
    pub endpoint: String,
    pub state: EngineState,
    /// Containers on it, when it is running.
    pub containers: u32,
}

/// The Docker engine the window is looking at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerView {
    /// The product, as the machine reports it: "Docker Desktop", "Podman".
    /// Plain text; no mark of any engine is ever drawn.
    pub engine: String,
    /// The current context.
    pub context: String,
    pub endpoint: String,
    pub state: EngineState,
    /// The numbers below have been counted. `false` between an engine being
    /// found and its first listing arriving, when they are all zero and
    /// none of them means "none".
    pub counted: bool,
    pub running: u32,
    pub containers: u32,
    pub compose: u32,
    pub images: u32,
    pub volumes: u32,
    pub networks: u32,
    /// Snapshots of containers. Known whether or not the engine is running:
    /// they are in the repository, not in the engine. Nothing counts them
    /// yet — backing containers up is not built — so this is zero and the
    /// sidebar has no Snapshots row to show it on.
    pub snapshots: u32,
    /// superbackup knows how to start this engine. It does not, for any
    /// engine: the daemon offers no such thing.
    pub can_start: bool,
    /// Every context on this machine, the current one included.
    pub contexts: Vec<DockerContext>,
}

impl DockerView {
    pub fn is_running(&self) -> bool {
        self.state == EngineState::Running
    }

    /// The count beside a Containers row, or nothing while the engine is off
    /// or has not been listed yet: a stale number is worse than none, and so
    /// is a zero that only means "not counted".
    pub fn count(&self, page: ContainersPage) -> Option<u32> {
        if page == ContainersPage::Snapshots {
            return Some(self.snapshots);
        }
        if !self.is_running() || !self.counted {
            return None;
        }
        Some(match page {
            ContainersPage::Containers => self.containers,
            ContainersPage::Compose => self.compose,
            ContainersPage::Images => self.images,
            ContainersPage::Volumes => self.volumes,
            ContainersPage::Networks => self.networks,
            ContainersPage::Snapshots => self.snapshots,
        })
    }
}

/// WSL on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WslView {
    /// The WSL version: 1 or 2.
    pub version: u32,
    pub running: u32,
    pub distributions: u32,
    pub snapshots: u32,
    /// Utility distributions other software set up, which are never backed
    /// up: `docker-desktop`, `rancher-desktop`.
    pub managed: Vec<String>,
}

/// The staging folder's drive, and the largest thing that has to fit on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagingView {
    pub largest_bytes: u64,
    pub largest_name: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
    /// The drive or mount, as shown: `D:`.
    pub drive: String,
}

impl StagingView {
    pub fn has_room(&self) -> bool {
        self.free_bytes >= self.largest_bytes
    }
}

/// Everything the optional groups are drawn from. The default is "nothing was
/// found", which is also what the window has before anything has looked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub docker: Option<DockerView>,
    pub wsl: Option<WslView>,
    pub staging: Option<StagingView>,
}

// ---------------------------------------------------------------------------
// What is remembered
// ---------------------------------------------------------------------------

/// `Auto · Always · Never`, for a group that may not apply to this machine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    /// Shown when the thing it is about was found.
    #[default]
    Auto,
    Always,
    Never,
}

impl Visibility {
    pub const ALL: [Visibility; 3] = [Visibility::Auto, Visibility::Always, Visibility::Never];

    pub fn shows(self, found: bool) -> bool {
        match self {
            Visibility::Auto => found,
            Visibility::Always => true,
            Visibility::Never => false,
        }
    }
}

/// What happens to a container while its volumes are copied.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Consistency {
    /// Stop it. The safe one, and the default.
    #[default]
    Stop,
    Pause,
    /// Copy while it runs: may be inconsistent.
    Live,
}

impl Consistency {
    pub const ALL: [Consistency; 3] = [Consistency::Stop, Consistency::Pause, Consistency::Live];
}

/// How an image is kept in a backup.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageKeep {
    #[default]
    Reference,
    Full,
}

/// What a scheduled whole-distribution backup does when the distribution is
/// in use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WslInUse {
    #[default]
    WaitThenSkip,
    StopAnyway,
    Skip,
}

impl WslInUse {
    pub const ALL: [WslInUse; 3] = [WslInUse::WaitThenSkip, WslInUse::StopAnyway, WslInUse::Skip];
}

/// The seconds a container is given to stop: the four the page offers.
pub const STOP_TIMEOUTS: [u32; 4] = [10, 30, 60, 300];

/// The defaults of Settings › Containers & WSL.
///
/// They are the user's choices about jobs that do not exist yet, kept with
/// the window's other choices until the daemon has somewhere to hold them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContainerPrefs {
    /// Follow whatever `docker context use` last chose.
    pub follow_context: bool,
    /// The context to use when not following.
    pub context: Option<String>,
    pub consistency: Consistency,
    pub stop_databases: bool,
    pub stop_timeout_seconds: u32,
    pub images: ImageKeep,
    pub wsl_skip_managed: bool,
    pub wsl_in_use: WslInUse,
    pub wsl_restart: bool,
    pub staging_dir: Option<PathBuf>,
    pub staging_delete: bool,
}

impl Default for ContainerPrefs {
    fn default() -> ContainerPrefs {
        ContainerPrefs {
            follow_context: true,
            context: None,
            consistency: Consistency::Stop,
            stop_databases: true,
            stop_timeout_seconds: 30,
            images: ImageKeep::Reference,
            wsl_skip_managed: true,
            wsl_in_use: WslInUse::WaitThenSkip,
            wsl_restart: true,
            staging_dir: None,
            staging_delete: true,
        }
    }
}

/// What the window remembers about its own sections.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    /// The keys of the folded groups ([`Group::key`]).
    pub folded: Vec<String>,
    /// `Some(true)`: the sidebar was collapsed to icons by hand.
    /// `Some(false)`: it was opened by hand. `None`: it follows the window's
    /// width.
    pub sidebar_collapsed: Option<bool>,
    pub show_containers: Visibility,
    pub show_wsl: Visibility,
    pub containers: ContainerPrefs,
}

impl Prefs {
    pub fn is_folded(&self, group: Group) -> bool {
        self.folded.iter().any(|k| k == group.key())
    }

    pub fn set_folded(&mut self, group: Group, folded: bool) {
        self.folded.retain(|k| k != group.key());
        if folded {
            self.folded.push(group.key().to_string());
        }
    }

    /// The same preferences with everything somewhere sensible. The file is
    /// the user's to edit, and a hand-mangled one must cost a folded group,
    /// not the sidebar.
    pub fn sanitised(mut self) -> Prefs {
        let known: Vec<&str> = Group::ALL.iter().map(|g| g.key()).collect();
        self.folded.retain(|k| known.contains(&k.as_str()));
        self.folded.dedup();
        if !STOP_TIMEOUTS.contains(&self.containers.stop_timeout_seconds) {
            self.containers.stop_timeout_seconds = 30;
        }
        if self.containers.context.as_ref().is_some_and(|c| c.len() > 200 || c.contains('\0')) {
            self.containers.context = None;
        }
        self
    }
}

pub const FILE_NAME: &str = "window.json";

/// The largest `window.json` that will be read. It is a dozen values.
const MAX_BYTES: u64 = 64 * 1024;

/// Read the preferences. Anything wrong with the file is the defaults.
pub fn load(home: &Path) -> Prefs {
    let file = home.join(FILE_NAME);
    match std::fs::metadata(&file) {
        Ok(meta) if meta.len() <= MAX_BYTES => {}
        _ => return Prefs::default(),
    }
    std::fs::read(&file)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Prefs>(&bytes).ok())
        .unwrap_or_default()
        .sanitised()
}

pub fn save(home: &Path, prefs: &Prefs) -> superbackup_core::error::Result<()> {
    let mut bytes = serde_json::to_vec_pretty(prefs).unwrap_or_default();
    bytes.push(b'\n');
    superbackup_core::paths::write_atomic(&home.join(FILE_NAME), &bytes)
}

/// The preferences and where they are kept.
///
/// A window that was not told its paths — a test, the screenshot harness —
/// has a store with no home: it remembers for as long as it is open and
/// reads and writes nothing.
#[derive(Debug, Clone, Default)]
pub struct Store {
    pub prefs: Prefs,
    saved: Prefs,
    home: Option<PathBuf>,
}

impl Store {
    pub fn unsaved() -> Store {
        Store::default()
    }

    pub fn open_at(home: PathBuf) -> Store {
        let prefs = load(&home);
        Store { saved: prefs.clone(), prefs, home: Some(home) }
    }

    /// Write the preferences if they have changed since they were last
    /// written. Called once a frame; a failure to write is not worth a
    /// message — the choice still holds for this sitting — and is retried the
    /// next time something changes.
    pub fn persist(&mut self) {
        if self.prefs == self.saved {
            return;
        }
        self.saved = self.prefs.clone();
        if let Some(home) = &self.home {
            let _ = save(home, &self.prefs);
        }
    }
}

// ---------------------------------------------------------------------------
// The sidebar, as data
// ---------------------------------------------------------------------------

/// What the lists outside the optional groups hold.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub jobs: usize,
    pub destinations: usize,
    /// A destination's last test failed, or a provider's did.
    pub destinations_attention: bool,
    /// There are failures in the log that nobody has looked at.
    pub activity_attention: bool,
    /// Repositories found by the last scan, once there has been one.
    pub git: Option<usize>,
}

/// What sits at the right-hand end of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trailing {
    Nothing,
    Count(u32),
    /// A 6px dot in the danger colour: something here needs looking at.
    Dot,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub section: Section,
    pub trailing: Trailing,
}

impl Row {
    /// What the collapsed sidebar says in place of the label and the count:
    /// `Volumes · 10`.
    pub fn tooltip(&self) -> String {
        match self.trailing {
            Trailing::Count(n) => words::nav::tooltip_count(self.section.title(), n),
            Trailing::Dot => words::nav::tooltip_attention(self.section.title()),
            Trailing::Nothing => self.section.title().to_string(),
        }
    }
}

/// The chip on the CONTAINERS header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chip {
    /// The Docker context's name.
    Context(String),
    /// The engine is not answering.
    Off,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub group: Group,
    pub folded: bool,
    pub chip: Option<Chip>,
    /// Folded, with a dot inside it or its engine off: the header carries the
    /// dot so that folding a group cannot hide a problem.
    pub attention: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Header(Header),
    Row(Row),
}

/// The scrolling part of the sidebar — Dashboard, then each shown group —
/// and the one row pinned under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sidebar {
    pub entries: Vec<Entry>,
    pub settings: Row,
}

impl Sidebar {
    pub fn rows(&self) -> impl Iterator<Item = &Row> {
        self.entries.iter().filter_map(|e| match e {
            Entry::Row(row) => Some(row),
            Entry::Header(_) => None,
        })
    }

    pub fn header(&self, group: Group) -> Option<&Header> {
        self.entries.iter().find_map(|e| match e {
            Entry::Header(h) if h.group == group => Some(h),
            _ => None,
        })
    }

    pub fn shows(&self, section: Section) -> bool {
        section == Section::Settings || self.rows().any(|r| r.section == section)
    }
}

/// Whether a group is in the sidebar at all (`SECTIONS_SPEC.md` §2.5).
///
/// `wsl_platform` is [`WSL_PLATFORM`] in the window; it is a parameter so the
/// rule can be tested for all three platforms on any one of them.
pub fn group_shown(group: Group, prefs: &Prefs, found: &Found, wsl_platform: bool) -> bool {
    match group {
        Group::Backup | Group::Developer => true,
        Group::Containers => prefs.show_containers.shows(found.docker.is_some()),
        Group::Wsl => wsl_platform && prefs.show_wsl.shows(found.wsl.is_some()),
    }
}

/// The context name on the chip, elided at fourteen characters.
pub fn chip_text(context: &str) -> String {
    const MAX: usize = 14;
    if context.chars().count() <= MAX {
        context.to_string()
    } else {
        let head: String = context.chars().take(MAX - 1).collect();
        format!("{head}…")
    }
}

fn trailing_for(section: Section, counts: &Counts, found: &Found) -> Trailing {
    let count = |n: usize| Trailing::Count(u32::try_from(n).unwrap_or(u32::MAX));
    match section {
        Section::Jobs => count(counts.jobs),
        Section::Destinations if counts.destinations_attention => Trailing::Dot,
        Section::Destinations => count(counts.destinations),
        Section::Activity if counts.activity_attention => Trailing::Dot,
        Section::Git => counts.git.map(count).unwrap_or(Trailing::Nothing),
        Section::Containers(page) => found
            .docker
            .as_ref()
            .and_then(|d| d.count(page))
            .map(Trailing::Count)
            .unwrap_or(Trailing::Nothing),
        Section::Wsl(page) => found
            .wsl
            .as_ref()
            .map(|w| match page {
                WslPage::Distributions => Trailing::Count(w.distributions),
                WslPage::Snapshots => Trailing::Count(w.snapshots),
            })
            .unwrap_or(Trailing::Nothing),
        // Not lists of things the user owns: no count.
        Section::Dashboard
        | Section::Restore
        | Section::Activity
        | Section::Credentials
        | Section::Settings => Trailing::Nothing,
    }
}

/// The sidebar for this state of the machine and these preferences.
pub fn sidebar(prefs: &Prefs, found: &Found, counts: &Counts, wsl_platform: bool) -> Sidebar {
    let row = |section| Row { section, trailing: trailing_for(section, counts, found) };
    let mut entries = vec![Entry::Row(row(Section::Dashboard))];
    for group in Group::ALL {
        if !group_shown(group, prefs, found, wsl_platform) {
            continue;
        }
        let rows: Vec<Row> = group.sections().into_iter().map(row).collect();
        let folded = prefs.is_folded(group);
        let engine_off =
            group == Group::Containers && found.docker.as_ref().is_some_and(|d| !d.is_running());
        let chip = match (group, &found.docker) {
            (Group::Containers, Some(docker)) if docker.is_running() => {
                Some(Chip::Context(chip_text(&docker.context)))
            }
            (Group::Containers, Some(_)) => Some(Chip::Off),
            _ => None,
        };
        let attention = folded && (engine_off || rows.iter().any(|r| r.trailing == Trailing::Dot));
        entries.push(Entry::Header(Header { group, folded, chip, attention }));
        if !folded {
            entries.extend(rows.into_iter().map(Entry::Row));
        }
    }
    Sidebar { entries, settings: row(Section::Settings) }
}

/// How the machinery is, for the one dot the collapsed sidebar has room for:
/// the worse of Docker and WSL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineHealth {
    Good,
    Bad,
    /// A group is shown and there is nothing behind it.
    Nothing,
}

/// The engine card's two halves, each present only when its group is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineCard {
    /// `Some(None)`: the Containers group is shown and no engine was found.
    pub docker: Option<Option<DockerView>>,
    pub wsl: Option<Option<WslView>>,
}

impl EngineCard {
    pub fn health(&self) -> EngineHealth {
        let docker = self.docker.as_ref().map(|d| match d {
            Some(view) if view.is_running() => EngineHealth::Good,
            Some(_) => EngineHealth::Bad,
            None => EngineHealth::Nothing,
        });
        let wsl = self.wsl.as_ref().map(|w| match w {
            Some(_) => EngineHealth::Good,
            None => EngineHealth::Nothing,
        });
        let both = [docker, wsl];
        if both.contains(&Some(EngineHealth::Bad)) {
            EngineHealth::Bad
        } else if both.contains(&Some(EngineHealth::Good)) {
            EngineHealth::Good
        } else {
            EngineHealth::Nothing
        }
    }

    /// The card as one line, for the collapsed sidebar's tooltip.
    pub fn summary(&self) -> String {
        self.summary_for(false)
    }

    /// The same, where finding no engine may only mean that the daemon is a
    /// service account that cannot see the person's: then it does not say
    /// that there is none.
    pub fn summary_for(&self, service_account: bool) -> String {
        let mut parts = Vec::new();
        match &self.docker {
            Some(Some(d)) if d.is_running() && !d.counted => {
                parts.push(words::engine::tooltip_docker_reading(&d.context))
            }
            Some(Some(d)) if d.is_running() => {
                parts.push(words::engine::tooltip_docker(&d.context, d.running, d.containers))
            }
            Some(Some(d)) if d.state == EngineState::PermissionDenied => {
                parts.push(words::engine::status_docker_refused(&d.context))
            }
            Some(Some(d)) => parts.push(words::engine::tooltip_docker_off(&d.context)),
            Some(None) if service_account => parts.push(words::engine::UNSEEN.to_string()),
            Some(None) => parts.push(words::engine::NO_ENGINE.to_string()),
            None => {}
        }
        match &self.wsl {
            Some(Some(w)) => parts.push(words::engine::tooltip_wsl(w.running, w.distributions)),
            Some(None) => parts.push(words::engine::NO_WSL.to_string()),
            None => {}
        }
        parts.join(" · ")
    }
}

/// The card at the foot of the sidebar, or none when neither group is shown.
pub fn engine_card(prefs: &Prefs, found: &Found, wsl_platform: bool) -> Option<EngineCard> {
    let docker =
        group_shown(Group::Containers, prefs, found, wsl_platform).then(|| found.docker.clone());
    let wsl = group_shown(Group::Wsl, prefs, found, wsl_platform).then(|| found.wsl.clone());
    (docker.is_some() || wsl.is_some()).then_some(EngineCard { docker, wsl })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::fixtures;

    fn sections(sidebar: &Sidebar) -> Vec<Section> {
        sidebar.rows().map(|r| r.section).collect()
    }

    /// A machine with no engine and no WSL sees the application it had, plus
    /// group headers: Dashboard, BACKUP, DEVELOPER, Settings.
    #[test]
    fn with_nothing_found_the_optional_groups_are_absent() {
        let side = sidebar(&Prefs::default(), &Found::default(), &Counts::default(), true);
        assert_eq!(
            sections(&side),
            [
                Section::Dashboard,
                Section::Jobs,
                Section::Destinations,
                Section::Restore,
                Section::Activity,
                Section::Git,
                Section::Credentials,
            ]
        );
        assert!(side.header(Group::Containers).is_none());
        assert!(side.header(Group::Wsl).is_none());
        assert!(engine_card(&Prefs::default(), &Found::default(), true).is_none());
    }

    #[test]
    fn an_engine_that_was_found_shows_its_group_with_counts_and_a_context_chip() {
        let side = sidebar(&Prefs::default(), &fixtures::found(), &Counts::default(), true);
        let header = side.header(Group::Containers).expect("the group");
        assert_eq!(header.chip, Some(Chip::Context("desktop-linux".into())));
        let counts: Vec<Trailing> = side
            .rows()
            .filter(|r| matches!(r.section, Section::Containers(_)))
            .map(|r| r.trailing)
            .collect();
        assert_eq!(
            counts,
            [6, 1, 10, 10, 4].map(Trailing::Count),
            "Containers, Compose, Images, Volumes, Networks"
        );
        assert_eq!(sections(&side).len(), 13, "every row but Settings");
    }

    /// Installed but off does not hide the group: its rows stay, their
    /// counts go, and the header says `off`.
    #[test]
    fn an_engine_that_is_off_keeps_its_group_and_loses_its_counts() {
        let side =
            sidebar(&Prefs::default(), &fixtures::found_engine_off(), &Counts::default(), true);
        assert_eq!(side.header(Group::Containers).expect("the group").chip, Some(Chip::Off));
        for row in side.rows() {
            if let Section::Containers(_) = row.section {
                assert_eq!(row.trailing, Trailing::Nothing);
            }
        }
    }

    #[test]
    fn always_and_never_override_what_was_found() {
        let mut prefs = Prefs { show_containers: Visibility::Never, ..Prefs::default() };
        assert!(!group_shown(Group::Containers, &prefs, &fixtures::found(), true));
        prefs.show_containers = Visibility::Always;
        assert!(group_shown(Group::Containers, &prefs, &Found::default(), true));
        // Shown with nothing behind it: rows without counts, no chip, and a
        // card half that says nothing was found.
        let side = sidebar(&prefs, &Found::default(), &Counts::default(), true);
        assert_eq!(side.header(Group::Containers).expect("the group").chip, None);
        let card = engine_card(&prefs, &Found::default(), true).expect("a card");
        assert_eq!(card.docker, Some(None));
        assert_eq!(card.health(), EngineHealth::Nothing);
    }

    /// WSL is a Windows feature. Elsewhere the group does not exist, whatever
    /// was "found" and whatever the preference file says.
    #[test]
    fn the_wsl_group_exists_only_on_windows() {
        let always = Prefs { show_wsl: Visibility::Always, ..Prefs::default() };
        for prefs in [Prefs::default(), always] {
            assert!(group_shown(Group::Wsl, &prefs, &fixtures::found(), true));
            assert!(!group_shown(Group::Wsl, &prefs, &fixtures::found(), false));
            let side = sidebar(&prefs, &fixtures::found(), &Counts::default(), false);
            assert!(!side.rows().any(|r| matches!(r.section, Section::Wsl(_))));
            let card = engine_card(&prefs, &fixtures::found(), false).expect("the Docker half");
            assert!(card.wsl.is_none());
        }
    }

    #[test]
    fn a_folded_group_keeps_its_header_and_drops_its_rows() {
        let mut prefs = Prefs::default();
        prefs.set_folded(Group::Developer, true);
        let side = sidebar(&prefs, &Found::default(), &Counts::default(), true);
        assert!(side.header(Group::Developer).expect("the header").folded);
        assert!(!side.shows(Section::Git));
        assert!(side.shows(Section::Jobs));
        prefs.set_folded(Group::Developer, false);
        assert!(sidebar(&prefs, &Found::default(), &Counts::default(), true).shows(Section::Git));
    }

    /// Folding a group must not hide a problem inside it.
    #[test]
    fn a_folded_group_with_a_dot_inside_shows_the_dot_on_its_header() {
        let mut prefs = Prefs::default();
        let counts = Counts { activity_attention: true, ..Counts::default() };
        let open = sidebar(&prefs, &Found::default(), &counts, true);
        assert!(!open.header(Group::Backup).expect("the header").attention);
        prefs.set_folded(Group::Backup, true);
        let folded = sidebar(&prefs, &Found::default(), &counts, true);
        assert!(folded.header(Group::Backup).expect("the header").attention);

        prefs.set_folded(Group::Containers, true);
        let off = sidebar(&prefs, &fixtures::found_engine_off(), &Counts::default(), true);
        assert!(off.header(Group::Containers).expect("the header").attention);
    }

    #[test]
    fn a_dot_replaces_the_count_and_lists_that_are_not_yours_have_neither() {
        let counts = Counts {
            jobs: 4,
            destinations: 2,
            destinations_attention: true,
            activity_attention: false,
            git: Some(3),
        };
        let side = sidebar(&Prefs::default(), &Found::default(), &counts, true);
        let trailing = |s| side.rows().find(|r| r.section == s).expect("the row").trailing;
        assert_eq!(trailing(Section::Jobs), Trailing::Count(4));
        assert_eq!(trailing(Section::Destinations), Trailing::Dot);
        assert_eq!(trailing(Section::Git), Trailing::Count(3));
        for none in [Section::Dashboard, Section::Restore, Section::Activity, Section::Credentials]
        {
            assert_eq!(trailing(none), Trailing::Nothing, "{none:?}");
        }
        assert_eq!(side.settings.trailing, Trailing::Nothing);
    }

    #[test]
    fn a_long_context_name_is_elided_on_the_chip() {
        assert_eq!(chip_text("desktop-linux"), "desktop-linux");
        assert_eq!(chip_text("rancher-desktop-moby"), "rancher-deskt…");
        assert_eq!(chip_text("rancher-desktop-moby").chars().count(), 14);
    }

    #[test]
    fn the_collapsed_dot_is_the_worse_of_the_two() {
        let card = engine_card(&Prefs::default(), &fixtures::found(), true).expect("a card");
        assert_eq!(card.health(), EngineHealth::Good);
        let off = engine_card(&Prefs::default(), &fixtures::found_engine_off(), true).expect("it");
        assert_eq!(off.health(), EngineHealth::Bad);
        assert!(off.summary().contains("not running"), "{}", off.summary());
    }

    struct Scratch(PathBuf);
    impl Scratch {
        fn new() -> Scratch {
            let dir = std::env::temp_dir().join(format!("sb-window-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("a temporary directory");
            Scratch(dir)
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn what_is_saved_is_what_is_loaded() {
        let dir = Scratch::new();
        let mut prefs = Prefs::default();
        prefs.set_folded(Group::Developer, true);
        prefs.sidebar_collapsed = Some(true);
        prefs.show_wsl = Visibility::Never;
        prefs.containers.consistency = Consistency::Pause;
        prefs.containers.stop_timeout_seconds = 300;
        save(&dir.0, &prefs).expect("saved");
        assert_eq!(load(&dir.0), prefs);
    }

    #[test]
    fn a_missing_or_mangled_file_is_the_defaults() {
        let dir = Scratch::new();
        assert_eq!(load(&dir.0), Prefs::default());
        std::fs::write(dir.0.join(FILE_NAME), b"{ not json").expect("written");
        assert_eq!(load(&dir.0), Prefs::default());
        // Unknown groups and impossible numbers are dropped, not obeyed.
        std::fs::write(
            dir.0.join(FILE_NAME),
            br#"{"folded":["developer","nonsense"],"containers":{"stop_timeout_seconds":7}}"#,
        )
        .expect("written");
        let loaded = load(&dir.0);
        assert_eq!(loaded.folded, ["developer"]);
        assert_eq!(loaded.containers.stop_timeout_seconds, 30);
    }

    /// A store with no home is what tests and the gallery get: it must never
    /// touch a disk, whatever is changed in it.
    #[test]
    fn a_store_with_no_home_writes_nothing() {
        let mut store = Store::unsaved();
        store.prefs.set_folded(Group::Backup, true);
        store.persist();
        assert!(store.prefs.is_folded(Group::Backup));
    }

    #[test]
    fn a_store_writes_only_when_something_changed() {
        let dir = Scratch::new();
        let mut store = Store::open_at(dir.0.clone());
        store.persist();
        assert!(!dir.0.join(FILE_NAME).exists(), "nothing changed, nothing written");
        store.prefs.set_folded(Group::Wsl, true);
        store.persist();
        assert!(Store::open_at(dir.0.clone()).prefs.is_folded(Group::Wsl));
    }
}
