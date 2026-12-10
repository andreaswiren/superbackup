//! The environment a new terminal starts with.
//!
//! # The bug this exists for
//!
//! A terminal opened inside a window that has been running since Monday is
//! handed Monday's `PATH`. A command-line tool installed on Wednesday put its
//! directory into the registry, not into the memory of processes that were
//! already running, so the terminal reports that the command does not exist —
//! to somebody who has just watched it install. Every other terminal on the
//! machine, started fresh from the shell, finds it. That difference is
//! invisible, and the usual advice ("restart the application") is advice to
//! work around a bug.
//!
//! So `PATH` for a new terminal is rebuilt from where Windows keeps it:
//! the machine's value, then the user's, exactly as a new login would compose
//! them, and then whatever this process has that neither mentions.
//!
//! # Why the process's own entries are kept, and why last
//!
//! Keeping them is the conservative half: a launcher or a portable install may
//! have put a directory on this process's `PATH` that is recorded nowhere
//! else, and a terminal in which something that worked a minute ago in the
//! same window has stopped working is a worse surprise than a stale entry.
//!
//! Putting them last is the other half. The registry's order is the order the
//! user (or their installers) arranged, and it is what every other new
//! terminal on the machine gets. A stale copy of that same list, inherited
//! through this process, must not be able to outrank it — otherwise removing
//! or reordering an entry in the registry would have no effect here either,
//! which is the original bug wearing a different hat.
//!
//! # Only `PATH`
//!
//! Other variables are inherited as they are. Rebuilding the whole block from
//! the registry is what a login does, but a login also adds volatile values
//! that are not there to be read (`USERPROFILE`, `APPDATA`, `SESSIONNAME`),
//! and the machine hive defines `TEMP` and `USERNAME` for the SYSTEM account,
//! not for the person at the keyboard. Getting that subtly wrong breaks every
//! program in the terminal; getting `PATH` right fixes the complaint.
//!
//! # Everything here is a pure function
//!
//! [`expand`] and [`merge_path`] take strings and return strings. The registry
//! is read by [`crate::platform::pty`], and [`child_environment`] is the one
//! place the two meet. The tests therefore never touch a registry, and run the
//! Windows rules on every platform.

use std::ffi::{OsStr, OsString};

use crate::platform::pty::RegistryPath;

/// How deep a reference to a reference to a reference is followed.
///
/// `Path` naming `%JAVA_HOME%`, which names `%ProgramFiles%`, is two. Four is
/// generous, and a bound at all is what stops `A=%B%`, `B=%A%` from being a
/// stack overflow somebody can cause by editing their own environment.
const MAX_REFERENCE_DEPTH: u8 = 4;

/// What every terminal is told about the thing it is running in.
///
/// `COLORTERM` is the convention programs check before emitting 24-bit colour,
/// and `TERM_PROGRAM` lets a prompt or a script tell this terminal from
/// another without guessing from the window title.
const ALWAYS: [(&str, &str); 2] = [("COLORTERM", "truecolor"), ("TERM_PROGRAM", "superbackup")];

/// What `TERM` says on platforms where programs read it.
///
/// The emulator implements the common subset of xterm, and `xterm-256color`
/// is the entry every system ships. Not set on Windows: console programs
/// there do not consult it, and the ones that do (the MSYS tools bundled with
/// Git) choose a better default for a pseudoconsole than a name borrowed from
/// another platform's terminfo.
const UNIX_TERM: (&str, &str) = ("TERM", "xterm-256color");

