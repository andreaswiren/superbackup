//! What a run stopped, written down before it stops it.
//!
//! # The promise this file exists to keep
//!
//! **Anything superbackup stopped or paused, it starts again** — if the
//! backup fails, if it is cancelled, if the daemon is killed, if the power
//! goes. A backup program that can leave somebody's database down overnight
//! because it crashed is worse than no backup program.
//!
//! The run's own clean-up covers the first two. For the last two there is
//! nothing left running to do any cleaning, so the *next* start of the daemon
//! has to know what was left down. This file is how it knows.
//!
//! # Before, not after
//!
//! An entry is written, flushed and synced **before** the request to stop.
//! The other order has a window — stopped, not yet recorded — in which a
//! crash loses the fact for good. This order's window is the harmless one:
//! recorded, not yet stopped, and recovery "starts" a container that was
//! never down, which the engine answers with a shrug (`304`).
//!
//! # Only what we changed
//!
//! A container that was already stopped when the run found it is never in
//! here, so it is never started by a recovery. And when the engine answers a
//! stop with "it already was" the caller clears the entry at once: somebody
//! else stopped it in between, and it is theirs to start.
//!
//! # A file that cannot be read is not an empty file
//!
//! If the journal is damaged, every line of it that still parses is
//! honoured, the damaged file is kept beside the journal under another name,
//! and the caller is told how many lines could not be read. Treating a
//! corrupt journal as "nothing to do" would be the one failure that defeats
//! the point.
//!
//! # Format
//!
//! JSON, one entry per line. The whole file is rewritten atomically on every
//! change — there are never more than a handful of entries — so a crash
//! leaves the old file or the new one, never half of each.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{IoContext, Result};
use crate::paths::write_atomic;

/// The journal's file name.
pub const FILE_NAME: &str = "journal.jsonl";

/// Where the journal lives under the daemon's data directory.
pub fn default_path(data_dir: &Path) -> PathBuf {
    data_dir.join("containers").join(FILE_NAME)
}

/// What stands where an engine's address would, in an entry about a WSL
/// distribution. Not an address anything can be connected to.
pub const WSL_ENDPOINT: &str = "wsl";

/// What an entry records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    /// We are about to stop, or have stopped, this container. Undo: start.
    Stopped,
    /// We are about to pause, or have paused, this container. Undo: unpause.
    Paused,
    /// A helper container of ours exists. Undo: remove it.
    Helper,
    /// We are about to export this WSL distribution, which stops it, and it
    /// was running. Undo: start it. The entry's `endpoint` is
    /// [`WSL_ENDPOINT`] and its `container_id` is the distribution's name.
    ///
    /// A version that does not know this kind reads it as `Unknown` and
    /// leaves it in the file, which is right: it could not have made it.
    Distro,
    /// A restore is about to make, or has made, this container, volume,
    /// network or distribution. Undo: nothing, on its own — recovery says
    /// what was left, and removes one only when asked and only after the
    /// engine confirms the thing carries the label of the run recorded here.
    ///
    /// `container_id` is [`made_key`]: the kind and the name, because the
    /// entry is written before the thing exists and so before it has an id.
    /// `what` in the entry says which kind; `id` is added once it is known.
    Made,
    /// Written by a newer version. Kept, never acted on.
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub kind: EntryKind,
    pub run_id: String,
    /// The engine, as [`Endpoint::url`](super::docker::Endpoint::url) writes
    /// it. A container id means nothing without the engine it is on.
    pub endpoint: String,
    pub container_id: String,
    /// For the message a person reads. Never used to find the container.
    #[serde(default)]
    pub name: String,
    /// RFC 3339, UTC.
    #[serde(default)]
    pub at: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// What a restore made, in an entry of kind [`EntryKind::Made`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MadeKind {
    Container,
    Volume,
    Network,
    /// A WSL distribution. The entry's `endpoint` is [`WSL_ENDPOINT`].
    Distro,
}

impl MadeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            MadeKind::Container => "container",
            MadeKind::Volume => "volume",
            MadeKind::Network => "network",
            MadeKind::Distro => "distro",
        }
    }

    pub fn parse(text: &str) -> Option<MadeKind> {
        match text {
            "container" => Some(MadeKind::Container),
            "volume" => Some(MadeKind::Volume),
            "network" => Some(MadeKind::Network),
            "distro" => Some(MadeKind::Distro),
            _ => None,
        }
    }
}

