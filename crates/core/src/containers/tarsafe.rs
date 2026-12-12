//! Reading a tar archive that nobody here wrote.
//!
//! A volume's archive comes out of a repository. It was made by an engine
//! from whatever a container kept in the volume, and superbackup stored it
//! without opening it — so when it comes back, every name in it is a string
//! somebody else chose. An archive can be written by hand to say `../../x`,
//! `/etc/cron.d/x`, `C:\Windows\x`, a link that points out of the folder, a
//! device, or a file a thousand times larger than the archive that holds it.
//!
//! Two things are done with such an archive, and this file is both:
//!
//! * [`scan`] reads the headers and **writes nothing**. A restore runs it
//!   over a volume's archive before the engine is given a byte of it, and an
//!   archive with a name that is absolute or climbs out with `..` is not
//!   sent at all. The engine has its own defences; this one does not depend
//!   on them.
//! * [`extract`] unpacks into a folder on this computer, for "extract the
//!   files to a folder". It is not `tar x`. It makes **directories and
//!   regular files and nothing else**, each at a path built here one
//!   component at a time from names that passed [`component`], inside a
//!   folder that was empty when it started — so there is no link in it to
//!   follow, because it never makes one. Links, devices, pipes and sparse
//!   files are counted and skipped. A file is created only if nothing has
//!   that name yet, and the total written is capped at the size of the
//!   archive, which no honest archive of regular files exceeds.
//!
//! Neither follows a path an archive supplies, and neither runs anything.

use std::fs::File;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What a [`scan`] or an [`extract`] counted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub files: u64,
    pub directories: u64,
    /// Symbolic links. Sent to an engine as they are; never made by
    /// [`extract`].
    pub symlinks: u64,
    pub hard_links: u64,
    /// Character and block devices and pipes.
    pub devices: u64,
    /// Sparse files and kinds this does not know.
    pub other: u64,
    /// The bytes of the regular files.
    pub bytes: u64,
}

/// What [`extract`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extracted {
    /// What was written: files and directories, and the files' bytes.
    pub written: Counts,
    /// Entries that are not a file or a directory, by kind. Not written.
    pub skipped: Counts,
    /// Entries whose name this computer's file system cannot hold, or that
    /// would have landed on a name already used. Not written.
    pub unusable_names: u64,
}

/// Why an archive was turned away. The text is for a person and names no
/// entry: an entry's name is the attacker's to choose, and a name is not
/// shown to anyone on the strength of having been in a refused archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// A name that begins at the root or at a drive.
    AbsoluteName {
        entry: u64,
    },
    /// A name with a `..` in it.
    ClimbsOut {
        entry: u64,
    },
    /// A hard link whose target is absolute or has a `..` in it.
    LinkClimbsOut {
        entry: u64,
    },
    /// An entry whose name passes through a link an earlier entry made:
    /// `x` is a link to somewhere, and then comes `x/file`. Unpacked in
    /// order by something that follows links, that writes `file` to wherever
    /// `x` points. An archive made by walking a real folder never holds one,
    /// because a link has nothing beneath it.
    BeneathALink {
        entry: u64,
    },
    /// More links than this will keep track of.
    TooManyLinks,
    /// A sparse file: one whose archive entry is smaller than the file it
    /// unpacks to. An engine's archive of a volume never holds one.
    Sparse {
        entry: u64,
    },
    /// It ends in the middle of an entry, or is not a tar at all.
    Damaged {
        entry: u64,
        detail: String,
    },
    /// More entries than any volume holds.
    TooManyEntries,
    /// [`extract`] only: it would write more than the archive is long.
    LargerThanItself,
    /// [`extract`] only: the folder is not there, or is not empty.
    Target(String),
    Io(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::AbsoluteName { entry } => write!(
                f,
                "entry {entry} of the archive has a name that starts at the root of a disk; an \
                 archive of a volume never does"
            ),
            Refusal::ClimbsOut { entry } => write!(
                f,
                "entry {entry} of the archive has a name that climbs out of its folder with \
                 `..`; an archive of a volume never does"
            ),
            Refusal::LinkClimbsOut { entry } => write!(
                f,
                "entry {entry} of the archive is a hard link to something outside the archive"
            ),
            Refusal::BeneathALink { entry } => write!(
                f,
                "entry {entry} of the archive is to be put beneath a link that an earlier \
                 entry of the same archive makes; an archive of a volume never has one"
            ),
            Refusal::TooManyLinks => write!(
                f,
                "the archive has more than {MAX_LINKS} links, which is more than are checked"
            ),
            Refusal::Sparse { entry } => write!(
                f,
                "entry {entry} of the archive is a sparse file, which unpacks to more than the \
                 archive holds; an archive of a volume never has one"
            ),
            Refusal::Damaged { entry, detail } => {
                write!(f, "the archive is damaged at entry {entry}: {detail}")
            }
            Refusal::TooManyEntries => {
                write!(f, "the archive has more than {MAX_ENTRIES} entries")
            }
            Refusal::LargerThanItself => write!(
                f,
                "the archive says it holds more than it is long, which an archive of ordinary \
                 files cannot"
            ),
            Refusal::Target(why) => write!(f, "{why}"),
            Refusal::Io(why) => write!(f, "{why}"),
        }
    }
}

