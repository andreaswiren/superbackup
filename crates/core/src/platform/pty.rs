//! What the embedded terminal needs from the operating system, other than the
//! pseudo-terminal itself.
//!
//! The pseudo-terminal comes from `portable-pty` and lives in
//! [`crate::terminal::session`]. This file is the remainder: the handful of
//! questions that have a different answer on Windows, kept here so that
//! [`crate::terminal`] is plain portable Rust and every `cfg` in the feature
//! is in one place, in pairs.
//!
//! # Reading the environment a new login would get
//!
//! A shell started from a long-running window inherits that window's
//! environment, and the window's environment is a photograph taken when it
//! started. Install a command-line tool a minute later — `winget install
//! GitHub.cli` — and the installer adds a directory to `PATH` *in the
//! registry*, broadcasts `WM_SETTINGCHANGE`, and every already-running process
//! carries on with the old photograph. The new terminal says `gh` is "not
//! recognized as the name of a cmdlet", the user knows perfectly well they
//! just installed it, and the fix they are given by every forum is to restart
//! the application.
//!
//! So a new terminal does not use the photograph. [`registry_path`] reads the
//! two `Path` values as they are *now* — the machine's and the user's — and
//! [`crate::terminal::env`] merges them with the process's own. Only reads:
//! nothing in this module writes to the registry.
//!
//! Elsewhere there is nothing to read. A Unix login shell builds its `PATH`
//! from its own startup files every time it starts, which is the behaviour
//! Windows lacks.
//!
//! # Starting a process as an administrator, and knowing which one it was
//!
//! The second half of this file is what an administrator terminal needs from
//! Windows: the elevation prompt ([`request_elevated`]), the name of the
//! program behind a process id ([`process_image`]), noticing a process end
//! ([`wait_for_exit`]), the directories only an administrator can write to
//! ([`trusted_directories`]) and a narrower DLL search for the process that
//! ends up elevated ([`restrict_dll_search`]). Why each exists is argued in
//! [`crate::terminal::elevation`], which is the only caller; what each does
//! is documented here. Every one has a counterpart for the other platforms
//! that says "no", so that nothing above this file needs a `cfg`.

use std::path::{Path, PathBuf};

/// The two `Path` values in the registry, exactly as stored.
///
/// Unexpanded: both are normally `REG_EXPAND_SZ` and hold references such as
/// `%SystemRoot%\system32` and `%USERPROFILE%\AppData\Local\Microsoft\WindowsApps`.
/// Expansion is [`crate::terminal::env::expand`]'s job, where it can be tested
/// without a registry.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RegistryPath {
    /// `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment`.
    pub machine: Option<String>,
    /// `HKCU\Environment`.
    pub user: Option<String>,
}

/// Where the machine-wide environment is kept.
#[cfg(windows)]
const MACHINE_ENVIRONMENT: &str = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";

/// Where the per-user environment is kept.
#[cfg(windows)]
const USER_ENVIRONMENT: &str = "Environment";

/// `PATH` as a process started right now by the shell would be given it.
///
/// A value that cannot be read is `None`, and the caller falls back to what
/// this process already has: a policy that denies the read must cost the
/// freshness and nothing else.
#[cfg(windows)]
pub fn registry_path() -> RegistryPath {
    use super::win32::{Hive, RegKey};
    RegistryPath {
        machine: RegKey::open(Hive::LocalMachine, MACHINE_ENVIRONMENT)
            .and_then(|key| key.string("Path")),
        user: RegKey::open(Hive::CurrentUser, USER_ENVIRONMENT).and_then(|key| key.string("Path")),
    }
}

/// There is no registry, and a login shell rebuilds its own `PATH`.
#[cfg(not(windows))]
pub fn registry_path() -> RegistryPath {
    RegistryPath::default()
}

/// One environment variable as the registry defines it, unexpanded.
///
/// For the references inside a `Path` value that this process has never heard
/// of. An installer that sets `JAVA_HOME` and then adds `%JAVA_HOME%\bin` to
/// `Path` has written two values, and a process that predates both can expand
/// the second only by reading the first from the same place.
///
/// The user's value wins over the machine's, which is the order Windows
/// itself applies them in.
#[cfg(windows)]
pub fn registry_variable(name: &str) -> Option<String> {
    use super::win32::{Hive, RegKey};
    RegKey::open(Hive::CurrentUser, USER_ENVIRONMENT)
        .and_then(|key| key.string(name))
        .or_else(|| {
            RegKey::open(Hive::LocalMachine, MACHINE_ENVIRONMENT).and_then(|key| key.string(name))
        })
        .filter(|value| !value.is_empty())
}