/// The key a [`EntryKind::Made`] entry is filed under.
///
/// A slash cannot be in a container, volume, network or distribution name,
/// so this cannot be mistaken for a container id or for another kind's
/// entry about something of the same name.
pub fn made_key(what: MadeKind, name: &str) -> String {
    format!("made/{}/{name}", what.as_str())
}

impl Entry {
    /// An entry for something a restore is about to make.
    pub fn made(
        what: MadeKind,
        run_id: impl Into<String>,
        endpoint: impl Into<String>,
        name: &str,
    ) -> Entry {
        let mut entry = Entry::new(EntryKind::Made, run_id, endpoint, made_key(what, name), name);
        entry.extra.insert("what".to_string(), Value::String(what.as_str().to_string()));
        entry
    }

    /// Which kind of thing a [`EntryKind::Made`] entry is about.
    ///
    /// An entry an older version rewrote comes back with its kind read as
    /// `Unknown` and everything else intact, so the key and `what` decide,
    /// not the kind alone.
    pub fn made_kind(&self) -> Option<MadeKind> {
        if !matches!(self.kind, EntryKind::Made | EntryKind::Unknown) {
            return None;
        }
        let what = self.extra.get("what").and_then(Value::as_str).and_then(MadeKind::parse)?;
        (self.container_id == made_key(what, &self.name)).then_some(what)
    }

    /// The engine's id for what a [`EntryKind::Made`] entry is about, once
    /// the restore has written it down.
    pub fn made_id(&self) -> Option<&str> {
        self.extra.get("id").and_then(Value::as_str)
    }

    pub fn new(
        kind: EntryKind,
        run_id: impl Into<String>,
        endpoint: impl Into<String>,
        container_id: impl Into<String>,
        name: impl Into<String>,
    ) -> Entry {
        Entry {
            kind,
            run_id: run_id.into(),
            endpoint: endpoint.into(),
            container_id: container_id.into(),
            name: name.into(),
            at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            extra: BTreeMap::new(),
        }
    }

    fn is_for(&self, endpoint: &str, container_id: &str) -> bool {
        self.endpoint == endpoint && self.container_id == container_id
    }
}

/// A journal that could not be read whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Damage {
    /// Lines that are not entries.
    pub unreadable_lines: usize,
    /// Where the file was copied before anything rewrote it. `None` if even
    /// that failed — in which case nothing has rewritten it either.
    pub kept_at: Option<PathBuf>,
}

impl Damage {
    /// What to tell the person.
    pub fn message(&self) -> String {
        let kept = match &self.kept_at {
            Some(path) => format!(" The damaged file was kept at {}.", path.display()),
            None => String::new(),
        };
        format!(
            "Superbackup's record of the containers it had stopped was damaged ({} unreadable \
             {}). Check that your containers are running.{kept}",
            self.unreadable_lines,
            if self.unreadable_lines == 1 { "line" } else { "lines" }
        )
    }
}

/// What the journal says is still to be undone.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Recovery {
    /// Containers to start or unpause, **in the order to do it**: the
    /// reverse of the order they were taken down, so what others depend on
    /// comes up first.
    pub resume: Vec<Entry>,
    /// Helper containers to remove.
    pub helpers: Vec<Entry>,
    /// WSL distributions to start again.
    pub distros: Vec<Entry>,
    /// What restores that never finished made, in the order it was made.
    /// Reported; never removed without being asked.
    pub made: Vec<Entry>,
    /// Entries of a kind this version does not know. Left in the file.
    pub unknown: usize,
    pub damage: Option<Damage>,
}

impl Recovery {
    pub fn is_empty(&self) -> bool {
        self.resume.is_empty()
            && self.helpers.is_empty()
            && self.distros.is_empty()
            && self.made.is_empty()
            && self.damage.is_none()
    }
}

/// The journal file.
///
/// Share one of these (behind an `Arc`) between everything in the process
/// that stops containers: the lock inside is what keeps two runs' entries
/// from overwriting each other.
#[derive(Debug)]
pub struct Journal {
    path: PathBuf,
    lock: Mutex<()>,
}

/// What was read from disk.
struct Loaded {
    entries: Vec<Entry>,
    unreadable: usize,
    /// The file's bytes, when some of them were unreadable.
    original: Option<Vec<u8>>,
}