/// The most entries read from one archive. A volume with fifty million
/// files is not one this is the tool for.
pub const MAX_ENTRIES: u64 = 50_000_000;

/// The most links [`scan`] keeps track of, to tell whether a later entry
/// would land beneath one. Each costs a few bytes; past this the archive is
/// refused rather than left unchecked.
pub const MAX_LINKS: usize = 4_000_000;

/// The links an archive has made so far, each as a hash of its name.
///
/// A hash, because a name can be long and there can be millions. Two names
/// with the same hash can only make this refuse an archive it need not
/// have; they cannot make it miss a link.
#[derive(Default)]
struct Links {
    seen: std::collections::HashSet<u64>,
}

impl Links {
    /// The name's parts, as every reader agrees on them: `./a//b/` is `a`,
    /// `b`.
    fn parts(name: &[u8]) -> impl Iterator<Item = &[u8]> {
        name.split(|b| *b == b'/' || *b == b'\\').filter(|part| !part.is_empty() && *part != b".")
    }

    /// Whether any folder this name is in was made as a link, and — when
    /// `is_link` — remember the name itself as one.
    fn check(&mut self, name: &[u8], is_link: bool, entry: u64) -> Result<(), Refusal> {
        use std::hash::Hasher;
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        let mut parts = Self::parts(name).peekable();
        while let Some(part) = parts.next() {
            hasher.write(part);
            hasher.write_u8(b'/');
            let here = hasher.finish();
            if parts.peek().is_some() {
                if self.seen.contains(&here) {
                    return Err(Refusal::BeneathALink { entry });
                }
            } else if is_link {
                if self.seen.len() >= MAX_LINKS {
                    return Err(Refusal::TooManyLinks);
                }
                self.seen.insert(here);
            }
        }
        Ok(())
    }
}

/// One name out of an archive, judged as text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NameKind {
    /// Relative, and never leaves the folder it is relative to.
    Inside,
    Absolute,
    ClimbsOut,
}

/// Judge a name the way the strictest of Windows and Unix would read it.
///
/// Both separators separate. A leading separator, a drive (`C:`), or a UNC
/// or device prefix is absolute. A `..` component anywhere climbs out —
/// `a/../b` stays inside in principle, and an archive of a volume has no
/// reason to say it, so it is refused with the rest.
fn judge(name: &[u8]) -> NameKind {
    let is_sep = |b: u8| b == b'/' || b == b'\\';
    if name.first().copied().is_some_and(is_sep) {
        return NameKind::Absolute;
    }
    // `C:` and `C:\`: a drive, on the one system that has them. A colon
    // elsewhere in a Unix name is an ordinary character and is dealt with
    // by `component`, which will not make such a file on Windows.
    if name.len() >= 2 && name[0].is_ascii_alphabetic() && name[1] == b':' {
        return NameKind::Absolute;
    }
    if name.split(|b| is_sep(*b)).any(|part| part == b"..") {
        return NameKind::ClimbsOut;
    }
    NameKind::Inside
}

/// Read every header of the archive at `path`. Writes nothing.
///
/// `Ok` means: every name is relative and none has a `..`; every hard link
/// points at a name that is the same; and no entry is to be put beneath a
/// link the archive itself makes. It does not mean the contents are
/// harmless — a link can still *say* `/etc`, a file can still be a setuid
/// program — only that no entry asks to be put anywhere but under the place
/// the archive is unpacked.
pub fn scan(path: &Path) -> Result<Counts, Refusal> {
    let file = File::open(path)
        .map_err(|e| Refusal::Io(format!("the archive could not be opened: {e}")))?;
    scan_reader(file)
}

