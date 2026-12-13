//! Launching an app into an isolated profile.
//!
//! The whole project rests on one flag: `--user-data-dir=<dir>`. The EQUALS form is mandatory —
//! Chromium's switch parser silently ignores the space-separated form, which cost a day to discover.
use crate::{paths, Error};
use std::path::Path;
use std::process::Command;

/// Resolve a user-supplied app reference to something launchable.
/// macOS: a `.app` bundle path. Windows/Linux: an executable path.
pub fn resolve_app(reference: &str) -> Result<std::path::PathBuf, Error> {
    let p = Path::new(reference);
    if p.exists() {
        return Ok(p.to_path_buf());
    }
    #[cfg(target_os = "macos")]
    for base in ["/Applications", "/Applications/Utilities"] {
        let cand = Path::new(base).join(format!("{reference}.app"));
        if cand.exists() {
            return Ok(cand);
        }
    }
    // The menu-bar engine names profile folders by key ("google-chrome", "telegram-desktop"), not
    // by app name. Those profiles must launch from here too: match the key against installed apps.
    #[cfg(target_os = "macos")]
    for base in ["/Applications", "/Applications/Utilities"] {
        let Ok(rd) = std::fs::read_dir(base) else { continue };
        for p in rd.flatten().map(|e| e.path()) {
            let is_app = p.extension().and_then(|s| s.to_str()) == Some("app");
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            if is_app && key_of(stem) == key_of(reference) {
                return Ok(p);
            }
        }
    }
    if cfg!(target_os = "windows") {
        if let Some(p) = resolve_app_windows(reference) {
            return Ok(p);
        }
    }
    Err(Error::AppNotFound(reference.to_string()))
}

/// "Google Chrome" and "google-chrome" are the same app: lower-case, spaces as hyphens.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn key_of(name: &str) -> String {
    name.to_lowercase().replace(' ', "-")
}

/// Windows install layouts, in the order they actually occur. Compiled on EVERY platform on purpose:
/// gating it with `#[cfg]` meant a typo here could only be discovered on a Windows machine, which is
/// the one machine this project could not reach.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn resolve_app_windows(reference: &str) -> Option<std::path::PathBuf> {
    let bases: Vec<std::path::PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .map(std::path::PathBuf::from)
        .collect();

    // Chromium browsers hide the executable under Application\ and never match the name pattern
    // below — "Chrome" lives at Google\Chrome\Application\chrome.exe, not Chrome\Chrome.exe.
    const KNOWN: &[(&str, &str)] = &[
        ("edge", r"Microsoft\Edge\Application\msedge.exe"),
        ("msedge", r"Microsoft\Edge\Application\msedge.exe"),
        ("microsoft edge", r"Microsoft\Edge\Application\msedge.exe"),
        ("chrome", r"Google\Chrome\Application\chrome.exe"),
        ("google chrome", r"Google\Chrome\Application\chrome.exe"),
        ("brave", r"BraveSoftware\Brave-Browser\Application\brave.exe"),
    ];
    let lower = reference.to_lowercase();
    for (key, rel) in KNOWN {
        if lower == *key {
            for b in &bases {
                let cand = b.join(rel);
                if cand.exists() {
                    return Some(cand);
                }
            }
        }
    }
    // electron-builder per-user (%LOCALAPPDATA%\Programs\Notion\Notion.exe) and per-machine installs
    for b in &bases {
        for sub in ["", "Programs"] {
            let cand = b.join(sub).join(reference).join(format!("{reference}.exe"));
            if cand.exists() {
                return Some(cand);
            }
        }
    }
    None
}