impl Journal {
    pub fn at(path: impl Into<PathBuf>) -> Journal {
        Journal { path: path.into(), lock: Mutex::new(()) }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn load(&self) -> Result<Loaded> {
        let bytes = match std::fs::read(&self.path) {
            Ok(bytes) => bytes,
            // No journal is the ordinary state: nothing is stopped.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Loaded { entries: Vec::new(), unreadable: 0, original: None })
            }
            Err(e) => {
                return Err(crate::error::Error::io(
                    format!("reading the container journal {}", self.path.display()),
                    e,
                ))
            }
        };
        let mut entries = Vec::new();
        let mut unreadable = 0;
        for line in bytes.split(|b| *b == b'\n') {
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            match serde_json::from_slice::<Entry>(line) {
                Ok(entry) if !entry.container_id.is_empty() && !entry.endpoint.is_empty() => {
                    entries.push(entry)
                }
                _ => unreadable += 1,
            }
        }
        let original = (unreadable > 0).then_some(bytes);
        Ok(Loaded { entries, unreadable, original })
    }

    /// Copy a damaged journal aside so that rewriting cannot destroy the
    /// evidence. Returns where, or `None` if it could not be written.
    fn keep_aside(&self, original: &[u8]) -> Option<PathBuf> {
        let name = format!(
            "{}.damaged-{}",
            self.path.file_name().and_then(|n| n.to_str()).unwrap_or(FILE_NAME),
            uuid::Uuid::new_v4().simple()
        );
        let aside = self.path.with_file_name(name);
        write_atomic(&aside, original).ok().map(|_| aside)
    }