/// [`scan`], over anything that can be read and sought.
pub fn scan_reader<R: Read + Seek>(mut reader: R) -> Result<Counts, Refusal> {
    let mut counts = Counts::default();
    let length = length_of(&mut reader)?;
    let mut archive = tar::Archive::new(reader);
    let entries = archive
        .entries_with_seek()
        .map_err(|e| Refusal::Damaged { entry: 0, detail: e.to_string() })?;
    let mut number = 0u64;
    let mut links = Links::default();
    for entry in entries {
        number += 1;
        if number > MAX_ENTRIES {
            return Err(Refusal::TooManyEntries);
        }
        let entry = entry.map_err(|e| Refusal::Damaged { entry: number, detail: e.to_string() })?;
        let name = entry.path_bytes();
        match judge(&name) {
            NameKind::Inside => {}
            NameKind::Absolute => return Err(Refusal::AbsoluteName { entry: number }),
            NameKind::ClimbsOut => return Err(Refusal::ClimbsOut { entry: number }),
        }
        let kind = vet(&entry, number, length)?;
        links.check(&name, kind.is_symlink() || kind.is_hard_link(), number)?;
        count(&mut counts, kind, entry.size());
    }
    Ok(counts)
}

/// How long the thing being read is, leaving it at its start.
fn length_of<R: Read + Seek>(reader: &mut R) -> Result<u64, Refusal> {
    let io = |e: std::io::Error| Refusal::Io(format!("the archive could not be read: {e}"));
    let length = reader.seek(std::io::SeekFrom::End(0)).map_err(io)?;
    reader.seek(std::io::SeekFrom::Start(0)).map_err(io)?;
    Ok(length)
}

/// The checks every entry gets, after its name: its kind, where a hard
/// link points, and that the bytes it claims are really in the archive.
fn vet<R: Read>(
    entry: &tar::Entry<'_, R>,
    number: u64,
    length: u64,
) -> Result<tar::EntryType, Refusal> {
    let kind = entry.header().entry_type();
    if kind == tar::EntryType::GNUSparse {
        return Err(Refusal::Sparse { entry: number });
    }
    if kind.is_hard_link() {
        let target = entry.link_name_bytes().ok_or(Refusal::LinkClimbsOut { entry: number })?;
        if judge(&target) != NameKind::Inside {
            return Err(Refusal::LinkClimbsOut { entry: number });
        }
    }
    // Skipping over an entry's contents does not notice that they are not
    // there. This does.
    let end = entry.raw_file_position().checked_add(entry.header().entry_size().unwrap_or(0));
    if end.is_none_or(|end| end > length) {
        return Err(Refusal::Damaged {
            entry: number,
            detail: "it ends before the file it describes does".to_string(),
        });
    }
    Ok(kind)
}

fn count(counts: &mut Counts, kind: tar::EntryType, size: u64) {
    use tar::EntryType as T;
    match kind {
        T::Regular | T::Continuous => {
            counts.files += 1;
            counts.bytes = counts.bytes.saturating_add(size);
        }
        T::Directory => counts.directories += 1,
        T::Symlink => counts.symlinks += 1,
        T::Link => counts.hard_links += 1,
        T::Char | T::Block | T::Fifo => counts.devices += 1,
        _ => counts.other += 1,
    }
}

/// One component of a name, as a file name this computer can hold — or
/// `None`, and the entry is not written.
///
/// Refused everywhere: empty, `.`, `..`, a separator, a NUL, a control
/// character. Refused on Windows as well: the characters its file systems
/// do not take, a trailing dot or space (which it drops, so `x.` would land
/// on `x`), and the device names (`CON`, `NUL`, `COM1`…), which open a
/// device whatever folder they are in.
fn component(part: &[u8]) -> Option<&str> {
    let text = std::str::from_utf8(part).ok()?;
    if text.is_empty() || text == "." || text == ".." || text.len() > 255 {
        return None;
    }
    if text.chars().any(|c| c == '/' || c == '\\' || c == '\0' || c.is_control()) {
        return None;
    }
    if cfg!(windows) {
        if text.chars().any(|c| matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*')) {
            return None;
        }
        if text.ends_with('.') || text.ends_with(' ') {
            return None;
        }
        let stem = text.split('.').next().unwrap_or(text).trim_end().to_ascii_uppercase();
        let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.as_bytes()[3].is_ascii_digit());
        if device {
            return None;
        }
    }
    Some(text)
}

