//! Finding and stopping the processes that belong to a profile.
//!
//! Three things learned the hard way, all encoded here:
//!  1. Chromium propagates `--user-data-dir=` to every child process, so the flag's presence proves
//!     nothing about *which* profile owns a process — only the resolved value does.
//!  2. Matching that value as a substring is wrong: `…/work` is a prefix of `…/work2/data`, which
//!     made the shell version report stopped profiles as running.
//!  3. On Windows `sysinfo` returns an EMPTY command line for processes we lack rights to inspect.
//!     Empty must mean "unknown", never "not running" — otherwise we delete a live profile.
use crate::Error;
use std::path::Path;
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System};

pub struct Sweep {
    pub pids: Vec<u32>,
    /// How many of them are background programs (`homes_at`), which the app may leave behind when
    /// the person closes it.
    pub helpers: usize,
    /// The app's main process. Chromium tags every child with `--type=`, so the one without it is
    /// the parent — and it is the only one worth asking to quit. Signalling the helpers instead just
    /// makes the parent respawn them.
    pub main: Option<u32>,
    /// Processes we could see but not read the command line of, AND whose executable could be
    /// this profile's app. Non-zero means "I cannot be sure this profile is stopped", and
    /// destructive operations must refuse.
    pub opaque: usize,
    /// Their executable names — so a refusal can say what it is waiting on instead of a bare count.
    pub opaque_names: Vec<String>,
}

impl Sweep {
    /// Is the app itself open, not just something it left behind? This is what a person calls
    /// running, and what decides whether the profile can be opened; whoever touches its files asks
    /// `is_running`.
    pub fn is_open(&self) -> bool {
        self.pids.len() > self.helpers
    }
    pub fn is_running(&self) -> bool {
        !self.pids.is_empty()
    }
    pub fn is_certain(&self) -> bool {
        self.opaque == 0
    }
}

#[cfg(test)]
fn arg_matches(arg: &str, data_dir: &str) -> bool {
    // exact value match, not a prefix: the flag is `--user-data-dir=<value>` and nothing may follow
    match arg.strip_prefix("--user-data-dir=") {
        Some(v) => paths_equal(v, data_dir),
        None => false,
    }
}

/// Compare paths without demanding they exist. macOS hands out `/tmp` and `/private/tmp` for the same
/// place, and Windows is case-insensitive, so a plain string compare gives false negatives.
fn paths_equal(a: &str, b: &str) -> bool {
    let norm = |s: &str| {
        let p = Path::new(s);
        let c = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        let s = c.to_string_lossy().trim_end_matches(['/', '\\']).to_string();
        if cfg!(target_os = "windows") { s.to_lowercase() } else { s }
    };
    norm(a) == norm(b)
}

/// Could a process with this executable name be an instance of `app`?
///
/// Asked only about processes whose arguments cannot be read — on Windows, an elevated process
/// of the same user. Counting EVERY such process as a possible match meant one elevated program
/// of any kind (Task Manager run as admin, an installer) made every profile of every app
/// "uncertain", and clone, rename and delete all refused. It surfaced when GitHub's Windows
/// image started carrying such a process.
///
/// The test is generous on purpose: any word of three letters or more from the app's key that
/// appears in the executable name. `Edge` catches `msedge.exe`, `google-chrome` catches
/// `chrome.exe`, `Telegram Desktop` catches `Telegram.exe`. A false match only makes us more
/// careful; a key with no usable word matches everything, which is the old, safe behaviour.
pub fn could_be(app_key: &str, process_name: &str) -> bool {
    let exe = process_name.to_lowercase();
    let exe = exe.strip_suffix(".exe").unwrap_or(&exe);
    let key = app_key.to_lowercase();
    let mut words = key.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() >= 3).peekable();
    if words.peek().is_none() {
        return true;
    }
    words.any(|w| exe.contains(w))
}