pub fn launch(app: &Path, data_dir: &Path, extra: &[String]) -> Result<(), Error> {
    std::fs::create_dir_all(data_dir).map_err(Error::Io)?;
    // An app outside the three families (an old profile made before the list was narrowed) is
    // launched the Chromium way, as it always was.
    let flags = crate::adapter::kind_of(app).unwrap_or(crate::adapter::Kind::Chromium).args(data_dir);

    if cfg!(target_os = "macos") {
        // macOS alone needs `open -n`: Launch Services would otherwise just focus the running copy.
        // `open` normally returns immediately. It does NOT when there is no window server: CI hung
        // here for ten minutes. Bound the wait so a stuck LaunchServices is reported, not endured.
        let mut open = Command::new("open");
        open.arg("-n").arg(app);
        if crate::adapter::needs_own_home(app) {
            let home = own_home(data_dir)?;
            open.arg("--env").arg(format!("HOME={}", home.display()));
        }
        if crate::adapter::is_codex(app) {
            for (k, v) in codex_env(data_dir)? {
                open.arg("--env").arg(format!("{k}={}", v.display()));
            }
        }
        let mut child = open.arg("--args").args(&flags).args(extra).spawn().map_err(Error::Io)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            match child.try_wait().map_err(Error::Io)? {
                Some(st) if st.success() => break,
                Some(st) => return Err(Error::LaunchFailed(format!("open exited with {st}"))),
                None if std::time::Instant::now() >= deadline => {
                    let _ = child.kill();
                    return Err(Error::LaunchFailed(
                        "`open` did not return within 30s — no window server?".into(),
                    ));
                }
                None => std::thread::sleep(std::time::Duration::from_millis(100)),
            }
        }
    } else {
        // Windows and Linux have no one-instance-per-app rule to defeat: running it again is enough.
        //
        // The child's stdio MUST be detached. Inheriting it ties the browser to whatever started
        // multip-lace: launched over SSH, Edge held the connection's pipe open and ssh never returned —
        // a ten-minute hang that looked like a test-harness problem and was not. The same applies to
        // any terminal, script or CI step: the shell would appear to freeze until the browser quits.
        // macOS avoids this only because `open -n` hands the launch to LaunchServices.
        let mut cmd = Command::new(app);
        if crate::adapter::is_codex(app) {
            cmd.envs(codex_env(data_dir)?);
        }
        cmd.args(&flags)
            .args(extra)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        // Nulling stdio is NOT sufficient on Windows. A child stays attached to its parent's
        // CONSOLE, and a shell waits on that console's process tree no matter where the handles
        // point — verified on a real Windows VM, where PowerShell blocked for over ten minutes on a
        // browser whose stdio was already NUL. DETACHED_PROCESS gives the browser no console at all,
        // which is what a GUI app wants anyway; CREATE_NEW_PROCESS_GROUP stops a Ctrl-C in the
        // launching shell from reaching it.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
        }
        cmd.spawn().map_err(Error::Io)?;
    }
    let _ = paths::root();
    Ok(())
}

/// Codex's own folder inside a profile's data folder (see `adapter::is_codex`).
pub const CODEX_HOME_DIR: &str = "codex-home";

/// The environment that gives Codex its own sign-in and chats. The folder holds the sign-in, so
/// nobody else may read it.
fn codex_env(data_dir: &Path) -> Result<[(&'static str, std::path::PathBuf); 2], Error> {
    let home = data_dir.join(CODEX_HOME_DIR);
    std::fs::create_dir_all(&home)?;
    #[cfg(unix)]
    set_mode(&home, 0o700)?;
    Ok([("CODEX_ELECTRON_USER_DATA_PATH", data_dir.to_path_buf()), ("CODEX_HOME", home)])
}

/// Entries of the real home a profile home must NOT share: they hold the account.
/// `Library` carries the login Keychain; `.gemini` carries Antigravity's agent state.
const PRIVATE_HOME_ENTRIES: &[&str] = &["Library", ".gemini", ".Trash", ".CFUserTextEncoding"];

/// Keychain service name of the profile keychains' passwords in the user's REAL login keychain.
/// The bash `PROFILE_KC_SERVICE` in the `multip-lace` script must stay identical.
pub const PROFILE_KC_SERVICE: &str = "MultiP-lace profile keychain";

/// Is this path a profile's private keychain material (`home/Library/Keychains/*` or
/// `home/.keychain-id`)? A clone or an exported archive must not carry it: the keychain is only
/// openable with a password held in this Mac's login keychain, and copying the id would make two
/// profiles share one password entry.
pub fn is_private_keychain_path(p: &Path) -> bool {
    let c: Vec<&str> = p.components().filter_map(|c| c.as_os_str().to_str()).collect();
    c.windows(3).any(|w| w == ["home", "Library", "Keychains"])
        || c.windows(2).any(|w| w == ["home", ".keychain-id"])
}

/// Build (or refresh) the home folder a profile is launched with, next to its data directory.
///
/// Everything in the real home is linked in, so the agent still sees the user's projects, `.ssh`
/// and `.gitconfig`. Only the entries in `PRIVATE_HOME_ENTRIES` are the profile's own, and the
/// profile gets its own `Library/Keychains/login.keychain-db`: macOS finds the login keychain
/// through `$HOME`, so the app reads and writes its sign-in there and never sees the real one.
///
/// The profile keychain has a random password. It is kept in the user's real login keychain
/// (service `PROFILE_KC_SERVICE`, account = the id in `home/.keychain-id`, so renaming or moving
/// the profile does not lose it) and the keychain is unlocked with it on every launch. Another
/// program running as the user can no longer open the profile keychain by just reading the file.
/// An old empty-password keychain is upgraded in place. When the stored password is missing (the
/// profile was copied to another Mac) the old file is renamed aside, never deleted, and a fresh
/// keychain is made: the profile starts signed out. Any failure is an error, so the caller does
/// not launch with the shared login.
#[cfg(unix)]
pub fn own_home(data_dir: &Path) -> Result<std::path::PathBuf, Error> {
    let real = directories::BaseDirs::new().ok_or(Error::NoHome)?.home_dir().to_path_buf();
    own_home_with(data_dir, &real, PROFILE_KC_SERVICE)
}

/// The profile keychain's real file name (see `own_home_with` for why it is not `login.keychain-db`).
pub const PROFILE_KC_FILE: &str = "multip-lace.keychain-db";

/// A free `<name>.lost-<unix time>-<n>` next to the keychain, for a file that is set aside.
#[cfg(unix)]
fn aside_name(dir: &Path, name: &str) -> std::path::PathBuf {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut n = 0u32;
    loop {
        let a = dir.join(format!("{name}.lost-{ts}-{n}"));
        if std::fs::symlink_metadata(&a).is_err() {
            return a;
        }
        n += 1;
    }
}

#[cfg(unix)]
fn fail(m: &str) -> Error {
    Error::LaunchFailed(m.into())
}

#[cfg(unix)]
fn set_mode(p: &Path, mode: u32) -> Result<(), Error> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).map_err(Error::Io)
}