    fn store(&self, entries: &[Entry]) -> Result<()> {
        if entries.is_empty() {
            // Nothing stopped is "no journal", not "an empty journal".
            return match std::fs::remove_file(&self.path) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => {
                    Err(e).ctx(format!("clearing the container journal {}", self.path.display()))
                }
            };
        }
        let mut out = Vec::new();
        for entry in entries {
            // An entry is strings and a map of JSON values; it serializes.
            if let Ok(line) = serde_json::to_vec(entry) {
                out.extend_from_slice(&line);
                out.push(b'\n');
            }
        }
        // Atomic, synced, and private to the user: container names are not
        // secret, but they are nobody else's business.
        write_atomic(&self.path, &out)
    }

    /// Read, change, write — under the lock, and never destroying a damaged
    /// file without keeping it first.
    fn update(&self, change: impl FnOnce(&mut Vec<Entry>)) -> Result<()> {
        // A poisoned lock means another thread panicked mid-update; the file
        // on disk is still whole (writes are atomic), so carry on.
        let _guard = self.lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut loaded = self.load()?;
        if let Some(original) = &loaded.original {
            if self.keep_aside(original).is_none() {
                return Err(crate::error::Error::Platform(format!(
                    "The container journal {} is damaged and could not be copied aside, so it \
                     was left untouched.",
                    self.path.display()
                )));
            }
        }
        change(&mut loaded.entries);
        self.store(&loaded.entries)
    }

    /// Write down what is about to be done. **Call before doing it**, and do
    /// not do it if this fails: a container that cannot be recorded must not
    /// be stopped.
    pub fn record(&self, entry: Entry) -> Result<()> {
        self.update(|entries| entries.push(entry))
    }

    /// The container is back as it was (or the helper is gone): forget it.
    pub fn clear(&self, endpoint: &str, container_id: &str) -> Result<()> {
        self.update(|entries| entries.retain(|e| !e.is_for(endpoint, container_id)))
    }

    /// Add to what an entry says: the id of something that now exists.
    /// Does nothing if the entry is not there.
    pub fn annotate(
        &self,
        endpoint: &str,
        container_id: &str,
        key: &str,
        value: Value,
    ) -> Result<()> {
        self.update(|entries| {
            for entry in entries.iter_mut().filter(|e| e.is_for(endpoint, container_id)) {
                entry.extra.insert(key.to_string(), value.clone());
            }
        })
    }

    /// What is still to be undone. Reads only; call [`Journal::clear`] for
    /// each entry once the engine confirms it.
    ///
    /// When the file is damaged it is copied aside here, so the report can
    /// say where; the journal itself is left as it is until something clears
    /// an entry.
    pub fn recover(&self) -> Result<Recovery> {
        let _guard = self.lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let loaded = self.load()?;
        let mut recovery = Recovery::default();
        if let Some(original) = &loaded.original {
            recovery.damage = Some(Damage {
                unreadable_lines: loaded.unreadable,
                kept_at: self.keep_aside(original),
            });
        }
        let mut seen: Vec<(String, String, EntryKind)> = Vec::new();
        for entry in loaded.entries {
            // The same container recorded twice (a retried run) is undone
            // once.
            let key = (entry.endpoint.clone(), entry.container_id.clone(), entry.kind);
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            match entry.kind {
                EntryKind::Stopped | EntryKind::Paused => recovery.resume.push(entry),
                EntryKind::Helper => recovery.helpers.push(entry),
                EntryKind::Distro => recovery.distros.push(entry),
                // One whose `what` this version cannot read is a newer
                // version's: left alone like any other it does not know.
                EntryKind::Made | EntryKind::Unknown if entry.made_kind().is_some() => {
                    recovery.made.push(entry)
                }
                EntryKind::Made => recovery.unknown += 1,
                EntryKind::Unknown => recovery.unknown += 1,
            }
        }
        // Taken down dependents-first, so brought up in reverse.
        recovery.resume.reverse();
        Ok(recovery)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const ENGINE: &str = "npipe:////./pipe/docker_engine";

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Dir {
            let dir = std::env::temp_dir()
                .join(format!("sb-container-journal-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).expect("temp dir");
            Dir(dir)
        }

        fn journal(&self) -> Journal {
            Journal::at(default_path(&self.0))
        }

        fn others(&self) -> Vec<PathBuf> {
            let mut found: Vec<PathBuf> = std::fs::read_dir(self.0.join("containers"))
                .map(|entries| entries.flatten().map(|e| e.path()).collect())
                .unwrap_or_default();
            found.retain(|p| p.file_name().and_then(|n| n.to_str()) != Some(FILE_NAME));
            found
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn stopped(id: &str) -> Entry {
        Entry::new(EntryKind::Stopped, "run-1", ENGINE, id, format!("name-of-{id}"))
    }

    /// The whole point: by the time `record` returns, a process that dies
    /// on the next instruction has still left the fact on disk.
    #[test]
    fn an_intent_is_on_disk_before_record_returns() {
        let dir = Dir::new();
        let journal = dir.journal();
        journal.record(stopped("aaa")).expect("recorded");

        // Read by something that shares nothing with the writer.
        let on_disk = std::fs::read_to_string(journal.path()).expect("the file exists");
        assert!(on_disk.contains("\"aaa\"") && on_disk.contains("\"stopped\""), "{on_disk}");
        assert!(on_disk.ends_with('\n'));

        let after_a_crash = dir.journal().recover().expect("recovers");
        assert_eq!(after_a_crash.resume.len(), 1);
        assert_eq!(after_a_crash.resume[0].container_id, "aaa");
        assert_eq!(after_a_crash.resume[0].name, "name-of-aaa");
        assert_eq!(after_a_crash.resume[0].endpoint, ENGINE);
        assert!(after_a_crash.damage.is_none());
    }

    /// Stopped web, then db; so start db, then web.
    #[test]
    fn recovery_resumes_in_the_reverse_of_the_order_things_went_down() {
        let dir = Dir::new();
        let journal = dir.journal();
        journal.record(stopped("web")).expect("recorded");
        journal
            .record(Entry::new(EntryKind::Paused, "run-1", ENGINE, "cache", "cache"))
            .expect("recorded");
        journal.record(stopped("db")).expect("recorded");
        journal
            .record(Entry::new(EntryKind::Helper, "run-1", ENGINE, "helper-1", ""))
            .expect("recorded");

        let recovery = journal.recover().expect("recovers");
        let order: Vec<(&str, EntryKind)> =
            recovery.resume.iter().map(|e| (e.container_id.as_str(), e.kind)).collect();
        assert_eq!(
            order,
            vec![
                ("db", EntryKind::Stopped),
                ("cache", EntryKind::Paused),
                ("web", EntryKind::Stopped)
            ]
        );
        assert_eq!(recovery.helpers.len(), 1);
        assert_eq!(recovery.helpers[0].container_id, "helper-1");
        assert!(!recovery.is_empty());
    }

    #[test]
    fn clearing_forgets_one_container_and_an_empty_journal_is_no_file() {
        let dir = Dir::new();
        let journal = dir.journal();
        journal.record(stopped("web")).expect("recorded");
        journal.record(stopped("db")).expect("recorded");

        journal.clear(ENGINE, "web").expect("cleared");
        let left: Vec<String> = journal
            .recover()
            .expect("recovers")
            .resume
            .into_iter()
            .map(|e| e.container_id)
            .collect();
        assert_eq!(left, vec!["db"]);

        // The same id on another engine is another container.
        journal.clear("unix:///var/run/docker.sock", "db").expect("nothing to clear");
        assert_eq!(journal.recover().expect("recovers").resume.len(), 1);

        journal.clear(ENGINE, "db").expect("cleared");
        assert!(!journal.path().exists(), "nothing stopped means no journal");
        assert!(journal.recover().expect("recovers").is_empty());
        // Clearing what is not there is not an error.
        journal.clear(ENGINE, "db").expect("idempotent");
    }

    #[test]
    fn no_journal_means_nothing_to_undo() {
        let dir = Dir::new();
        let recovery = dir.journal().recover().expect("recovers");
        assert!(recovery.is_empty());
        assert_eq!(recovery, Recovery::default());
    }

    /// A file cut off mid-line — by a disk filling, by something else
    /// writing to it. The whole lines are still promises to keep.
    #[test]
    fn a_torn_journal_still_gives_up_every_line_that_survived() {
        let dir = Dir::new();
        let journal = dir.journal();
        journal.record(stopped("web")).expect("recorded");
        journal.record(stopped("db")).expect("recorded");

        let mut bytes = std::fs::read(journal.path()).expect("read");
        let whole = bytes.clone();
        bytes
            .extend_from_slice(br#"{"kind":"stopped","run_id":"run-1","endpoint":"npipe:////./pi"#);
        std::fs::write(journal.path(), &bytes).expect("tear it");

        let recovery = journal.recover().expect("a damaged journal is not an error");
        let ids: Vec<&str> = recovery.resume.iter().map(|e| e.container_id.as_str()).collect();
        assert_eq!(ids, vec!["db", "web"], "both whole entries are honoured");

        let damage = recovery.damage.expect("and the damage is reported");
        assert_eq!(damage.unreadable_lines, 1);
        let kept = damage.kept_at.clone().expect("the damaged file is kept");
        assert_eq!(std::fs::read(&kept).expect("kept copy"), bytes, "byte for byte");
        assert!(
            damage.message().contains("Check that your containers are running"),
            "{}",
            damage.message()
        );
        assert!(damage.message().contains(&kept.display().to_string()));

        // Carrying on from a damaged journal keeps the good entries and
        // leaves a clean file.
        journal.clear(ENGINE, "web").expect("cleared");
        let after = journal.recover().expect("recovers");
        assert!(after.damage.is_none());
        assert_eq!(after.resume.len(), 1);
        assert_ne!(std::fs::read(journal.path()).expect("read"), whole);
        assert!(
            !dir.others().is_empty(),
            "the damaged copies are still there for a person to read"
        );
    }

    /// Not one line of it is an entry. That is still not "nothing to do".
    #[test]
    fn a_journal_that_is_entirely_garbage_is_reported_not_ignored() {
        let dir = Dir::new();
        let journal = dir.journal();
        std::fs::create_dir_all(journal.path().parent().expect("parent")).expect("dir");
        std::fs::write(journal.path(), b"\x00\x01\x02 not json\n{\"kind\":\"stopped\"}\n[]\n")
            .expect("write");

        let recovery = journal.recover().expect("recovers");
        assert!(recovery.resume.is_empty());
        assert!(!recovery.is_empty(), "damage alone makes a recovery worth reporting");
        assert_eq!(recovery.damage.as_ref().map(|d| d.unreadable_lines), Some(3));
        assert!(journal.path().exists(), "reading never deletes");
    }

    /// An entry kind from a newer version survives a rewrite by this one,
    /// and is not acted on.
    #[test]
    fn an_entry_from_a_newer_version_is_kept_and_left_alone() {
        let dir = Dir::new();
        let journal = dir.journal();
        std::fs::create_dir_all(journal.path().parent().expect("parent")).expect("dir");
        std::fs::write(
            journal.path(),
            b"{\"kind\":\"checkpointed\",\"run_id\":\"r\",\"endpoint\":\"e\",\"container_id\":\"c\",\"image\":\"cp-1\"}\n",
        )
        .expect("write");

        journal.record(stopped("web")).expect("recorded");
        let recovery = journal.recover().expect("recovers");
        assert_eq!(recovery.unknown, 1);
        assert_eq!(recovery.resume.len(), 1);
        assert!(recovery.damage.is_none(), "unknown is not damaged");

        let text = std::fs::read_to_string(journal.path()).expect("read");
        assert!(text.contains("\"image\":\"cp-1\""), "its extra fields came through: {text}");
        assert!(dir.others().is_empty(), "nothing was treated as damage");
    }

    /// What a restore made is reported, in order, and is nobody's to start.
    #[test]
    fn what_a_restore_made_is_listed_apart_from_what_a_backup_stopped() {
        let dir = Dir::new();
        let journal = dir.journal();
        journal.record(stopped("web")).expect("recorded");
        journal.record(Entry::made(MadeKind::Volume, "run-2", ENGINE, "db-restored")).expect("ok");
        journal.record(Entry::made(MadeKind::Container, "run-2", ENGINE, "db-restored")).expect("");
        journal
            .annotate(
                ENGINE,
                &made_key(MadeKind::Container, "db-restored"),
                "id",
                Value::String("abc123".into()),
            )
            .expect("annotated");

        let recovery = journal.recover().expect("recovers");
        assert_eq!(recovery.resume.len(), 1);
        assert_eq!(recovery.unknown, 0);
        let made: Vec<(MadeKind, &str, Option<&str>)> = recovery
            .made
            .iter()
            .map(|e| (e.made_kind().expect("a kind"), e.name.as_str(), e.made_id()))
            .collect();
        assert_eq!(
            made,
            vec![
                (MadeKind::Volume, "db-restored", None),
                (MadeKind::Container, "db-restored", Some("abc123")),
            ],
            "a volume and a container of one name are two entries"
        );
        assert!(!recovery.is_empty());

        // Clearing one leaves the other, and leaves the stopped container.
        journal.clear(ENGINE, &made_key(MadeKind::Volume, "db-restored")).expect("cleared");
        let recovery = journal.recover().expect("recovers");
        assert_eq!(recovery.made.len(), 1);
        assert_eq!(recovery.resume.len(), 1);
    }

    /// An older version reads `made` as a kind it does not know, and writes
    /// it back as `unknown`. This version still recognises it.
    #[test]
    fn a_made_entry_an_older_version_rewrote_is_still_recognised() {
        let dir = Dir::new();
        let journal = dir.journal();
        std::fs::create_dir_all(journal.path().parent().expect("parent")).expect("dir");
        std::fs::write(
            journal.path(),
            b"{\"kind\":\"unknown\",\"run_id\":\"r\",\"endpoint\":\"e\",\"container_id\":\"made/volume/data\",\"name\":\"data\",\"what\":\"volume\"}\n\
              {\"kind\":\"made\",\"run_id\":\"r\",\"endpoint\":\"e\",\"container_id\":\"made/volume/x\",\"name\":\"x\",\"what\":\"hologram\"}\n\
              {\"kind\":\"unknown\",\"run_id\":\"r\",\"endpoint\":\"e\",\"container_id\":\"abc\",\"name\":\"data\",\"what\":\"volume\"}\n",
        )
        .expect("write");
        let recovery = journal.recover().expect("recovers");
        assert_eq!(recovery.made.len(), 1, "{recovery:?}");
        assert_eq!(recovery.made[0].made_kind(), Some(MadeKind::Volume));
        assert_eq!(
            recovery.unknown, 2,
            "a kind of thing this cannot read, and a key that is not one"
        );
        assert!(recovery.damage.is_none());
    }

    #[test]
    fn a_container_recorded_twice_is_undone_once() {
        let dir = Dir::new();
        let journal = dir.journal();
        journal.record(stopped("web")).expect("recorded");
        journal.record(stopped("web")).expect("recorded");
        assert_eq!(journal.recover().expect("recovers").resume.len(), 1);
        journal.clear(ENGINE, "web").expect("cleared");
        assert!(!journal.path().exists(), "and one clear forgets both");
    }

    /// Two runs stopping things at once must not lose each other's entries.
    #[test]
    fn entries_recorded_from_several_threads_are_all_kept() {
        let dir = Dir::new();
        let journal = Arc::new(dir.journal());
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let journal = Arc::clone(&journal);
                std::thread::spawn(move || {
                    for i in 0..5 {
                        journal.record(stopped(&format!("c-{t}-{i}"))).expect("recorded");
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().expect("no panic");
        }
        assert_eq!(journal.recover().expect("recovers").resume.len(), 40);
    }

    #[cfg(unix)]
    #[test]
    fn the_journal_is_readable_only_by_its_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Dir::new();
        let journal = dir.journal();
        journal.record(stopped("web")).expect("recorded");
        let mode = std::fs::metadata(journal.path()).expect("metadata").permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