/// The app a profile data directory belongs to, read from its layout
/// (`…/Profiles/<app>/<profile>/data`). Empty when the path is not shaped like that, which makes
/// `could_be` match everything — a path we do not understand gets the cautious answer.
fn app_of(data_dir: &Path) -> String {
    data_dir
        .parent()
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// Is this one of the background programs of a Hermes profile? They carry the profile only in their
/// environment, and outlive the window by some seconds while still writing to its folder: a profile
/// moved to the Trash in that time would get a new folder at its old place. Seen 2026-12-19.
fn homes_at(env: &[std::ffi::OsString], home: Option<&Path>) -> bool {
    let Some(home) = home else { return false };
    env.iter()
        .filter_map(|e| e.to_str()?.strip_prefix("HERMES_HOME="))
        .any(|v| paths_equal(v, &home.to_string_lossy()))
}

/// The helper of a Grok Build profile, by the number it writes into its own folder. It stays after the
/// window closes until it is asked to quit, and it renames itself, which spoils its arguments and
/// environment for anyone reading them (seen 2026-12-20). The number may have passed to another
/// program since, so `is_grok_helper` looks at the program too.
fn grok_helper(data_dir: &Path) -> Option<u32> {
    let b = std::fs::read(data_dir.join(crate::launch::GROK_HOME_DIR).join("daemon.json")).ok()?;
    u32::try_from(serde_json::from_slice::<serde_json::Value>(&b).ok()?["pid"].as_u64()?).ok()
}

fn is_grok_helper(exe: &Path, first_arg: &str) -> bool {
    let exe = exe.to_string_lossy().to_lowercase();
    first_arg.trim_end() == "grok-agents" || exe.contains("grok build") || exe.contains("cursor")
}

/// Chromium's crash reporter for this profile. It names the profile only as the place of its reports,
/// and QoderWork leaves it behind when it quits (seen 2026-12-20).
fn is_crash_handler(args: &[String], data_dir: &Path) -> bool {
    args.iter().filter_map(|a| a.strip_prefix("--database=")).any(|v| {
        Path::new(v).parent().is_some_and(|d| paths_equal(&d.to_string_lossy(), &data_dir.to_string_lossy()))
    })
}

/// A program that lives in the profile's own folder: OpenCode downloads its service into its home, and
/// that can go on running after the window is closed (seen 2026-12-20).
fn lives_in(exe: &Path, data_dir: &Path) -> bool {
    let Some(profile) = data_dir.parent() else { return false };
    exe.starts_with(profile) || profile.canonicalize().is_ok_and(|p| exe.starts_with(p))
}

/// Are these two programs parts of one app? The same bundle on macOS, the same folder elsewhere.
fn same_app(a: &Path, b: &Path) -> bool {
    fn root(p: &Path) -> Option<&Path> {
        p.ancestors().filter(|d| d.extension().is_some_and(|e| e == "app")).last().or_else(|| p.parent())
    }
    root(a).is_some() && root(a) == root(b)
}

pub fn sweep(data_dir: &Path) -> Sweep {
    let want = data_dir.to_string_lossy().to_string();
    let app = app_of(data_dir);
    let hermes_home = Some(data_dir.join(crate::launch::HERMES_HOME_DIR)).filter(|d| d.is_dir());
    let grok = grok_helper(data_dir);
    let mut sys = System::new_with_specifics(
        RefreshKind::new().with_processes(ProcessRefreshKind::everything()),
    );
    sys.refresh_processes(ProcessesToUpdate::All, true);

    // Only processes belonging to US can ever be our profile, and only those are worth flagging as
    // uninspectable. Without this every stopped profile reads "unknown" on macOS, where root daemons
    // are permanently unreadable and always present.
    let me = sysinfo::get_current_pid().ok().and_then(|p| sys.process(p)).and_then(|p| p.user_id().cloned());

    let mut pids = Vec::new();
    let mut helpers = 0;
    let mut main: Option<u32> = None;
    let mut opaque = 0usize;
    let mut opaque_names = Vec::new();
    let mut children = Vec::new();
    for (pid, p) in sys.processes() {
        // An app that has just quit leaves zombies for a moment, and a zombie's arguments read empty:
        // counted as unreadable, they made Trash refuse a clone that was stopped (OpenCode, Linux, 2026-12-20).
        if p.status() == sysinfo::ProcessStatus::Zombie {
            continue;
        }
        let cmd = p.cmd();
        if cmd.is_empty() {
            // Visible process, unreadable arguments. On Windows this is how an elevated app of the
            // same user appears, and it is silent — count it rather than assuming innocence, but
            // only if it could be this app at all.
            let name = p.name().to_string_lossy().to_string();
            if me.is_some() && p.user_id() == me.as_ref() && could_be(&app, &name) {
                opaque += 1;
                opaque_names.push(name);
            }
            continue;
        }
        let args = crate::adapter::unsquash(cmd.iter().map(|a| a.to_string_lossy().to_string()).collect());
        if crate::adapter::cmd_matches(&args, &want, paths_equal) {
            if !crate::adapter::is_child(&args) {
                main = Some(pid.as_u32());
            } else {
                children.push(p);
            }
            pids.push(pid.as_u32());
        } else if is_crash_handler(&args, data_dir)
            || p.exe().is_some_and(|e| lives_in(e, data_dir))
            || homes_at(p.environ(), hermes_home.as_deref())
            || (grok == Some(pid.as_u32()) && is_grok_helper(p.exe().unwrap_or(Path::new("")), &args[0]))
        {
            pids.push(pid.as_u32());
            helpers += 1;
        }
    }
    // ZCode renames its main process, which wipes the arguments that name the profile. Its children
    // keep theirs, so the program that started them is the one. Seen 2026-12-20.
    if main.is_none() {
        main = children.iter().find_map(|c| {
            let up = sys.process(c.parent()?)?;
            let id = up.pid().as_u32();
            (!pids.contains(&id) && same_app(up.exe()?, c.exe()?)).then_some(id)
        });
        pids.extend(main);
    }
    Sweep { pids, helpers, main, opaque, opaque_names }
}

/// Does any of our own processes use something below `dir`? A process whose arguments cannot be
/// read is not counted: on Windows moving the folder then simply fails, because its files are in use.
pub fn any_under(dir: &Path) -> bool {
    let mut sys = System::new_with_specifics(
        RefreshKind::new().with_processes(ProcessRefreshKind::everything()),
    );
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let fold = |s: &str| if cfg!(target_os = "windows") { s.to_lowercase() } else { s.to_string() };
    let want = fold(&dir.to_string_lossy());
    sys.processes().values().any(|p| p.cmd().iter().any(|a| fold(&a.to_string_lossy()).contains(&want)))
}

/// Is the app itself open, outside any profile? `app` is the bundle on macOS, the executable
/// elsewhere. A process started with a data folder is a profile's, ours or somebody else's.
pub fn main_app_running(app: &Path) -> bool {
    main_app_started(app).is_some()
}

/// When it was started, in seconds since 1970; `None` when it is not open.
pub fn main_app_started(app: &Path) -> Option<u64> {
    let mut sys = System::new_with_specifics(
        RefreshKind::new().with_processes(ProcessRefreshKind::everything()),
    );
    sys.refresh_processes(ProcessesToUpdate::All, true);
    let program = crate::adapter::program(app).unwrap_or_else(|| app.to_path_buf());
    let app = program.as_path();
    let mac = app.join("Contents/MacOS");
    sys.processes().values().find(|p| {
        let args = crate::adapter::unsquash(p.cmd().iter().map(|a| a.to_string_lossy().to_string()).collect());
        let exe = p.exe().map(Path::to_path_buf).or_else(|| args.first().map(Into::into)).unwrap_or_default();
        let ours = if cfg!(target_os = "macos") { exe.starts_with(&mac) } else { paths_equal(&exe.to_string_lossy(), &app.to_string_lossy()) };
        ours && !crate::adapter::is_child(&args) && !args.iter().any(|a| a.starts_with("--user-data-dir"))
    }).map(|p| p.start_time())
}

/// The same for a profile.
pub fn started(data_dir: &Path) -> Option<u64> {
    let pid = sysinfo::Pid::from_u32(sweep(data_dir).main?);
    let mut sys = System::new();
    sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    sys.process(pid).map(|p| p.start_time())
}

/// `sweep` for someone about to change the profile's files: what a closed app left behind is asked
/// to quit first, so the answer is not "running" for a profile with no window to close.
pub fn settle(data_dir: &Path) -> Sweep {
    let s = sweep(data_dir);
    if s.is_open() || !s.is_running() {
        return s;
    }
    let _ = quit_and_wait(data_dir, std::time::Duration::from_secs(10));
    sweep(data_dir)
}

/// Ask the processes to quit and wait. Never force-kills.
///
/// Windows note: an app may answer the close button by hiding in the tray, so after two tries it gets
/// the message Windows sends when the person signs out (`winquit`). It can refuse that too, and then
/// the caller says so.
pub fn quit_and_wait(data_dir: &Path, timeout: std::time::Duration) -> Result<bool, Error> {
    let s = sweep(data_dir);
    if s.pids.is_empty() {
        return Ok(true);
    }

    // Ask only the MAIN process to quit; it tears down its own helpers. Signalling the helpers
    // instead just makes the parent respawn them.
    //
    // The request is REPEATED while we wait. A single signal is not enough: an Electron app that is
    // still starting up drops it silently (verified — the first SIGTERM was delivered successfully,
    // reported Some(true), and was ignored; a second one seconds later ended it immediately).
    let deadline = std::time::Instant::now() + timeout;
    let mut next_signal = std::time::Instant::now();
    let mut round = 0;

    while std::time::Instant::now() < deadline {
        let s = sweep(data_dir);
        if !s.is_running() {
            return Ok(true);
        }
        if std::time::Instant::now() >= next_signal {
            let targets: Vec<u32> = match s.main {
                Some(m) => vec![m],
                None => s.pids.clone(),
            };
            request_quit(&s, &targets, round);
            round += 1;
            next_signal = std::time::Instant::now() + std::time::Duration::from_secs(3);
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }
    Ok(false)
}

/// Ask these processes to exit, see `winquit`. The first two requests are the window's own close button.
#[cfg(windows)]
fn request_quit(s: &Sweep, pids: &[u32], round: u32) {
    crate::winquit::ask(pids, round >= 2, s.main.is_none());
}

/// Politely ask these processes to exit. Never force-kills: unsaved work belongs to the user.
#[cfg(not(windows))]
fn request_quit(_: &Sweep, pids: &[u32], _round: u32) {
    let mut sys = System::new_with_specifics(
        RefreshKind::new().with_processes(ProcessRefreshKind::everything()),
    );
    sys.refresh_processes(ProcessesToUpdate::All, true);
    for pid in pids {
        if let Some(p) = sys.process(sysinfo::Pid::from_u32(*pid)) {
            let r = p.kill_with(sysinfo::Signal::Term); // SIGTERM — Electron flushes its DBs
            if std::env::var("MULTIPROAPP_DEBUG").is_ok() {
                eprintln!("[debug] SIGTERM pid {pid} -> {r:?}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_exact_profile_only() {
        // The bug this guards: `…/work` is a prefix of `…/work2/data`, so a substring match reported
        // stopped profiles as running and made delete/clone/rename refuse to touch them.
        let dir = "/tmp/MultiProapp/Profiles/notion/work/data";
        assert!(arg_matches("--user-data-dir=/tmp/MultiProapp/Profiles/notion/work/data", dir));
        assert!(!arg_matches("--user-data-dir=/tmp/MultiProapp/Profiles/notion/work2/data", dir));
        assert!(!arg_matches("--user-data-dir=/tmp/MultiProapp/Profiles/notion/work", dir));
    }

    #[test]
    fn a_background_program_is_known_by_its_home() {
        let env: Vec<std::ffi::OsString> = vec!["PATH=/bin".into(), "HERMES_HOME=/p/work/data/hermes-home".into()];
        assert!(homes_at(&env, Some(Path::new("/p/work/data/hermes-home"))));
        assert!(!homes_at(&env, Some(Path::new("/p/work2/data/hermes-home"))));
        assert!(!homes_at(&env, None), "a profile of another app has no such folder");
    }

    #[test]
    fn a_crash_handler_is_known_by_where_its_reports_go() {
        let a = |v: &str| vec!["/x/chrome_crashpad_handler".to_string(), format!("--database={v}")];
        assert!(is_crash_handler(&a("/p/work/data/Crashpad"), Path::new("/p/work/data")));
        assert!(!is_crash_handler(&a("/p/work2/data/Crashpad"), Path::new("/p/work/data")));
        assert!(!is_crash_handler(&["x".into()], Path::new("/p/work/data")));
    }

    #[test]
    fn a_program_in_the_profiles_folder_is_its_own() {
        let d = Path::new("/P/OpenCode/T1/data");
        assert!(lives_in(Path::new("/P/OpenCode/T1/home/Library/opencode-cli"), d));
        assert!(!lives_in(Path::new("/P/OpenCode/T12/home/opencode-cli"), d));
        assert!(!lives_in(Path::new("/Applications/OpenCode.app/Contents/MacOS/OpenCode"), d));
    }

    #[test]
    fn a_child_and_its_parent_are_one_app_by_their_place() {
        let main = Path::new("/Applications/ZCode.app/Contents/MacOS/ZCode");
        let child = Path::new("/Applications/ZCode.app/Contents/Frameworks/ZCode Helper.app/Contents/MacOS/ZCode Helper");
        assert!(same_app(main, child));
        assert!(!same_app(Path::new("/sbin/launchd"), child));
        assert!(same_app(Path::new("/opt/ZCode/zcode"), Path::new("/opt/ZCode/zcode")));
        assert!(!same_app(Path::new("/usr/lib/systemd/systemd"), Path::new("/opt/ZCode/zcode")));
    }

    #[test]
    fn a_number_that_passed_to_another_program_is_not_the_helper() {
        assert!(is_grok_helper(Path::new("/Applications/Grok Build.app/Contents/Resources/app/resources/helpers/node"), "grok-agents   "));
        assert!(is_grok_helper(Path::new(r"C:\Users\a\AppData\Local\Programs\cursor\Cursor.exe"), "Cursor.exe"));
        assert!(!is_grok_helper(Path::new("/bin/zsh"), "-zsh"));
    }

    #[test]
    fn ignores_other_flags() {
        let dir = "/tmp/p/data";
        assert!(!arg_matches("--disk-cache-dir=/tmp/p/data", dir));
        assert!(!arg_matches("--type=renderer", dir));
        assert!(!arg_matches("/Applications/Foo.app/Contents/MacOS/Foo", dir));
    }

    #[test]
    fn an_unreadable_process_only_counts_if_it_could_be_the_app() {
        // the processes the real apps run as
        assert!(could_be("Edge", "msedge.exe"));
        assert!(could_be("Microsoft Edge", "msedge.exe"));
        assert!(could_be("google-chrome", "chrome.exe"));
        assert!(could_be("Telegram Desktop", "Telegram.exe"));
        assert!(could_be("claude", "Claude"));
        // the case that broke CI: an unrelated elevated process must not block every profile
        assert!(!could_be("Edge", "Taskmgr.exe"));
        assert!(!could_be("notion", "svchost.exe"));
        // a key we cannot read anything from keeps the old, cautious answer
        assert!(could_be("", "Taskmgr.exe"));
        assert!(could_be("ab", "Taskmgr.exe"));
    }

    #[test]
    fn the_app_is_read_from_the_profile_layout() {
        let p = std::path::Path::new("/r/Profiles/google-chrome/work/data");
        assert_eq!(app_of(p), "google-chrome");
        assert_eq!(app_of(std::path::Path::new("data")), "");
    }

    #[test]
    fn a_sweep_of_a_nonexistent_dir_finds_nothing() {
        let s = sweep(std::path::Path::new("/tmp/multiproapp-definitely-not-running-xyz/data"));
        assert!(!s.is_running(), "no process should claim this profile");
    }
}