#[cfg(unix)]
fn random_hex(bytes: usize) -> Result<String, Error> {
    use std::io::Read;
    let mut b = vec![0u8; bytes];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Run ONE `security` command through `security -i`, the command line arriving on stdin, so a
/// password in it never shows in `ps`. One command per process: the exit status is the status of
/// the last command only.
#[cfg(unix)]
fn security_i(home: &Path, line: &str) -> bool {
    use std::io::Write;
    use std::process::Stdio;
    let Ok(mut child) = Command::new("/usr/bin/security")
        .arg("-i")
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut si) = child.stdin.take() {
        if writeln!(si, "{line}").is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return false;
        }
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

/// A value placed inside double quotes in a `security -i` line must not break out of them.
#[cfg(unix)]
fn quoted(s: &str) -> Result<String, Error> {
    if s.contains(['"', '\\', '\n', '\r', '\0']) {
        return Err(fail("a path or name has a quote, backslash or line break; cannot prepare the profile keychain"));
    }
    Ok(format!("\"{s}\""))
}

#[cfg(unix)]
fn valid_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[cfg(unix)]
fn read_id(home: &Path) -> Option<String> {
    let s = std::fs::read_to_string(home.join(".keychain-id")).ok()?;
    let s = s.trim().to_string();
    valid_id(&s).then_some(s)
}

#[cfg(unix)]
fn write_id(home: &Path, id: &str) -> Result<(), Error> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let p = home.join(".keychain-id");
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&p)?;
    f.write_all(id.as_bytes())?;
    set_mode(&p, 0o600)
}

/// The stored password, read from the real login keychain (an item this code created).
#[cfg(unix)]
fn stored_password(real: &Path, service: &str, id: &str) -> Option<String> {
    // versions up to 0.3.6 used another service name; the id is 16 random bytes, so it is enough
    find_password(real, &["-s", service, "-a", id]).or_else(|| find_password(real, &["-a", id]))
}

#[cfg(unix)]
fn find_password(real: &Path, by: &[&str]) -> Option<String> {
    let rkc = real.join("Library/Keychains/login.keychain-db");
    let out = Command::new("/usr/bin/security")
        .arg("find-generic-password")
        .args(by)
        .arg("-w")
        .arg(&rkc)
        .env("HOME", real)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let pw = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !pw.is_empty()).then_some(pw)
}

#[cfg(unix)]
fn store_password(real: &Path, service: &str, id: &str, pw: &str) -> Result<(), Error> {
    let rkc = real.join("Library/Keychains/login.keychain-db");
    let line = format!(
        "add-generic-password -U -s {} -a {} -w {} {}",
        quoted(service)?, quoted(id)?, quoted(pw)?, quoted(&rkc.to_string_lossy())?
    );
    if security_i(real, &line) {
        Ok(())
    } else {
        Err(fail("could not store the profile keychain's password in the login keychain"))
    }
}