/// Nothing to look up: see [`registry_path`].
#[cfg(not(windows))]
pub fn registry_variable(name: &str) -> Option<String> {
    let _ = name;
    None
}

// ---------------------------------------------------------------------------
// Administrator terminals
// ---------------------------------------------------------------------------

/// Directories that only an administrator can write to.
///
/// Asked of Windows itself and never read from the environment. An elevated
/// process started through the consent prompt is given the *user's*
/// environment, and a user can define `SystemRoot` or `ProgramFiles` for
/// themselves in `HKCU\Environment`; a path built from either is a path a
/// program running as that user chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedDirectories {
    /// `C:\Windows\System32`.
    pub system: PathBuf,
    /// `C:\Program Files`.
    pub program_files: Option<PathBuf>,
}

/// How asking for an elevated process ended.
#[derive(Debug)]
pub enum Elevated {
    /// Windows started it.
    Started(ElevatedProcess),
    /// The person said no, or closed the prompt. An answer, not a fault.
    Declined,
    /// The prompt could not be shown, or nothing was started.
    Failed(String),
}

/// A process Windows started on this one's behalf, with more rights.
pub struct ElevatedProcess {
    pid: Option<u32>,
    exited: Box<dyn Fn() -> bool + Send>,
}

impl std::fmt::Debug for ElevatedProcess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ElevatedProcess").field("pid", &self.pid).finish_non_exhaustive()
    }
}

impl ElevatedProcess {
    /// Its process id, where Windows would say.
    ///
    /// Reliable for as long as this value is alive: it holds the process
    /// open, and an id cannot be given to another process while it does.
    pub fn pid(&self) -> Option<u32> {
        self.pid
    }

    pub fn has_exited(&self) -> bool {
        (self.exited)()
    }
}

/// Start `executable` with `arguments` behind the elevation prompt.
///
/// Blocks for as long as the prompt is on screen, so it is called from a
/// thread that may wait. The new process gets a hidden window: it is a
/// console program with nothing to say.
///
/// `arguments` is one string, as Windows wants it. Whoever builds it is
/// responsible for what is in it; see
/// [`crate::terminal::elevation::host_arguments`].
#[cfg(windows)]
pub fn request_elevated(executable: &Path, arguments: &str) -> Elevated {
    imp::request_elevated(executable, arguments)
}

/// There is no elevation prompt to raise. `sudo`, inside a terminal, is how
/// this is done elsewhere.
#[cfg(not(windows))]
pub fn request_elevated(executable: &Path, arguments: &str) -> Elevated {
    let _ = (executable, arguments);
    Elevated::Failed("Administrator terminals are only available on Windows.".into())
}

/// The full path of the program a process is running.
///
/// `None` when the process has gone or may not be asked about.
#[cfg(windows)]
pub fn process_image(pid: u32) -> Option<PathBuf> {
    imp::process_image(pid)
}

/// Not needed anywhere but Windows, and so not answered.
#[cfg(not(windows))]
pub fn process_image(pid: u32) -> Option<PathBuf> {
    let _ = pid;
    None
}

/// Block until the process with this id has exited.
///
/// False, at once, when it cannot be watched — it has already gone, or it
/// belongs to somebody this process may not open. The caller must have
/// another way of noticing, and does.
#[cfg(windows)]
pub fn wait_for_exit(pid: u32) -> bool {
    imp::wait_for_exit(pid)
}

/// See the Windows version. Nothing here calls it.
#[cfg(not(windows))]
pub fn wait_for_exit(pid: u32) -> bool {
    let _ = pid;
    false
}

/// Where Windows keeps itself and its programs. `None` if it will not say.
#[cfg(windows)]
pub fn trusted_directories() -> Option<TrustedDirectories> {
    imp::trusted_directories()
}