/// The path under `root` for an entry's name, or `None` if any part of the
/// name is one this will not make. `./a/b` and `a/b` are the same place;
/// the archive's own top folder (`.` or `./`) is `root` itself.
fn place(root: &Path, name: &[u8]) -> Option<PathBuf> {
    let mut path = root.to_path_buf();
    for part in name.split(|b| *b == b'/') {
        if part.is_empty() || part == b"." {
            continue;
        }
        path.push(component(part)?);
    }
    Some(path)
}

/// Unpack the archive at `archive` into `target`, which must be a folder
/// that does not exist yet or is empty.
///
/// See the notes at the top of this file for what is and is not written.
/// Nothing in the archive can make this write outside `target`: the names
/// are checked by [`scan`]'s rule first, every path is built here from
/// vetted components, only directories and new regular files are made, and
/// the folder had nothing in it — no link, no junction — when this began.
pub fn extract(archive: &Path, target: &Path) -> Result<Extracted, Refusal> {
    let file = File::open(archive)
        .map_err(|e| Refusal::Io(format!("the archive could not be opened: {e}")))?;
    let length = file
        .metadata()
        .map_err(|e| Refusal::Io(format!("the archive could not be read: {e}")))?
        .len();
    extract_reader(file, length, target)
}

/// [`extract`], over anything that can be read and sought. `budget` is the
/// most bytes of file contents that will be written.
pub fn extract_reader<R: Read + Seek>(
    mut reader: R,
    budget: u64,
    target: &Path,
) -> Result<Extracted, Refusal> {
    let length = length_of(&mut reader)?;
    match std::fs::read_dir(target) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                return Err(Refusal::Target(format!(
                    "The folder {} is not empty. Choose a new or an empty folder: nothing that \
                     is already there is ever written over.",
                    target.display()
                )));
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(target).map_err(|e| {
                Refusal::Target(format!("The folder {} could not be made: {e}", target.display()))
            })?;
        }
        Err(e) => {
            return Err(Refusal::Target(format!(
                "The folder {} could not be read: {e}",
                target.display()
            )))
        }
    }
    // Where the folder really is, so that every path made below is under
    // one fixed place whatever `target` was spelled as.
    let root = target.canonicalize().map_err(|e| {
        Refusal::Target(format!("The folder {} could not be read: {e}", target.display()))
    })?;

    let mut out = Extracted::default();
    let mut left = budget;
    let mut archive = tar::Archive::new(reader);
    let entries = archive
        .entries_with_seek()
        .map_err(|e| Refusal::Damaged { entry: 0, detail: e.to_string() })?;
    let mut number = 0u64;
    for entry in entries {
        number += 1;
        if number > MAX_ENTRIES {
            return Err(Refusal::TooManyEntries);
        }
        let mut entry =
            entry.map_err(|e| Refusal::Damaged { entry: number, detail: e.to_string() })?;
        let name = entry.path_bytes().into_owned();
        match judge(&name) {
            NameKind::Inside => {}
            NameKind::Absolute => return Err(Refusal::AbsoluteName { entry: number }),
            NameKind::ClimbsOut => return Err(Refusal::ClimbsOut { entry: number }),
        }
        let kind = vet(&entry, number, length)?;
        let is_file = matches!(kind, tar::EntryType::Regular | tar::EntryType::Continuous);
        let is_dir = kind == tar::EntryType::Directory;
        if !is_file && !is_dir {
            count(&mut out.skipped, kind, 0);
            continue;
        }
        let Some(path) = place(&root, &name) else {
            out.unusable_names += 1;
            continue;
        };
        debug_assert!(path.starts_with(&root));
        if path == root {
            // The archive's own top folder.
            continue;
        }
        if is_dir {
            match std::fs::create_dir_all(&path) {
                Ok(()) => out.written.directories += 1,
                // A file already has that name: the directory, and whatever
                // would have gone in it, is not written.
                Err(_) => out.unusable_names += 1,
            }
            continue;
        }

        let size = entry.size();
        if size > left {
            return Err(Refusal::LargerThanItself);
        }
        if let Some(parent) = path.parent() {
            if std::fs::create_dir_all(parent).is_err() {
                out.unusable_names += 1;
                continue;
            }
        }
        // `create_new`: never onto something that is there, so a second
        // entry of the same name — or one that differs only in case, on a
        // file system that does not tell them apart — writes over nothing.
        let mut file = match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(_) => {
                out.unusable_names += 1;
                continue;
            }
        };
        let copied = std::io::copy(&mut (&mut entry).take(size), &mut file)
            .and_then(|n| file.flush().map(|()| n))
            .map_err(|e| Refusal::Io(format!("a file could not be written: {e}")))?;
        if copied != size {
            return Err(Refusal::Damaged {
                entry: number,
                detail: "it ends before the file it was writing does".to_string(),
            });
        }
        left -= copied;
        out.written.files += 1;
        out.written.bytes += copied;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Dir {
            let dir =
                std::env::temp_dir().join(format!("sb-tarsafe-{}", uuid::Uuid::new_v4().simple()));
            std::fs::create_dir_all(&dir).expect("temp dir");
            Dir(dir)
        }

        /// Every file and folder under the test's directory, relative, with
        /// forward slashes.
        fn everything(&self) -> Vec<String> {
            fn walk(root: &Path, at: &Path, out: &mut Vec<String>) {
                for entry in std::fs::read_dir(at).expect("read").flatten() {
                    let path = entry.path();
                    let relative = path
                        .strip_prefix(root)
                        .expect("under the root")
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.push(relative);
                    // `symlink_metadata`: a link is listed, never followed.
                    let meta = std::fs::symlink_metadata(&path).expect("metadata");
                    assert!(
                        meta.is_dir() || meta.is_file(),
                        "something that is neither a file nor a folder was made: {path:?}"
                    );
                    if meta.is_dir() {
                        walk(root, &path, out);
                    }
                }
            }
            let mut out = Vec::new();
            walk(&self.0, &self.0, &mut out);
            out.sort();
            out
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// One 512-byte tar header, written by hand so that a name the `tar`
    /// crate's builder would refuse to write can be written anyway.
    fn header(name: &[u8], kind: u8, size: u64, link: &[u8]) -> [u8; 512] {
        let mut block = [0u8; 512];
        block[..name.len()].copy_from_slice(name);
        block[100..107].copy_from_slice(b"0000644");
        block[108..115].copy_from_slice(b"0000000");
        block[116..123].copy_from_slice(b"0000000");
        block[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
        block[136..147].copy_from_slice(b"00000000000");
        block[156] = kind;
        block[157..157 + link.len()].copy_from_slice(link);
        block[257..263].copy_from_slice(b"ustar\0");
        block[263..265].copy_from_slice(b"00");
        block[148..156].copy_from_slice(b"        ");
        let sum: u32 = block.iter().map(|b| u32::from(*b)).sum();
        block[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        block
    }

    #[derive(Default)]
    struct Hostile(Vec<u8>);

    impl Hostile {
        fn file(mut self, name: &str, contents: &[u8]) -> Hostile {
            self.0.extend_from_slice(&header(name.as_bytes(), b'0', contents.len() as u64, b""));
            self.0.extend_from_slice(contents);
            let pad = (512 - contents.len() % 512) % 512;
            self.0.extend(std::iter::repeat_n(0u8, pad));
            self
        }

        fn entry(mut self, name: &str, kind: u8, link: &str) -> Hostile {
            self.0.extend_from_slice(&header(name.as_bytes(), kind, 0, link.as_bytes()));
            self
        }

        fn dir(self, name: &str) -> Hostile {
            self.entry(name, b'5', "")
        }

        /// A header that claims `size` bytes follow, and no bytes.
        fn claims(mut self, name: &str, size: u64) -> Hostile {
            self.0.extend_from_slice(&header(name.as_bytes(), b'0', size, b""));
            self
        }

        fn done(mut self) -> Vec<u8> {
            self.0.extend(std::iter::repeat_n(0u8, 1024));
            self.0
        }
    }

    fn scan_bytes(bytes: Vec<u8>) -> Result<Counts, Refusal> {
        scan_reader(Cursor::new(bytes))
    }

    fn extract_bytes(bytes: Vec<u8>, target: &Path) -> Result<Extracted, Refusal> {
        let length = bytes.len() as u64;
        extract_reader(Cursor::new(bytes), length, target)
    }

    #[test]
    fn an_ordinary_archive_is_counted_and_unpacked() {
        let archive = Hostile::default()
            .dir("./")
            .dir("./pgdata/")
            .file("./pgdata/PG_VERSION", b"16\n")
            .file("./pgdata/base/1/112", &[7u8; 1500])
            .entry("./pgdata/current", b'2', "base/1")
            .done();
        let counts = scan_bytes(archive.clone()).expect("an ordinary archive");
        assert_eq!(
            counts,
            Counts { files: 2, directories: 2, symlinks: 1, bytes: 1503, ..Counts::default() }
        );

        let dir = Dir::new();
        let target = dir.0.join("out");
        let done = extract_bytes(archive, &target).expect("unpacks");
        assert_eq!(done.written.files, 2);
        assert_eq!(done.written.bytes, 1503);
        assert_eq!(done.skipped.symlinks, 1, "a link is counted and not made");
        assert_eq!(std::fs::read(target.join("pgdata").join("PG_VERSION")).expect("read"), b"16\n");
        assert_eq!(
            dir.everything(),
            vec![
                "out",
                "out/pgdata",
                "out/pgdata/PG_VERSION",
                "out/pgdata/base",
                "out/pgdata/base/1",
                "out/pgdata/base/1/112"
            ]
        );
    }

    /// Every way a name can ask to be put somewhere else. None is sent to an
    /// engine and none is unpacked — and when unpacking is refused, nothing
    /// at all has been written outside the target.
    #[test]
    fn a_name_that_leaves_the_folder_refuses_the_whole_archive() {
        type Expected = fn(&Refusal) -> bool;
        let cases: Vec<(&str, Vec<u8>, Expected)> = vec![
            ("parent", Hostile::default().file("../escaped.txt", b"x").done(), |r| {
                matches!(r, Refusal::ClimbsOut { entry: 1 })
            }),
            (
                "parent, deep",
                Hostile::default()
                    .file("ok.txt", b"x")
                    .file("a/b/../../../escaped.txt", b"x")
                    .done(),
                |r| matches!(r, Refusal::ClimbsOut { entry: 2 }),
            ),
            ("parent, backslashes", Hostile::default().file("..\\escaped.txt", b"x").done(), |r| {
                matches!(r, Refusal::ClimbsOut { .. })
            }),
            ("absolute", Hostile::default().file("/escaped.txt", b"x").done(), |r| {
                matches!(r, Refusal::AbsoluteName { .. })
            }),
            ("absolute, backslash", Hostile::default().file("\\escaped.txt", b"x").done(), |r| {
                matches!(r, Refusal::AbsoluteName { .. })
            }),
            ("a drive", Hostile::default().file("C:\\escaped.txt", b"x").done(), |r| {
                matches!(r, Refusal::AbsoluteName { .. })
            }),
            ("a drive, relative", Hostile::default().file("C:escaped.txt", b"x").done(), |r| {
                matches!(r, Refusal::AbsoluteName { .. })
            }),
            (
                "a share",
                Hostile::default().file("\\\\server\\share\\escaped.txt", b"x").done(),
                |r| matches!(r, Refusal::AbsoluteName { .. }),
            ),
            ("a directory that climbs", Hostile::default().dir("../escaped/").done(), |r| {
                matches!(r, Refusal::ClimbsOut { .. })
            }),
            (
                "a hard link to outside",
                Hostile::default().entry("inside", b'1', "../../escaped.txt").done(),
                |r| matches!(r, Refusal::LinkClimbsOut { .. }),
            ),
            (
                "a hard link to an absolute name",
                Hostile::default().entry("inside", b'1', "/etc/shadow").done(),
                |r| matches!(r, Refusal::LinkClimbsOut { .. }),
            ),
        ];
        for (what, archive, expected) in cases {
            let refused = scan_bytes(archive.clone()).expect_err(what);
            assert!(expected(&refused), "{what}: {refused:?}");
            assert!(!refused.to_string().contains("escaped"), "{what}: the name is not repeated");

            let dir = Dir::new();
            let target = dir.0.join("deep").join("target");
            let refused = extract_bytes(archive, &target).expect_err(what);
            assert!(expected(&refused), "{what}: {refused:?}");
            let made = dir.everything();
            assert!(
                made.iter().all(|p| p == "deep" || p.starts_with("deep/target")),
                "{what}: something was written outside the target: {made:?}"
            );
            assert!(!made.iter().any(|p| p.contains("escaped")), "{what}: {made:?}");
        }
    }

    /// The classic: a link that points out of the folder, then a file
    /// written "through" it. The link is never made, so there is nothing to
    /// write through; the file lands in an ordinary folder of that name.
    #[test]
    fn a_link_out_of_the_folder_is_never_made_so_nothing_is_written_through_it() {
        let dir = Dir::new();
        let outside = dir.0.join("outside");
        std::fs::create_dir_all(&outside).expect("outside");
        let archive = Hostile::default()
            .entry("door", b'2', outside.to_str().expect("utf-8"))
            .file("door/planted.txt", b"x")
            .entry("up", b'2', "../outside")
            .file("up/planted.txt", b"x")
            .entry("hard", b'1', "door")
            .done();
        // An engine is never sent this: `door` is a link, and the next entry
        // asks to be put beneath it.
        assert_eq!(scan_bytes(archive.clone()), Err(Refusal::BeneathALink { entry: 2 }));

        let target = dir.0.join("target");
        let done = extract_bytes(archive, &target).expect("unpacks");
        assert_eq!(done.skipped.symlinks, 2);
        assert_eq!(done.skipped.hard_links, 1);
        assert_eq!(done.written.files, 2);
        assert!(
            std::fs::read_dir(&outside).expect("read").next().is_none(),
            "nothing was written through a link"
        );
        assert!(target.join("door").join("planted.txt").is_file());
        assert!(std::fs::symlink_metadata(target.join("door")).expect("meta").is_dir());
    }

    #[test]
    fn a_link_is_sent_as_it_is_and_nothing_may_be_put_beneath_one() {
        // What a volume really holds: links that are leaves, wherever they
        // point. What a link *says* is the engine's to confine.
        let honest = Hostile::default()
            .dir("releases")
            .file("releases/5/app", b"x")
            .entry("current", b'2', "releases/5")
            .entry("etc-link", b'2', "/etc")
            .entry("up", b'2', "../../outside")
            .entry("hard", b'1', "releases/5/app")
            .file("currently/not-beneath-current", b"x")
            .done();
        let counts = scan_bytes(honest).expect("links that are leaves are ordinary");
        assert_eq!((counts.symlinks, counts.hard_links, counts.files), (3, 1, 2));

        // The same link with something beneath it, however the name is
        // spelled, and whichever kind of link it is.
        for (link_kind, beneath) in [
            (b'2', "current/planted"),
            (b'2', "./current/planted"),
            (b'2', "current//deeper/planted"),
            (b'2', "current\\planted"),
            (b'1', "current/planted"),
        ] {
            let archive = Hostile::default()
                .file("target", b"x")
                .entry("./current", link_kind, "target")
                .file(beneath, b"x")
                .done();
            assert_eq!(
                scan_bytes(archive),
                Err(Refusal::BeneathALink { entry: 3 }),
                "{beneath} beneath a link of kind {}",
                link_kind as char
            );
        }
        // A folder first and a link of the same name afterwards puts nothing
        // through the link.
        let after = Hostile::default().file("x/file", b"x").entry("x", b'2', "/etc").done();
        scan_bytes(after).expect("the file was there before the link");
    }

    #[test]
    fn devices_pipes_and_kinds_nobody_knows_are_counted_and_not_made() {
        let archive = Hostile::default()
            .entry("null", b'3', "")
            .entry("disk", b'4', "")
            .entry("pipe", b'6', "")
            .entry("whatever", b'Z', "")
            .file("real.txt", b"x")
            .done();
        let counts = scan_bytes(archive.clone()).expect("names are inside");
        assert_eq!((counts.devices, counts.other, counts.files), (3, 1, 1));

        let dir = Dir::new();
        let target = dir.0.join("target");
        let done = extract_bytes(archive, &target).expect("unpacks");
        assert_eq!((done.skipped.devices, done.skipped.other), (3, 1));
        assert_eq!(dir.everything(), vec!["target", "target/real.txt"]);
    }

    /// A sparse file is the one kind of entry that unpacks to more than the
    /// archive holds. Both spellings of one are refused.
    #[test]
    fn a_sparse_file_refuses_the_whole_archive() {
        // The old GNU form: its own magic, type `S`.
        let mut gnu = header(b"sparse.bin", b'S', 512, b"");
        gnu[257..265].copy_from_slice(b"ustar  \0");
        // One block of contents, said to belong at the end of a gibibyte.
        gnu[386..397].copy_from_slice(b"07777777000");
        gnu[398..409].copy_from_slice(b"00000001000");
        gnu[483..494].copy_from_slice(b"10000000000");
        gnu[148..156].copy_from_slice(b"        ");
        let sum: u32 = gnu.iter().map(|b| u32::from(*b)).sum();
        gnu[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        let mut archive = gnu.to_vec();
        archive.extend(std::iter::repeat_n(7u8, 512));
        archive.extend(std::iter::repeat_n(0u8, 1024));
        assert_eq!(scan_bytes(archive.clone()), Err(Refusal::Sparse { entry: 1 }));
        let dir = Dir::new();
        assert_eq!(
            extract_bytes(archive, &dir.0.join("target")),
            Err(Refusal::Sparse { entry: 1 })
        );
        assert_eq!(dir.everything(), vec!["target"]);

        // Type `S` under a header that is not GNU's is not a sparse file
        // anybody can read: damaged.
        let odd = Hostile::default().entry("sparse.bin", b'S', "").done();
        assert!(matches!(scan_bytes(odd), Err(Refusal::Damaged { .. })));
    }

    /// A header may claim any size. Nothing is written for bytes that are
    /// not there, and an archive is never unpacked to more than it is long.
    #[test]
    fn an_archive_cannot_unpack_to_more_than_it_holds() {
        let huge = Hostile::default().claims("big.bin", (1 << 33) - 1).done();
        assert!(matches!(scan_bytes(huge.clone()), Err(Refusal::Damaged { .. })));
        let dir = Dir::new();
        let refused = extract_bytes(huge, &dir.0.join("target")).expect_err("refused");
        assert!(
            matches!(refused, Refusal::LargerThanItself | Refusal::Damaged { .. }),
            "{refused:?}"
        );
        assert!(
            dir.everything().iter().all(|p| p == "target"),
            "nothing was written: {:?}",
            dir.everything()
        );

        // Honest sizes, and a budget smaller than their sum.
        let two = Hostile::default().file("a", &[1u8; 600]).file("b", &[2u8; 600]).done();
        let refused =
            extract_reader(Cursor::new(two), 1000, &dir.0.join("small")).expect_err("over budget");
        assert_eq!(refused, Refusal::LargerThanItself);
        assert_eq!(std::fs::read(dir.0.join("small").join("a")).expect("a").len(), 600);
        assert!(!dir.0.join("small").join("b").exists());
    }

    #[test]
    fn nothing_that_is_already_there_is_written_over() {
        let dir = Dir::new();
        let target = dir.0.join("target");
        std::fs::create_dir_all(&target).expect("target");
        std::fs::write(target.join("mine.txt"), b"mine").expect("write");
        let archive = Hostile::default().file("mine.txt", b"theirs").done();
        let refused = extract_bytes(archive.clone(), &target).expect_err("not empty");
        assert!(matches!(refused, Refusal::Target(_)), "{refused:?}");
        assert_eq!(std::fs::read(target.join("mine.txt")).expect("read"), b"mine");

        // Within one archive: the first of a name is kept, and a name that
        // was a file cannot become a folder.
        let twice = Hostile::default()
            .file("same.txt", b"first")
            .file("same.txt", b"second")
            .file("same.txt/inside", b"x")
            .done();
        let fresh = dir.0.join("fresh");
        let done = extract_bytes(twice, &fresh).expect("unpacks");
        assert_eq!(std::fs::read(fresh.join("same.txt")).expect("read"), b"first");
        assert_eq!(done.written.files, 1);
        assert_eq!(done.unusable_names, 2);
    }

    #[test]
    fn a_name_this_computer_cannot_hold_is_skipped_not_mangled() {
        assert_eq!(component(b"data"), Some("data"));
        assert_eq!(component(b".hidden"), Some(".hidden"));
        for bad in [&b""[..], b".", b"..", b"a/b", b"a\\b", b"a\0b", b"a\nb", b"\xff\xfe"] {
            assert_eq!(component(bad), None, "{bad:?}");
        }
        if cfg!(windows) {
            for bad in ["CON", "nul", "NUL.txt", "com1", "LPT9.log", "a:b", "what?", "dot.", "sp "]
            {
                assert_eq!(component(bad.as_bytes()), None, "{bad}");
            }
            assert_eq!(component(b"console"), Some("console"));
            assert_eq!(component(b"COM10"), Some("COM10"));
        }
        let dir = Dir::new();
        let archive = Hostile::default().file("ok/\x07bell", b"x").file("ok/fine", b"x").done();
        let done = extract_bytes(archive, &dir.0.join("t")).expect("unpacks");
        assert_eq!((done.written.files, done.unusable_names), (1, 1));
    }

    #[test]
    fn something_that_is_not_a_tar_is_damaged_not_trusted() {
        assert!(matches!(
            scan_bytes(b"this is not an archive, it is a sentence".to_vec()),
            Err(Refusal::Damaged { .. })
        ));
        let mut cut = Hostile::default().file("a", &[1u8; 2000]).done();
        cut.truncate(900);
        assert!(matches!(scan_bytes(cut), Err(Refusal::Damaged { .. })));
        // Nothing at all is an archive of nothing.
        assert_eq!(scan_bytes(Vec::new()).expect("empty"), Counts::default());
    }
}
