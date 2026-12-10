//! Compose projects, reconstructed from what compose leaves on containers.
//!
//! # Why labels and not the YAML
//!
//! `docker compose up` writes everything it knew onto each container it
//! made: the project, the service, the folder it ran in, the files it read,
//! and which services this one waits for. That is enough to group
//! containers, to find the files worth backing up, and to stop and start
//! services in the right order — without parsing YAML, resolving `extends`,
//! or interpolating a `.env` the way compose would. The engine is the source
//! of truth about what is running; the files are only what somebody intended.
//!
//! # What cannot be known this way
//!
//! A project that has been taken *down* has no containers, so it has no
//! labels to read. Its name survives on its volumes and networks; its files
//! and folder do not. That is a real limit and the screens should say so
//! instead of showing an empty list as if nothing had ever been there.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::types::ContainerSummary;

const PROJECT: &str = "com.docker.compose.project";
const SERVICE: &str = "com.docker.compose.service";
const WORKING_DIR: &str = "com.docker.compose.project.working_dir";
const CONFIG_FILES: &str = "com.docker.compose.project.config_files";
const ENVIRONMENT_FILE: &str = "com.docker.compose.project.environment_file";
const DEPENDS_ON: &str = "com.docker.compose.depends_on";
const CONTAINER_NUMBER: &str = "com.docker.compose.container-number";
const ONEOFF: &str = "com.docker.compose.oneoff";

/// What compose wrote on one container.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposeLabels {
    pub project: String,
    pub service: String,
    /// 1 for the first replica of a service. Zero when compose did not say.
    #[serde(default)]
    pub number: u32,
    /// The folder `docker compose` was run in, **as that process saw it**: a
    /// Windows path when it was run from Windows, a Linux path when it was
    /// run inside a distribution.
    #[serde(default)]
    pub working_dir: Option<String>,
    /// The compose files, in the order compose merged them.
    #[serde(default)]
    pub config_files: Vec<String>,
    #[serde(default)]
    pub environment_files: Vec<String>,
    /// The *services* this one waits for.
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// A `docker compose run` container: not part of the project's steady
    /// state, and not something `up` would recreate.
    #[serde(default)]
    pub oneoff: bool,
}