#[cfg(unix)]
fn unlock(home: &Path, kc: &Path, pw: &str) -> bool {
    match (quoted(pw), quoted(&kc.to_string_lossy())) {
        (Ok(p), Ok(k)) => security_i(home, &format!("unlock-keychain -p {p} {k}")),
        _ => false,
    }
}

/// A directory the profile owns must be a real directory, not a link into somebody else's.
#[cfg(unix)]
fn own_dir(p: &Path) -> Result<(), Error> {
    if let Ok(m) = std::fs::symlink_metadata(p) {
        if m.file_type().is_symlink() || !m.is_dir() {
            return Err(fail(&format!("{} must be a real folder", p.display())));
        }
    }
    std::fs::create_dir_all(p)?;
    Ok(())
}

#[cfg(unix)]
fn own_home_with(data_dir: &Path, real: &Path, service: &str) -> Result<std::path::PathBuf, Error> {
    let base = data_dir.parent().ok_or_else(|| fail("profile has no parent"))?;
    let home = base.join("home");
    if home == real {
        return Err(fail("profile home would be the real home"));
    }
    let keychains = home.join("Library/Keychains");
    for d in [&home, &home.join("Library"), &keychains, &home.join(".gemini")] {
        own_dir(d)?;
    }
    set_mode(&home, 0o700)?;
    set_mode(&keychains, 0o700)?;

    // New entries appear in the real home over time; link what is missing, every launch.
    for e in std::fs::read_dir(real)?.flatten() {
        let name = e.file_name();
        let Some(n) = name.to_str() else { continue };
        if PRIVATE_HOME_ENTRIES.contains(&n) {
            continue;
        }
        let link = home.join(&name);
        if std::fs::symlink_metadata(&link).is_err() {
            let _ = std::os::unix::fs::symlink(e.path(), &link);
        }
    }

    // macOS finds the login keychain at `login.keychain-db`, but securityd refuses to unlock a file
    // of that name with an explicit password (the error says the password is wrong, even for the
    // right one). So the keychain is the real file `multip-lace.keychain-db`, and `login.keychain-db`
    // is a relative link to it: the app resolves the link, we unlock the real file.
    let kc = keychains.join(PROFILE_KC_FILE);
    let login = keychains.join("login.keychain-db");
    if std::fs::symlink_metadata(&kc).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
        return Err(fail("the profile keychain is a link"));
    }
    // Versions up to 0.3.6 gave the real file another name, and the link still says which.
    if !kc.exists() {
        if let Ok(t) = std::fs::read_link(&login) {
            let before = keychains.join(&t);
            if t.components().count() == 1
                && std::fs::symlink_metadata(&before).map(|m| m.file_type().is_file()).unwrap_or(false)
            {
                std::fs::rename(&before, &kc)?;
            }
        }
    }
    // A keychain from before this scheme is a regular file under the login name: adopt it.
    if std::fs::symlink_metadata(&login).map(|m| m.file_type().is_file()).unwrap_or(false) {
        if kc.exists() {
            let aside = aside_name(&keychains, "login.keychain-db");
            std::fs::rename(&login, &aside)?;
        } else {
            std::fs::rename(&login, &kc)?;
        }
    }
    quoted(&kc.to_string_lossy())?;
    quoted(&real.to_string_lossy())?;
    let id = read_id(&home);

    if kc.exists() {
        set_mode(&kc, 0o600)?;
        let mut open = false;
        if let Some(i) = &id {
            if let Some(pw) = stored_password(real, service, i) {
                open = unlock(&home, &kc, &pw);
            }
        }
        // An empty password: a keychain from before passwords (or an interrupted upgrade, which
        // keeps its id). Upgrade it in place; its items stay.
        if !open && unlock(&home, &kc, "") {
            let i = match &id {
                Some(i) => i.clone(),
                None => {
                    let i = random_hex(16)?;
                    write_id(&home, &i)?;
                    i
                }
            };
            let pw = random_hex(32)?;
            store_password(real, service, &i, &pw)?; // first: a crash after this still opens with ""
            let line = format!("set-keychain-password -o \"\" -p {} {}", quoted(&pw)?, quoted(&kc.to_string_lossy())?);
            if !security_i(&home, &line) {
                return Err(fail("could not set the profile keychain's password"));
            }
            open = unlock(&home, &kc, &pw);
        }
        if !open {
            // Password unknown here (profile copied to another Mac, or the entry was deleted).
            // Keep the file, start a fresh keychain: the profile is just signed out.
            let aside = aside_name(&keychains, PROFILE_KC_FILE);
            std::fs::rename(&kc, &aside)?;
            let _ = set_mode(&aside, 0o600);
        }
    }

    if !kc.exists() {
        let i = random_hex(16)?;
        let pw = random_hex(32)?;
        store_password(real, service, &i, &pw)?;
        write_id(&home, &i)?;
        let line = format!("create-keychain -p {} {}", quoted(&pw)?, quoted(&kc.to_string_lossy())?);
        if !security_i(&home, &line) {
            return Err(fail("could not create the profile's keychain"));
        }
        // no auto-lock: a locked keychain would ask for a password nobody could type
        let _ = Command::new("/usr/bin/security").arg("set-keychain-settings").arg(&kc)
            .env("HOME", &home).stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        if !unlock(&home, &kc, &pw) {
            return Err(fail("could not unlock the profile's keychain"));
        }
    }
    // the name the app looks for; relative, so renaming or moving the profile keeps it valid
    if std::fs::read_link(&login).map(|t| t != Path::new(PROFILE_KC_FILE)).unwrap_or(true) {
        if std::fs::symlink_metadata(&login).is_ok() {
            std::fs::remove_file(&login)?;
        }
        std::os::unix::fs::symlink(PROFILE_KC_FILE, &login)?;
    }
    set_mode(&kc, 0o600)?;
    set_mode(&keychains, 0o700)?;
    set_mode(&home, 0o700)?;
    Ok(home)
}
#[cfg(not(unix))]
pub fn own_home(_data_dir: &Path) -> Result<std::path::PathBuf, Error> {
    Err(Error::LaunchFailed("a separate home is only used on macOS".into()))
}