/// There are none to name: nothing is started elevated here.
#[cfg(not(windows))]
pub fn trusted_directories() -> Option<TrustedDirectories> {
    None
}

/// From now on, load libraries by bare name from the system directory only.
///
/// For the process that runs elevated. `portable-pty` asks for `conpty.dll`
/// by bare name, in preference to the system's own pseudoconsole, and a bare
/// name is looked for beside the executable and in the current directory
/// before it is looked for in `System32`. After this call it is looked for
/// in `System32` and nowhere else.
///
/// False if Windows refused, which it does not on any version that has a
/// pseudoconsole at all.
#[cfg(windows)]
pub fn restrict_dll_search() -> bool {
    imp::restrict_dll_search()
}

/// Nothing to restrict, and nothing elevated to restrict it for.
#[cfg(not(windows))]
pub fn restrict_dll_search() -> bool {
    true
}

#[cfg(windows)]
mod imp {
    use super::{Elevated, ElevatedProcess, TrustedDirectories};
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::{Path, PathBuf};

    use windows::core::{GUID, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_CANCELLED, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::System::LibraryLoader::{
        SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    use windows::Win32::System::Threading::{
        GetProcessId, OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject, INFINITE,
        PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_ProgramFiles, FOLDERID_System, SHGetKnownFolderPath, ShellExecuteExW,
        KF_FLAG_DEFAULT, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    use crate::platform::win32::wide;

    /// A process handle, closed when this is dropped.
    struct Process(HANDLE);

    // SAFETY: a process handle names a kernel object. Nothing about it is
    // tied to the thread that opened it, and the only calls made through it
    // (`WaitForSingleObject`, `GetProcessId`, `QueryFullProcessImageNameW`)
    // are documented as callable from any thread.
    unsafe impl Send for Process {}

    impl Process {
        fn has_exited(&self) -> bool {
            // SAFETY: the handle is open for as long as `self` exists.
            unsafe { WaitForSingleObject(self.0, 0) != WAIT_TIMEOUT }
        }
    }

    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: the handle was returned open by the call that built
            // this value and is closed nowhere else.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    pub fn request_elevated(executable: &Path, arguments: &str) -> Elevated {
        let verb = wide("runas");
        let file = wide(executable);
        let parameters = wide(arguments);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            // The process handle is wanted back, so that the process which
            // later connects can be recognised as this one. `NOASYNC`
            // because the calling thread exists only to make this call and
            // would otherwise be allowed to exit while the shell is still
            // working on it.
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
            lpVerb: PCWSTR(verb.as_ptr()),
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(parameters.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        // SAFETY: `info` is fully initialised with its own size, and the
        // three strings it points at are null-terminated and outlive the
        // call. There is no owner window, which is allowed.
        let outcome = unsafe { ShellExecuteExW(&mut info) };
        match outcome {
            Ok(()) if !info.hProcess.is_invalid() => {
                let process = Process(info.hProcess);
                // SAFETY: the handle is open; see `Process`.
                let pid = unsafe { GetProcessId(process.0) };
                Elevated::Started(ElevatedProcess {
                    pid: (pid != 0).then_some(pid),
                    exited: Box::new(move || process.has_exited()),
                })
            }
            Ok(()) => Elevated::Failed(
                "Windows accepted the request for an administrator terminal and then started \
                 nothing."
                    .into(),
            ),
            // The person clicking No. Windows reports it as an error; it is
            // an answer.
            Err(error) if error.code() == ERROR_CANCELLED.to_hresult() => Elevated::Declined,
            Err(error) => {
                Elevated::Failed(format!("The administrator prompt could not be shown: {error}"))
            }
        }
    }

    pub fn process_image(pid: u32) -> Option<PathBuf> {
        // SAFETY: no pointers are passed. A handle that comes back is owned
        // by `Process` from the next line on.
        let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let process = Process(handle);
        // The longest path Windows has.
        let mut buffer = vec![0u16; 32_768];
        let mut length = buffer.len() as u32;
        // SAFETY: `buffer` is `length` wide characters long and outlives the
        // call, which writes at most that many and reports how many it did.
        unsafe {
            QueryFullProcessImageNameW(
                process.0,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut length,
            )
        }
        .ok()?;
        let length = (length as usize).min(buffer.len());
        Some(PathBuf::from(OsString::from_wide(&buffer[..length])))
    }

    pub fn wait_for_exit(pid: u32) -> bool {
        // SAFETY: as in `process_image`.
        let Ok(handle) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }) else {
            return false;
        };
        let process = Process(handle);
        // SAFETY: the handle is open for the whole of the wait.
        unsafe { WaitForSingleObject(process.0, INFINITE) == WAIT_OBJECT_0 }
    }

    fn known_folder(id: &GUID) -> Option<PathBuf> {
        // SAFETY: `id` is a valid GUID for the length of the call. On
        // success the result is a null-terminated string that this function
        // owns and frees below, after copying it.
        let raw = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok()?;
        // SAFETY: `raw` is non-null and null-terminated, per the above.
        let path = PathBuf::from(OsString::from_wide(unsafe { raw.as_wide() }));
        // SAFETY: allocated by the shell with `CoTaskMemAlloc`, freed once.
        unsafe { CoTaskMemFree(Some(raw.0.cast_const().cast())) };
        Some(path).filter(|path| path.is_absolute())
    }

    pub fn trusted_directories() -> Option<TrustedDirectories> {
        Some(TrustedDirectories {
            system: known_folder(&FOLDERID_System)?,
            program_files: known_folder(&FOLDERID_ProgramFiles),
        })
    }

    pub fn restrict_dll_search() -> bool {
        // SAFETY: takes a flag and no memory.
        unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) }.is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The directories are Windows' own answer, and they are where Windows
    /// is — not wherever an environment variable says.
    #[test]
    fn the_trusted_directories_are_absolute_and_hold_the_shells_windows_ships() {
        let Some(dirs) = trusted_directories() else {
            assert_ne!(std::env::consts::OS, "windows", "Windows would not say where it is");
            return;
        };
        assert!(dirs.system.is_absolute());
        assert!(dirs.system.join("cmd.exe").is_file(), "{}", dirs.system.display());
        let program_files = dirs.program_files.expect("a Program Files directory");
        assert!(program_files.is_dir());
    }