/// Replace `%NAME%` references the way Windows does.
///
/// A reference to something `lookup` does not know is left exactly as written,
/// percent signs included — which is what `ExpandEnvironmentStrings` does, and
/// the only behaviour that keeps a path containing a literal `%` intact. A
/// lone `%` is a lone `%`.
///
/// One pass: a replacement's own text is not scanned again. Following a
/// reference into another reference is the caller's decision, with a depth
/// limit; see [`child_environment`].
pub fn expand(value: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(open) = rest.find('%') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let replaced = after.find('%').and_then(|close| {
            let name = &after[..close];
            // `%%` is not a reference to a variable with no name.
            if name.is_empty() {
                return None;
            }
            lookup(name).map(|replacement| (replacement, close))
        });
        match replaced {
            Some((replacement, close)) => {
                out.push_str(&replacement);
                rest = &after[close + 1..];
            }
            None => {
                // Not a reference after all. Keep the sign and carry on from
                // the next character, so that the `%` which failed to close
                // this one can still open the next.
                out.push('%');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Join several `PATH` values into one, in order, without repeats.
///
/// Earlier lists win: an entry keeps the position and the spelling of its
/// first appearance. Two entries are the same directory when they differ only
/// in case, in surrounding quotes or spaces, or in a trailing separator —
/// `C:\Tools\` and `"c:\tools"` are one folder to Windows, and a `PATH` that
/// lists it twice is merely longer.
///
/// Empty entries are dropped rather than preserved. On Windows an empty
/// element means "the current directory", which nobody types on purpose and
/// which is how a stray `;;` turns into running whatever is in the folder the
/// terminal happens to be in.
pub fn merge_path(lists: &[&str], separator: char) -> String {
    let mut seen: Vec<String> = Vec::new();
    let mut out: Vec<&str> = Vec::new();
    for list in lists {
        for entry in list.split(separator) {
            let entry = entry.trim();
            let key = path_key(entry);
            if key.is_empty() || seen.contains(&key) {
                continue;
            }
            seen.push(key);
            out.push(entry);
        }
    }
    out.join(&separator.to_string())
}

/// What two spellings of one directory have in common.
fn path_key(entry: &str) -> String {
    let unquoted = entry.trim().trim_matches('"').trim();
    // `C:\` keeps its separator: without it the entry means "the current
    // directory on drive C", which is a different place.
    let is_root = unquoted.len() <= 3 && unquoted.ends_with([':', '\\', '/']);
    let trimmed = if is_root { unquoted } else { unquoted.trim_end_matches(['\\', '/']) };
    trimmed.to_lowercase()
}

/// `PATH` for a new terminal, from the registry's two values and this
/// process's own.
///
/// `process` and `registry_variable` are the two places a `%NAME%` can be
/// resolved from, in that order. This process's value wins because it is what
/// the child will actually be given for that variable; the registry is asked
/// only about names this process has never had, which is exactly the
/// installed-a-minute-ago case.
///
/// `None` when the registry had nothing to say, and the caller should leave
/// `PATH` alone.
pub fn fresh_path(
    registry: &RegistryPath,
    process_path: Option<&str>,
    process: &dyn Fn(&str) -> Option<String>,
    registry_variable: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    if registry.machine.is_none() && registry.user.is_none() {
        return None;
    }
    let resolve = |raw: &str| expand_deep(raw, process, registry_variable, MAX_REFERENCE_DEPTH);
    let machine = registry.machine.as_deref().map(resolve).unwrap_or_default();
    let user = registry.user.as_deref().map(resolve).unwrap_or_default();
    Some(merge_path(&[&machine, &user, process_path.unwrap_or_default()], ';'))
}

/// [`expand`], following registry references to a bounded depth.
fn expand_deep(
    value: &str,
    process: &dyn Fn(&str) -> Option<String>,
    registry_variable: &dyn Fn(&str) -> Option<String>,
    depth: u8,
) -> String {
    expand(value, &|name| {
        process(name).or_else(|| {
            if depth == 0 {
                return None;
            }
            registry_variable(name)
                .map(|raw| expand_deep(&raw, process, registry_variable, depth - 1))
        })
    })
}

/// The whole environment for a new terminal.
///
/// This process's environment, with `PATH` rebuilt where there is a registry
/// to rebuild it from, the terminal's own markers added, and then `extra` on
/// top — so a caller that sets a variable gets the last word.
pub fn child_environment(extra: &[(String, String)]) -> Vec<(OsString, OsString)> {
    let base: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let registry = crate::platform::pty::registry_path();
    compose(base, &registry, &crate::platform::pty::registry_variable, extra, cfg!(windows))
}

/// [`child_environment`] with every input named, so that it can be tested.
///
/// `windows` selects the Windows rules — names compared without regard to
/// case, `PATH` rebuilt, no `TERM` — independently of the platform this was
/// compiled for.
pub fn compose(
    mut env: Vec<(OsString, OsString)>,
    registry: &RegistryPath,
    registry_variable: &dyn Fn(&str) -> Option<String>,
    extra: &[(String, String)],
    windows: bool,
) -> Vec<(OsString, OsString)> {
    if windows {
        let snapshot = env.clone();
        let process = |name: &str| get(&snapshot, name, true);
        let process_path = get(&snapshot, "PATH", true);
        if let Some(path) =
            fresh_path(registry, process_path.as_deref(), &process, registry_variable)
        {
            set(&mut env, "Path", &path, true);
        }
    } else {
        set(&mut env, UNIX_TERM.0, UNIX_TERM.1, false);
    }
    for (name, value) in ALWAYS {
        set(&mut env, name, value, windows);
    }
    for (name, value) in extra {
        set(&mut env, name, value, windows);
    }
    env
}

fn same_name(a: &OsStr, b: &str, ignore_case: bool) -> bool {
    match a.to_str() {
        Some(a) if ignore_case => a.eq_ignore_ascii_case(b),
        Some(a) => a == b,
        None => false,
    }
}

fn get(env: &[(OsString, OsString)], name: &str, ignore_case: bool) -> Option<String> {
    env.iter()
        .find(|(key, _)| same_name(key, name, ignore_case))
        .map(|(_, value)| value.to_string_lossy().into_owned())
}

/// Set a variable, replacing whatever spelling of its name is already there.
///
/// The existing spelling is kept. Windows shows `Path` where a Unix habit
/// writes `PATH`, the two are one variable, and an environment block holding
/// both is a coin toss as to which one a child reads.
fn set(env: &mut Vec<(OsString, OsString)>, name: &str, value: &str, ignore_case: bool) {
    match env.iter_mut().find(|(key, _)| same_name(key, name, ignore_case)) {
        Some((_, existing)) => *existing = value.into(),
        None => env.push((name.into(), value.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |name| {
            pairs.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, v)| v.to_string())
        }
    }

    fn os(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs.iter().map(|(k, v)| (OsString::from(k), OsString::from(v))).collect()
    }

    #[test]
    fn a_reference_is_replaced_and_everything_around_it_is_kept() {
        let vars = [("SystemRoot", r"C:\WINDOWS"), ("USERPROFILE", r"C:\Users\ada")];
        assert_eq!(
            expand(r"%SystemRoot%\system32;%USERPROFILE%\bin;D:\plain", &lookup(&vars)),
            r"C:\WINDOWS\system32;C:\Users\ada\bin;D:\plain"
        );
    }

    /// Names are looked up however the caller's `lookup` compares them, and
    /// Windows compares them without regard to case.
    #[test]
    fn a_reference_in_another_case_is_the_same_reference() {
        let vars = [("SystemRoot", r"C:\WINDOWS")];
        assert_eq!(expand("%SYSTEMROOT%", &lookup(&vars)), r"C:\WINDOWS");
    }

    /// What Windows does, and the only thing that keeps a literal `%` alive.
    #[test]
    fn a_reference_to_nothing_is_left_exactly_as_written() {
        let vars = [("A", "1")];
        assert_eq!(expand(r"C:\%NOPE%\bin", &lookup(&vars)), r"C:\%NOPE%\bin");
        assert_eq!(expand("100%", &lookup(&vars)), "100%");
        assert_eq!(expand("%%", &lookup(&vars)), "%%");
        assert_eq!(expand("", &lookup(&vars)), "");
    }

    /// The `%` that failed to close one reference can open the next.
    #[test]
    fn an_unmatched_percent_does_not_swallow_the_reference_after_it() {
        let vars = [("A", "1")];
        assert_eq!(expand("50%%A%", &lookup(&vars)), "50%1");
        assert_eq!(expand("%NOPE%A%", &lookup(&vars)), "%NOPE1");
    }

    /// One pass. A value that happens to contain percent signs is data.
    #[test]
    fn a_replacement_is_not_expanded_again() {
        let vars = [("A", "%B%"), ("B", "never")];
        assert_eq!(expand("%A%", &lookup(&vars)), "%B%");
    }

    #[test]
    fn merging_keeps_the_first_position_and_the_first_spelling() {
        assert_eq!(
            merge_path(&[r"C:\WINDOWS\system32;C:\Tools", r"c:\tools\;D:\New", r"C:\Old"], ';'),
            r"C:\WINDOWS\system32;C:\Tools;D:\New;C:\Old"
        );
    }

    /// The case the whole module is for: the registry knows about a directory
    /// this process has never seen.
    #[test]
    fn a_directory_only_the_registry_knows_about_is_found() {
        let stale = r"C:\WINDOWS\system32;C:\Program Files\Git\cmd";
        let machine = r"C:\WINDOWS\system32;C:\Program Files\Git\cmd;C:\Program Files\GitHub CLI\";
        let merged = merge_path(&[machine, "", stale], ';');
        assert!(merged.contains(r"C:\Program Files\GitHub CLI"), "{merged}");
        assert_eq!(merged.matches("system32").count(), 1, "{merged}");
    }

    /// An empty element means "the current directory" to Windows.
    #[test]
    fn an_empty_entry_never_survives_a_merge() {
        assert_eq!(merge_path(&[r";;C:\a; ;", r";C:\b;"], ';'), r"C:\a;C:\b");
        assert_eq!(merge_path(&["", ""], ';'), "");
    }

    #[test]
    fn quotes_spaces_and_trailing_separators_do_not_make_a_second_directory() {
        assert_eq!(merge_path(&[r#""C:\Program Files\X""#, r" c:\program files\x\ "], ';'), {
            r#""C:\Program Files\X""#
        });
    }

    /// `C:` and `C:\` are different places, and neither is `C:\x`.
    #[test]
    fn a_drive_root_keeps_its_separator() {
        assert_eq!(merge_path(&[r"C:\;C:;C:\x"], ';'), r"C:\;C:;C:\x");
    }

    #[test]
    fn the_registry_order_outranks_the_inherited_one() {
        let registry = RegistryPath {
            machine: Some(r"%SystemRoot%\system32;C:\Machine".into()),
            user: Some(r"%USERPROFILE%\bin".into()),
        };
        let vars = [("SystemRoot", r"C:\WINDOWS"), ("USERPROFILE", r"C:\Users\ada")];
        let path = fresh_path(
            &registry,
            Some(r"C:\Portable;C:\Users\ada\bin;C:\WINDOWS\system32"),
            &lookup(&vars),
            &|_| None,
        )
        .expect("a registry value was given");
        assert_eq!(path, r"C:\WINDOWS\system32;C:\Machine;C:\Users\ada\bin;C:\Portable");
    }

    /// `JAVA_HOME` set by an installer after this process started.
    #[test]
    fn a_variable_only_the_registry_defines_is_followed_into_the_registry() {
        let registry = RegistryPath { machine: Some(r"%JAVA_HOME%\bin".into()), user: None };
        let process = [("ProgramFiles", r"C:\Program Files")];
        let in_registry = [("JAVA_HOME", r"%ProgramFiles%\Java\jdk-21")];
        let path = fresh_path(&registry, None, &lookup(&process), &lookup(&in_registry))
            .expect("a registry value was given");
        assert_eq!(path, r"C:\Program Files\Java\jdk-21\bin");
    }

    /// Somebody can write `A=%B%` and `B=%A%` into their own environment.
    #[test]
    fn variables_that_refer_to_each_other_end_rather_than_recurse_for_ever() {
        let registry = RegistryPath { machine: Some("%A%".into()), user: None };
        let in_registry = [("A", "%B%"), ("B", "%A%")];
        let path = fresh_path(&registry, None, &|_| None, &lookup(&in_registry))
            .expect("a registry value was given");
        assert!(path.starts_with('%') && path.ends_with('%'), "{path}");
    }

    /// No registry, no opinion: `PATH` is left for the caller to inherit.
    #[test]
    fn with_nothing_in_the_registry_the_path_is_not_rebuilt() {
        assert_eq!(fresh_path(&RegistryPath::default(), Some("/usr/bin"), &|_| None, &|_| None), {
            None
        });
    }

    /// The child must not be handed both `Path` and `PATH`.
    #[test]
    fn on_windows_the_path_is_replaced_under_the_name_it_already_has() {
        let registry = RegistryPath { machine: Some(r"C:\New".into()), user: None };
        let env = compose(
            os(&[("PATH", r"C:\Old"), ("USERNAME", "ada")]),
            &registry,
            &|_| None,
            &[],
            true,
        );
        let paths: Vec<_> =
            env.iter().filter(|(k, _)| k.to_string_lossy().eq_ignore_ascii_case("path")).collect();
        assert_eq!(paths.len(), 1, "{env:?}");
        assert_eq!(paths[0].0, OsString::from("PATH"));
        assert_eq!(paths[0].1, OsString::from(r"C:\New;C:\Old"));
        assert!(!env.iter().any(|(k, _)| k == "TERM"), "TERM is not set on Windows");
    }

    #[test]
    fn elsewhere_the_path_is_inherited_and_term_is_named() {
        let registry = RegistryPath { machine: Some("ignored".into()), user: None };
        let env = compose(os(&[("PATH", "/usr/bin:/bin")]), &registry, &|_| None, &[], false);
        assert_eq!(get(&env, "PATH", false).as_deref(), Some("/usr/bin:/bin"));
        assert_eq!(get(&env, "TERM", false).as_deref(), Some("xterm-256color"));
        assert_eq!(get(&env, "COLORTERM", false).as_deref(), Some("truecolor"));
    }

    #[test]
    fn what_the_caller_sets_has_the_last_word() {
        let extra = [("TERM_PROGRAM".to_string(), "mine".to_string())];
        let env = compose(os(&[]), &RegistryPath::default(), &|_| None, &extra, false);
        assert_eq!(get(&env, "TERM_PROGRAM", false).as_deref(), Some("mine"));
        assert_eq!(env.iter().filter(|(k, _)| k == "TERM_PROGRAM").count(), 1);
    }
}