/// What a probe found out.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Probe {
    /// Did the app write into the directory it was told to use?
    pub honored: bool,
    pub files: usize,
    /// Was the launched instance still running when the probe finished?
    pub was_running: bool,
    pub stopped: bool,
}

/// Launch an app into a throwaway directory and find out whether it honours `--user-data-dir=`.
///
/// This is the only way to answer the question for an app nobody has tested: some apps override
/// their data directory in their own code, and the flag is then simply ignored — HDRezka-Client does
/// exactly that. A verdict has to be earned, and this is how it is earned.
///
/// The probe cleans up after itself: it asks the instance it started to quit, and removes the
/// throwaway directory. It never force-kills.
pub fn probe(app_ref: &str, seconds: u64) -> Result<Probe, Error> {
    let app = resolve_app(app_ref)?;
    let dir = std::env::temp_dir().join(format!(
        "multip-lace-probe-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir)?;

    let extra: Vec<String> = if cfg!(target_os = "macos") {
        vec![]
    } else {
        // a probe should not trip over a first-run wizard or a default-browser prompt
        vec!["--no-first-run".into(), "--no-default-browser-check".into()]
    };
    launch(&app, &dir, &extra)?;

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    let mut files = 0usize;
    while std::time::Instant::now() < deadline {
        files = std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0);
        if files > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(400));
    }

    let sweep = crate::proc::sweep(&dir);
    let was_running = sweep.is_running();
    let stopped = crate::proc::quit_and_wait(&dir, std::time::Duration::from_secs(15))
        .unwrap_or(false);
    // only remove the directory once nothing is using it; leaving it is better than yanking files
    // out from under a process that is still writing
    if stopped {
        let _ = std::fs::remove_dir_all(&dir);
    }
    Ok(Probe { honored: files > 0, files, was_running, stopped })
}

#[cfg(all(test, target_os = "macos"))]
mod own_home_tests {
    use super::*;
    use std::sync::Mutex;

    // These tests write to the real login keychain (their own items only, under a TEST service
    // name) and so run one at a time.
    static LOCK: Mutex<()> = Mutex::new(());
    const SEC: &str = "/usr/bin/security";

    fn real_home() -> std::path::PathBuf {
        directories::BaseDirs::new().unwrap().home_dir().to_path_buf()
    }

    fn real_kc() -> std::path::PathBuf {
        real_home().join("Library/Keychains/login.keychain-db")
    }