impl ComposeLabels {
    /// Read them from a container's labels. `None` when it is not compose's.
    pub fn from_labels(labels: &BTreeMap<String, String>) -> Option<ComposeLabels> {
        let project = labels.get(PROJECT)?.trim();
        if project.is_empty() {
            return None;
        }
        let list = |key: &str| -> Vec<String> {
            labels
                .get(key)
                .map(|v| {
                    v.split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default()
        };
        Some(ComposeLabels {
            project: project.to_string(),
            service: labels.get(SERVICE).map(|s| s.trim().to_string()).unwrap_or_default(),
            number: labels.get(CONTAINER_NUMBER).and_then(|n| n.trim().parse().ok()).unwrap_or(0),
            working_dir: labels
                .get(WORKING_DIR)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            config_files: list(CONFIG_FILES),
            environment_files: list(ENVIRONMENT_FILE),
            depends_on: labels.get(DEPENDS_ON).map(|v| parse_depends_on(v)).unwrap_or_default(),
            oneoff: labels.get(ONEOFF).is_some_and(|v| v.trim().eq_ignore_ascii_case("true")),
        })
    }

    /// What identifies this container across recreations.
    ///
    /// Not its id, which changes on every `compose up`, and not quite its
    /// name, which compose derives and the user can override. The project,
    /// the service and the replica number are what stay the same.
    pub fn identity(&self) -> String {
        if self.number > 1 {
            format!("{}/{}#{}", self.project, self.service, self.number)
        } else {
            format!("{}/{}", self.project, self.service)
        }
    }
}

/// `service:condition:restart,service2:condition:restart` → the service
/// names.
///
/// The condition (`service_started`, `service_healthy`) and the restart flag
/// are not used: here a dependency is an ordering edge and nothing more.
/// Older compose versions wrote bare names, which this also accepts.
fn parse_depends_on(value: &str) -> Vec<String> {
    let mut names: Vec<String> = value
        .split(',')
        .filter_map(|entry| entry.split(':').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    names.sort();
    names.dedup();
    names
}

/// One compose project, as far as its containers describe it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposeProject {
    pub name: String,
    pub working_dir: Option<String>,
    pub config_files: Vec<String>,
    pub environment_files: Vec<String>,
    /// Service name → the ids of its containers, each list sorted.
    pub services: BTreeMap<String, Vec<String>>,
    /// The distribution the engine reported for these containers, when it
    /// did. A hint for finding files that live inside WSL.
    pub engine_distro: Option<String>,
}

/// Group a container list into projects, sorted by name.
///
/// When containers of one project disagree about the files — a service
/// recreated later from a changed command line — the **newest** container's
/// word is taken, as the nearest thing to what `up` would do today.
pub fn projects(containers: &[ContainerSummary]) -> Vec<ComposeProject> {
    let mut by_name: BTreeMap<String, (i64, ComposeProject)> = BTreeMap::new();
    for container in containers {
        let Some(labels) = container.compose() else {
            continue;
        };
        let entry = by_name.entry(labels.project.clone()).or_insert_with(|| {
            (
                i64::MIN,
                ComposeProject {
                    name: labels.project.clone(),
                    working_dir: None,
                    config_files: Vec::new(),
                    environment_files: Vec::new(),
                    services: BTreeMap::new(),
                    engine_distro: None,
                },
            )
        });
        if !labels.oneoff {
            entry.1.services.entry(labels.service.clone()).or_default().push(container.id.clone());
        }
        if container.created > entry.0
            || (container.created == entry.0 && entry.1.working_dir.is_none())
        {
            entry.0 = container.created;
            entry.1.working_dir = labels.working_dir.clone();
            entry.1.config_files = labels.config_files.clone();
            entry.1.environment_files = labels.environment_files.clone();
            entry.1.engine_distro = container.engine_distro.clone();
        }
    }
    by_name
        .into_values()
        .map(|(_, mut project)| {
            for ids in project.services.values_mut() {
                ids.sort();
            }
            project
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn container(id: &str, created: i64, pairs: &[(&str, &str)]) -> ContainerSummary {
        ContainerSummary {
            id: id.into(),
            names: vec![format!("/{id}")],
            created,
            labels: labels(pairs),
            ..ContainerSummary::default()
        }
    }

    /// The label set compose 2.40 writes, with the values' shapes as seen on
    /// a real project started from Windows.
    #[test]
    fn everything_compose_wrote_on_a_container_is_read() {
        let read = ComposeLabels::from_labels(&labels(&[
            (PROJECT, "shop"),
            (SERVICE, "web"),
            (WORKING_DIR, r"C:\work\shop"),
            (CONFIG_FILES, r"C:\work\shop\compose.yaml,C:\work\shop\compose.override.yaml"),
            (ENVIRONMENT_FILE, r"C:\work\shop\.env.local"),
            (DEPENDS_ON, "db:service_healthy:false,cache:service_started:true"),
            (CONTAINER_NUMBER, "1"),
            (ONEOFF, "False"),
            ("com.docker.compose.config-hash", "0f0f"),
            ("com.docker.compose.version", "2.40.3"),
        ]))
        .expect("a compose container");

        assert_eq!(read.project, "shop");
        assert_eq!(read.service, "web");
        assert_eq!(read.number, 1);
        assert_eq!(read.working_dir.as_deref(), Some(r"C:\work\shop"));
        assert_eq!(read.config_files.len(), 2, "comma-separated, in merge order");
        assert_eq!(read.config_files[1], r"C:\work\shop\compose.override.yaml");
        assert_eq!(read.environment_files, vec![r"C:\work\shop\.env.local".to_string()]);
        assert_eq!(read.depends_on, vec!["cache".to_string(), "db".to_string()]);
        assert!(!read.oneoff);
        assert_eq!(read.identity(), "shop/web");
    }

    #[test]
    fn a_container_compose_did_not_make_has_no_project() {
        assert_eq!(ComposeLabels::from_labels(&labels(&[("maintainer", "someone")])), None);
        assert_eq!(ComposeLabels::from_labels(&labels(&[(PROJECT, "  ")])), None);
        assert_eq!(ComposeLabels::from_labels(&BTreeMap::new()), None);
    }

    /// Older compose wrote bare service names.
    #[test]
    fn depends_on_is_read_in_both_the_old_and_the_new_form() {
        assert_eq!(parse_depends_on("db,cache"), vec!["cache".to_string(), "db".to_string()]);
        assert_eq!(parse_depends_on("db:service_started:false"), vec!["db".to_string()]);
        assert_eq!(parse_depends_on(""), Vec::<String>::new());
        assert_eq!(parse_depends_on("db:x:y, db:x:y ,"), vec!["db".to_string()]);
    }

    /// A second replica is a different container with the same service.
    #[test]
    fn replicas_of_one_service_have_different_identities() {
        let second = ComposeLabels {
            project: "shop".into(),
            service: "worker".into(),
            number: 2,
            ..ComposeLabels::default()
        };
        assert_eq!(second.identity(), "shop/worker#2");
    }

    #[test]
    fn containers_are_grouped_into_projects_and_services() {
        let list = vec![
            container("c-web", 300, &[(PROJECT, "shop"), (SERVICE, "web"), (WORKING_DIR, "/new")]),
            container("c-db", 100, &[(PROJECT, "shop"), (SERVICE, "db"), (WORKING_DIR, "/old")]),
            container("c-worker-2", 200, &[(PROJECT, "shop"), (SERVICE, "worker")]),
            container("c-worker-1", 200, &[(PROJECT, "shop"), (SERVICE, "worker")]),
            container("c-blog", 50, &[(PROJECT, "blog"), (SERVICE, "app")]),
            container("c-plain", 10, &[]),
            container(
                "c-run",
                400,
                &[(PROJECT, "shop"), (SERVICE, "web"), (ONEOFF, "True"), (WORKING_DIR, "/oneoff")],
            ),
        ];
        let found = projects(&list);
        assert_eq!(found.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), vec!["blog", "shop"]);

        let shop = &found[1];
        assert_eq!(
            shop.services.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["db", "web", "worker"]
        );
        assert_eq!(
            shop.services["worker"],
            vec!["c-worker-1".to_string(), "c-worker-2".to_string()]
        );
        assert_eq!(
            shop.services["web"],
            vec!["c-web".to_string()],
            "a `compose run` container is not a member of the service"
        );
        // The newest container's word on where the project lives — and a
        // one-off run is a container too, with as good a claim.
        assert_eq!(shop.working_dir.as_deref(), Some("/oneoff"));
    }

    /// The same list in another order gives the same projects.
    #[test]
    fn grouping_does_not_depend_on_the_order_the_engine_listed_them() {
        let mut list = vec![
            container("a", 1, &[(PROJECT, "p"), (SERVICE, "s"), (WORKING_DIR, "/one")]),
            container("b", 2, &[(PROJECT, "p"), (SERVICE, "s"), (WORKING_DIR, "/two")]),
            container("c", 3, &[(PROJECT, "p"), (SERVICE, "t"), (WORKING_DIR, "/three")]),
        ];
        let forward = projects(&list);
        list.reverse();
        assert_eq!(forward, projects(&list));
        assert_eq!(forward[0].working_dir.as_deref(), Some("/three"));
    }
}