    /// The one process whose program is known for certain is this one.
    #[test]
    fn a_process_is_identified_by_the_program_it_runs() {
        let image = process_image(std::process::id());
        if cfg!(windows) {
            let image = image.expect("this process can be asked about itself");
            let this = std::env::current_exe().expect("this program's path");
            assert_eq!(
                std::fs::canonicalize(image).expect("a real file"),
                std::fs::canonicalize(this).expect("a real file")
            );
        } else {
            assert_eq!(image, None);
        }
    }

    /// Process ids are multiples of four on Windows, so this one is nobody.
    #[test]
    fn a_process_that_does_not_exist_cannot_be_identified_or_waited_for() {
        assert_eq!(process_image(0xFFFF_FFF1), None);
        assert!(!wait_for_exit(0xFFFF_FFF1));
    }

    /// Nothing is started: the request is refused before a prompt exists.
    #[test]
    fn nothing_is_elevated_where_there_is_no_elevation_prompt() {
        if cfg!(windows) {
            return;
        }
        let outcome = request_elevated(Path::new("/bin/true"), "");
        assert!(matches!(outcome, Elevated::Failed(_)), "{outcome:?}");
    }

    /// Reading is all this does, and reading must not fail.
    ///
    /// The machine `Path` exists on every Windows installation there has ever
    /// been, so its absence would mean the read is broken rather than that
    /// the value is missing. Elsewhere the answer is "nothing", always.
    #[test]
    fn the_registry_path_is_read_where_there_is_one_and_absent_where_there_is_not() {
        let path = registry_path();
        if cfg!(windows) {
            let machine = path.machine.expect("every Windows machine has a machine Path");
            assert!(
                machine.to_ascii_lowercase().contains("system32"),
                "the machine Path does not mention system32: {machine}"
            );
        } else {
            assert_eq!(path, RegistryPath::default());
        }
    }

    /// A variable nobody defined is not an empty string.
    #[test]
    fn a_variable_the_registry_does_not_define_is_absent() {
        assert_eq!(registry_variable("SUPERBACKUP_NO_SUCH_VARIABLE_7f3a"), None);
    }
}