    /// Removes every item of the test service from the real login keychain, and the temp dir.
    struct Cleanup {
        service: String,
        base: std::path::PathBuf,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            for _ in 0..50 {
                let ok = Command::new(SEC)
                    .args(["delete-generic-password", "-s", &self.service])
                    .arg(real_kc())
                    .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
                    .status().map(|s| s.success()).unwrap_or(false);
                if !ok {
                    break;
                }
            }
            let _ = std::fs::remove_dir_all(&self.base); // does not follow the links
        }
    }

    fn setup(tag: &str) -> (std::sync::MutexGuard<'static, ()>, Cleanup, std::path::PathBuf) {
        let g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let service = format!("MultiP-lace TEST profile keychain {tag}-{}", std::process::id());
        let base = std::env::temp_dir().join(format!("multip-lace home test {tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let data = base.join("data");
        std::fs::create_dir_all(&data).unwrap();
        (g, Cleanup { service, base }, data)
    }

    fn out(args: &[&str], home: &Path) -> (bool, String) {
        let o = Command::new(SEC).args(args).env("HOME", home).stdin(std::process::Stdio::null()).output().unwrap();
        (o.status.success(), String::from_utf8_lossy(&o.stdout).to_string())
    }

    /// The real default keychain and search list, as `security` reports them.
    fn real_state() -> (String, String) {
        let r = real_home();
        (out(&["default-keychain"], &r).1, out(&["list-keychains"], &r).1)
    }

    fn mode(p: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    fn unlocks(home: &Path, kc: &Path, pw: &str) -> bool {
        security_i(home, &format!("unlock-keychain -p \"{pw}\" \"{}\"", kc.display()))
    }

    #[test]
    fn a_profile_home_links_the_real_home_keeps_the_account_private_and_locks_the_keychain() {
        let (_g, c, data) = setup("main");
        let before = real_state();
        let home = own_home_with(&data, &real_home(), &c.service).unwrap();
        assert_eq!(home, c.base.join("home"));
        let real = real_home();
        for own in ["Library", ".gemini"] {
            let m = std::fs::symlink_metadata(home.join(own)).unwrap();
            assert!(m.is_dir() && !m.file_type().is_symlink(), "{own} must not be a link");
        }
        let kc = home.join("Library/Keychains").join(PROFILE_KC_FILE);
        assert!(kc.is_file());
        if real.join("Documents").exists() {
            assert!(std::fs::symlink_metadata(home.join("Documents")).unwrap().file_type().is_symlink());
        }
        // permissions
        assert_eq!(mode(&home), 0o700);
        assert_eq!(mode(&home.join("Library/Keychains")), 0o700);
        assert_eq!(mode(&kc), 0o600);
        assert_eq!(mode(&home.join(".keychain-id")), 0o600);
        // empty and wrong passwords no longer open it; the stored one does
        assert!(!unlocks(&home, &kc, ""), "empty password still unlocks");
        assert!(!unlocks(&home, &kc, "wrong"));
        let id = read_id(&home).expect("id file");
        let pw = stored_password(&real, &c.service, &id).expect("stored password");
        assert_eq!(pw.len(), 64);
        assert!(unlocks(&home, &kc, &pw));
        // the profile's keychain is its default; the real one is untouched
        // what the app sees: login.keychain-db is a relative link to the real file, and the
        // default keychain for this HOME resolves to it
        assert_eq!(std::fs::read_link(home.join("Library/Keychains/login.keychain-db")).unwrap(), Path::new(PROFILE_KC_FILE));
        let s = out(&["default-keychain"], &home).1;
        let canon = home.canonicalize().unwrap().display().to_string();
        assert!(s.contains(&canon) && s.contains(PROFILE_KC_FILE), "profile keychain not default: {s}");
        let info = Command::new(SEC).args(["show-keychain-info"]).arg(&kc).env("HOME", &home).output().unwrap();
        let info = String::from_utf8_lossy(&info.stderr).to_string() + &String::from_utf8_lossy(&info.stdout);
        assert!(info.contains("no-timeout") && !info.contains("lock-on-sleep"), "auto-lock not disabled: {info}");
        assert_eq!(real_state(), before, "real default keychain / search list changed");
        // a second launch (permissions loosened meanwhile) is idempotent and tightens again
        std::fs::set_permissions(&kc, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
        std::fs::set_permissions(&home, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        assert_eq!(own_home_with(&data, &real, &c.service).unwrap(), home);
        assert_eq!((mode(&kc), mode(&home)), (0o600, 0o700));
        assert_eq!(read_id(&home).unwrap(), id);
        assert_eq!(stored_password(&real, &c.service, &id).unwrap(), pw);
        assert_eq!(real_state(), before);
    }

    #[test]
    fn an_old_empty_password_keychain_is_upgraded_and_keeps_its_item() {
        let (_g, c, data) = setup("migrate");
        let home = c.base.join("home");
        let kcd = home.join("Library/Keychains");
        std::fs::create_dir_all(&kcd).unwrap();
        // exactly what the old code made: an empty-password keychain under the login name
        let old = kcd.join("login.keychain-db");
        assert!(security_i(&home, &format!("create-keychain -p \"\" \"{}\"", old.display())));
        let (ok, _) = out(&["add-generic-password", "-a", "acct", "-s", "migrate-item", "-w", "kept-value", old.to_str().unwrap()], &home);
        assert!(ok);
        let kc = kcd.join(PROFILE_KC_FILE);
        let before = real_state();

        own_home_with(&data, &real_home(), &c.service).unwrap();

        assert!(!unlocks(&home, &kc, ""), "still opens with the empty password");
        let id = read_id(&home).unwrap();
        let pw = stored_password(&real_home(), &c.service, &id).unwrap();
        assert!(unlocks(&home, &kc, &pw));
        let (ok, v) = out(&["find-generic-password", "-a", "acct", "-s", "migrate-item", "-w", kc.to_str().unwrap()], &home);
        assert!(ok && v.trim() == "kept-value", "item lost in migration");
        assert_eq!(real_state(), before);
    }

    #[test]
    fn a_missing_password_keeps_the_old_file_aside_and_starts_signed_out() {
        let (_g, c, data) = setup("missing");
        let real = real_home();
        let home = own_home_with(&data, &real, &c.service).unwrap();
        let kc = home.join("Library/Keychains").join(PROFILE_KC_FILE);
        let (ok, _) = out(&["add-generic-password", "-a", "acct", "-s", "old-item", "-w", "v", kc.to_str().unwrap()], &home);
        assert!(ok);
        let old_bytes = std::fs::read(&kc).unwrap();
        let old_id = read_id(&home).unwrap();
        // the password is gone, as on another Mac
        assert!(Command::new(SEC).args(["delete-generic-password", "-s", &c.service, "-a", &old_id])
            .arg(real_kc()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
            .status().unwrap().success());
        let before = real_state();

        let t = std::time::Instant::now();
        own_home_with(&data, &real, &c.service).unwrap();
        assert!(t.elapsed().as_secs() < 20, "took suspiciously long");

        let aside: Vec<_> = std::fs::read_dir(home.join("Library/Keychains")).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("multip-lace.keychain-db.lost-")).collect();
        assert_eq!(aside.len(), 1);
        assert_eq!(std::fs::read(aside[0].path()).unwrap(), old_bytes, "old keychain not kept intact");
        let new_id = read_id(&home).unwrap();
        assert_ne!(new_id, old_id);
        let pw = stored_password(&real, &c.service, &new_id).unwrap();
        assert!(unlocks(&home, &kc, &pw));
        let (ok, _) = out(&["find-generic-password", "-a", "acct", "-s", "old-item", "-w", kc.to_str().unwrap()], &home);
        assert!(!ok, "fresh keychain must start signed out");
        assert_eq!(mode(&kc), 0o600);
        assert_eq!(real_state(), before);
    }

    #[test]
    fn a_renamed_or_moved_profile_keeps_its_password() {
        let (_g, c, data) = setup("moved");
        let real = real_home();
        let home = own_home_with(&data, &real, &c.service).unwrap();
        let id = read_id(&home).unwrap();
        let moved = c.base.with_file_name(format!("{} moved", c.base.file_name().unwrap().to_string_lossy()));
        std::fs::rename(&c.base, &moved).unwrap();
        let guard = Cleanup { service: String::new(), base: moved.clone() };
        let home2 = own_home_with(&moved.join("data"), &real, &c.service).unwrap();
        assert_eq!(read_id(&home2).unwrap(), id, "a new keychain was made after the move");
        assert!(std::fs::read_dir(home2.join("Library/Keychains")).unwrap().flatten()
            .all(|e| !e.file_name().to_string_lossy().contains(".lost-")));
        drop(guard);
    }

    #[test]
    fn a_linked_library_is_refused() {
        let (_g, c, data) = setup("link");
        let home = c.base.join("home");
        std::fs::create_dir_all(&home).unwrap();
        std::os::unix::fs::symlink(real_home().join("Library"), home.join("Library")).unwrap();
        assert!(own_home_with(&data, &real_home(), &c.service).is_err());
    }

    #[test]
    fn clone_and_export_leave_the_keychain_out() {
        assert!(is_private_keychain_path(Path::new("/x/profiles/a/p/home/Library/Keychains/login.keychain-db")));
        assert!(is_private_keychain_path(Path::new("/x/profiles/a/p/home/.keychain-id")));
        assert!(!is_private_keychain_path(Path::new("/x/profiles/a/p/home/.gemini/state")));
        assert!(!is_private_keychain_path(Path::new("/Users/me/Library/Keychains/login.keychain-db")));
        assert!(!is_private_keychain_path(Path::new("/x/profiles/a/p/data/Cookies")));
    }

    /// Run the bash `own_home` from the `multip-lace` script against a profile dir.
    fn bash_own_home(profile: &Path, service: &str) -> bool {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../multip-lace");
        let code = r#"die() { echo "$*" >&2; exit 1; }
eval "$(awk '/^# >>> profile-keychain/{f=1} f{print} /^# <<< profile-keychain/{f=0}' "$3")"
PROFILE_KC_SERVICE="$2"
own_home "$1" >/dev/null"#;
        Command::new("bash").arg("-c").arg(code).arg("_").arg(profile).arg(service).arg(&script)
            .stdin(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(false)
    }

    #[test]
    fn bash_and_rust_open_each_others_profile_keychains() {
        let (_g, c, _d) = setup("cross");
        let real = real_home();
        let before = real_state();
        // bash creates, Rust opens
        let p1 = c.base.join("p1");
        std::fs::create_dir_all(p1.join("data")).unwrap();
        assert!(bash_own_home(&p1, &c.service), "bash own_home failed");
        let kc1 = p1.join("home/Library/Keychains").join(PROFILE_KC_FILE);
        let (ok, _) = out(&["add-generic-password", "-a", "a", "-s", "cross-item", "-w", "v1", kc1.to_str().unwrap()], &p1.join("home"));
        assert!(ok);
        own_home_with(&p1.join("data"), &real, &c.service).unwrap();
        let id1 = read_id(&p1.join("home")).unwrap();
        let pw1 = stored_password(&real, &c.service, &id1).unwrap();
        assert!(unlocks(&p1.join("home"), &kc1, &pw1));
        assert!(!unlocks(&p1.join("home"), &kc1, ""));
        assert!(out(&["find-generic-password", "-a", "a", "-s", "cross-item", "-w", kc1.to_str().unwrap()], &p1.join("home")).0);
        assert!(std::fs::read_dir(p1.join("home/Library/Keychains")).unwrap().flatten()
            .all(|e| !e.file_name().to_string_lossy().contains(".lost-")), "Rust re-created bash's keychain");
        // Rust creates, bash opens
        let p2 = c.base.join("p2");
        std::fs::create_dir_all(p2.join("data")).unwrap();
        own_home_with(&p2.join("data"), &real, &c.service).unwrap();
        let kc2 = p2.join("home/Library/Keychains").join(PROFILE_KC_FILE);
        let (ok, _) = out(&["add-generic-password", "-a", "a", "-s", "cross-item", "-w", "v2", kc2.to_str().unwrap()], &p2.join("home"));
        assert!(ok);
        assert!(bash_own_home(&p2, &c.service), "bash own_home failed on a Rust-made profile");
        assert!(std::fs::read_dir(p2.join("home/Library/Keychains")).unwrap().flatten()
            .all(|e| !e.file_name().to_string_lossy().contains(".lost-")), "bash re-created Rust's keychain");
        assert!(out(&["find-generic-password", "-a", "a", "-s", "cross-item", "-w", kc2.to_str().unwrap()], &p2.join("home")).0);
        // bash migrates an empty-password keychain too
        let p3 = c.base.join("p3");
        let kc3d = p3.join("home/Library/Keychains");
        std::fs::create_dir_all(&kc3d).unwrap();
        std::fs::create_dir_all(p3.join("data")).unwrap();
        let old3 = kc3d.join("login.keychain-db");
        assert!(security_i(&p3.join("home"), &format!("create-keychain -p \"\" \"{}\"", old3.display())));
        assert!(bash_own_home(&p3, &c.service));
        let kc3 = kc3d.join(PROFILE_KC_FILE);
        assert!(!unlocks(&p3.join("home"), &kc3, ""));
        assert_eq!(real_state(), before);
    }
}
