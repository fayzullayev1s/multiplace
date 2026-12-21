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
    if cfg!(not(target_os = "macos")) {
        if let Some(p) = crate::installed::find(reference) {
            return Ok(p);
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
    let program = crate::adapter::program(app).ok_or_else(|| {
        Error::LaunchFailed("Hermes is not set up yet: open it once and let it finish installing".into())
    })?;
    let app = program.as_path();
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
            let home = own_home(data_dir, crate::adapter::own_home_entries(app).unwrap_or_default())?;
            if crate::adapter::is_opencode(app) {
                opencode_port(&home, data_dir)?;
            }
            open.arg("--env").arg(format!("HOME={}", home.display()));
            if crate::adapter::moves_library(app) {
                open.arg("--env").arg(format!("CFFIXED_USER_HOME={}", home.display()));
            }
        }
        for (k, v) in env_home(app, data_dir)? {
            open.arg("--env").arg(format!("{k}={}", v.display()));
        }
        if crate::adapter::is_codex(app) {
            for (k, v) in codex_env(data_dir)? {
                open.arg("--env").arg(format!("{k}={}", v.display()));
            }
        }
        if crate::adapter::is_grok(app) {
            open.arg("--env").arg(format!("{GROK_ENV}={}", grok_home(data_dir)?.display()));
        }
        if crate::adapter::is_dsh(app) {
            open.arg("--env").arg(format!("DSH_HOME={}", dsh_home(data_dir)?.display()));
        }
        if crate::adapter::is_hermes(app) {
            for (k, v) in hermes_env(data_dir)? {
                open.arg("--env").arg(format!("{k}={}", v.display()));
            }
        }
        // stdin and stdout may be the MCP server's line to the AI: nothing else may touch them
        open.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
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
        // multiproapp: launched over SSH, Edge held the connection's pipe open and ssh never returned —
        // a ten-minute hang that looked like a test-harness problem and was not. The same applies to
        // any terminal, script or CI step: the shell would appear to freeze until the browser quits.
        // macOS avoids this only because `open -n` hands the launch to LaunchServices.
        let mut cmd = Command::new(app);
        if let Some(entries) = crate::adapter::own_home_entries(app) {
            let vars = plain_home(data_dir, entries)?;
            if crate::adapter::is_opencode(app) {
                opencode_port(&vars[0].1, data_dir)?;
            }
            if crate::adapter::is_copilot(app) {
                // On Windows it asks the system for the home folder, not USERPROFILE: two clones shared
                // the person's own `.copilot`, and the second one quit (seen 2026-12-20).
                cmd.env("COPILOT_HOME", vars[0].1.join(".copilot"));
            }
            cmd.envs(vars);
        }
        cmd.envs(env_home(app, data_dir)?);
        if crate::adapter::is_codex(app) {
            cmd.envs(codex_env(data_dir)?);
        }
        if crate::adapter::is_grok(app) {
            cmd.env(GROK_ENV, grok_home(data_dir)?);
        }
        if crate::adapter::is_dsh(app) {
            cmd.env("DSH_HOME", dsh_home(data_dir)?);
        }
        if crate::adapter::is_hermes(app) {
            cmd.envs(hermes_env(data_dir)?);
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

/// FNV-1a: the same number on every run, which std's hasher does not promise.
fn fnv1a(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// Give a profile's OpenCode a port of its own. Every OpenCode asks for 49374, so the service of a
/// second one did not start while the first was open (seen 2026-12-20). The port follows from the
/// profile's place, so a copy of a profile gets another one; below 28672 no system hands ports out.
fn opencode_port(home: &Path, data_dir: &Path) -> Result<(), Error> {
    let port = 20000 + (fnv1a(&data_dir.to_string_lossy()) & 0xffff_ffff) % 8000;
    let dir = home.join(".config").join("opencode");
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("service.json");
    let mut v: serde_json::Map<String, serde_json::Value> =
        std::fs::read(&file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if v.get("port").and_then(serde_json::Value::as_u64) == Some(port) {
        return Ok(());
    }
    v.insert("port".into(), port.into());
    let text = serde_json::to_vec_pretty(&v).map_err(|e| fail(&e.to_string()))?;
    let new = dir.join(".service.json.new"); // it holds the service's password: whole or not at all
    std::fs::write(&new, text)?;
    #[cfg(unix)]
    set_mode(&new, 0o600)?;
    std::fs::rename(&new, &file)?;
    Ok(())
}

/// The variables of `adapter::env_home`, with the folders they name made.
fn env_home(app: &Path, data_dir: &Path) -> Result<Vec<(&'static str, std::path::PathBuf)>, Error> {
    let Some((dir, vars)) = crate::adapter::env_home(app) else { return Ok(Vec::new()) };
    let home = if dir.is_empty() { data_dir.to_path_buf() } else { private_dir(data_dir, dir)? };
    Ok(vars
        .iter()
        .map(|(k, is)| {
            let v = match is {
                crate::adapter::EnvIs::Data => data_dir.to_path_buf(),
                crate::adapter::EnvIs::Home => home.clone(),
                crate::adapter::EnvIs::Text(t) => std::path::PathBuf::from(t),
            };
            (*k, v)
        })
        .collect())
}

/// Codex's own folder inside a profile's data folder (see `adapter::is_codex`).
pub const CODEX_HOME_DIR: &str = "codex-home";

/// The environment that gives Codex its own sign-in and chats. The folder holds the sign-in, so
/// nobody else may read it.
fn codex_env(data_dir: &Path) -> Result<[(&'static str, std::path::PathBuf); 2], Error> {
    let home = private_dir(data_dir, CODEX_HOME_DIR)?;
    Ok([("CODEX_ELECTRON_USER_DATA_PATH", data_dir.to_path_buf()), ("CODEX_HOME", home)])
}

/// Grok Build's own folder inside a profile's data folder (see `adapter::is_grok`). The bash and
/// PowerShell command lines use the same name.
pub const GROK_HOME_DIR: &str = "grok-home";
const GROK_ENV: &str = "MOLTEN_GLASS_DAEMON_DIR";

/// What Grok Build is told: its helper puts `daemon.sock` right in that folder, and a socket's path
/// may be 103 bytes long at most on macOS (107 on Linux), which a profile's path can pass. So it gets
/// a short link to the folder. Windows names its pipe after a hash of the path and needs none.
fn grok_home(data_dir: &Path) -> Result<std::path::PathBuf, Error> {
    let real = private_dir(data_dir, GROK_HOME_DIR)?;
    #[cfg(unix)]
    {
        let link = grok_link(&real)?;
        short_link(&link, &real)?;
        Ok(link)
    }
    #[cfg(not(unix))]
    Ok(real)
}

/// Where that link is: `~/.multiproapp/<hash of the folder's path>`.
#[cfg(unix)]
fn grok_link(real: &Path) -> Result<std::path::PathBuf, Error> {
    let home = directories::BaseDirs::new().ok_or(Error::NoHome)?.home_dir().to_path_buf();
    let h = fnv1a(&real.to_string_lossy());
    Ok(home.join(".multiproapp").join(format!("{h:016x}")))
}

/// Make the link, or make it again when it points elsewhere.
#[cfg(unix)]
fn short_link(link: &Path, target: &Path) -> Result<(), Error> {
    if let Some(dir) = link.parent() {
        std::fs::create_dir_all(dir)?;
        set_mode(dir, 0o700)?;
    }
    match std::fs::symlink_metadata(link) {
        Ok(m) if m.is_symlink() && std::fs::read_link(link)? == target => return Ok(()),
        Ok(m) if m.is_symlink() => std::fs::remove_file(link)?,
        Ok(_) => return Err(Error::Exists(link.display().to_string())),
        Err(_) => {}
    }
    std::os::unix::fs::symlink(target, link)?;
    Ok(())
}

/// DeepSeek Harness's own folder inside a profile's data folder (see `adapter::is_dsh`). The bash and
/// PowerShell command lines use the same name.
pub const DSH_HOME_DIR: &str = "dsh-home";

fn dsh_home(data_dir: &Path) -> Result<std::path::PathBuf, Error> {
    private_dir(data_dir, DSH_HOME_DIR)
}

/// Hermes's own folder inside a profile's data folder (see `adapter::is_hermes`). The bash and
/// PowerShell command lines use the same name.
pub const HERMES_HOME_DIR: &str = "hermes-home";

/// The environment that gives Hermes its own sign-ins and chats, run from the main install's files.
fn hermes_env(data_dir: &Path) -> Result<Vec<(&'static str, std::path::PathBuf)>, Error> {
    let mut v = vec![
        ("HERMES_HOME", private_dir(data_dir, HERMES_HOME_DIR)?),
        ("HERMES_DESKTOP_USER_DATA_DIR", data_dir.to_path_buf()),
    ];
    if let Some(root) = crate::adapter::hermes_root() {
        v.push(("HERMES_DESKTOP_HERMES_ROOT", root));
    }
    Ok(v)
}

/// A folder in the profile that holds a sign-in: created when missing, readable by its owner only.
fn private_dir(data_dir: &Path, name: &str) -> Result<std::path::PathBuf, Error> {
    let d = data_dir.join(name);
    std::fs::create_dir_all(&d)?;
    #[cfg(unix)]
    set_mode(&d, 0o700)?;
    Ok(d)
}

/// Entries of the real home no profile home shares: `Library` carries the login Keychain, `AppData`
/// is its like on Windows. Each app adds its own, see `adapter::own_home_entries`.
const PRIVATE_HOME_ENTRIES: &[&str] = &["Library", "AppData", ".Trash", ".CFUserTextEncoding"];

/// Keychain service name of the profile keychains' passwords in the user's REAL login keychain.
/// The bash `PROFILE_KC_SERVICE` in the `multiproapp` script must stay identical.
pub const PROFILE_KC_SERVICE: &str = "MultiProapp profile keychain";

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
pub fn own_home(data_dir: &Path, entries: &[&str]) -> Result<std::path::PathBuf, Error> {
    let real = directories::BaseDirs::new().ok_or(Error::NoHome)?.home_dir().to_path_buf();
    own_home_with(data_dir, &real, PROFILE_KC_SERVICE, entries)
}

/// The profile keychain's real file name (see `own_home_with` for why it is not `login.keychain-db`).
pub const PROFILE_KC_FILE: &str = "multiproapp.keychain-db";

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
    // versions up to 0.4.0 used other service names; the id is 16 random bytes, so it is enough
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
fn own_dir(p: &Path) -> Result<(), Error> {
    if let Ok(m) = std::fs::symlink_metadata(p) {
        if m.file_type().is_symlink() || !m.is_dir() {
            return Err(fail(&format!("{} must be a real folder", p.display())));
        }
    }
    std::fs::create_dir_all(p)?;
    Ok(())
}

/// Remove a link, never what it points to. A folder junction counts as a folder on Windows.
fn unlink(p: &Path) -> std::io::Result<()> {
    if cfg!(windows) && std::fs::remove_dir(p).is_ok() {
        return Ok(());
    }
    std::fs::remove_file(p)
}

/// Fill a profile's home: links to what the real one holds, but a folder of its own for each entry in
/// `entries`. New things appear in the real home over time, so what is missing is linked every launch.
fn link_home(home: &Path, real: &Path, entries: &[&str]) -> Result<(), Error> {
    let mut own: Vec<&str> = PRIVATE_HOME_ENTRIES.to_vec();
    own.extend(entries.iter().filter(|e| !e.contains('/')));
    for e in entries {
        // `.config/devin`: `.config` is a real folder here, with links to all but `devin`
        let (dir, _) = e.rsplit_once('/').unwrap_or(("", e));
        let mut at = String::new();
        for part in dir.split('/').filter(|p| !p.is_empty()) {
            if at.is_empty() {
                own.push(part);
                at = part.to_string();
            } else {
                at = format!("{at}/{part}");
            }
            // an earlier version linked the whole folder
            let d = home.join(&at);
            if std::fs::symlink_metadata(&d).is_ok_and(|m| m.file_type().is_symlink()) {
                unlink(&d)?;
            }
            own_dir(&d)?;
            let skip: Vec<&str> = entries
                .iter()
                .filter_map(|o| o.strip_prefix(&format!("{at}/")))
                .filter_map(|o| o.split('/').next())
                .collect();
            link_all(&d, &real.join(&at), &skip);
        }
        let d = home.join(e);
        if std::fs::symlink_metadata(&d).is_ok_and(|m| m.file_type().is_symlink()) {
            unlink(&d)?;
        }
        own_dir(&d)?;
    }
    link_all(home, real, &own);
    Ok(())
}

fn link_all(to: &Path, from: &Path, skip: &[&str]) {
    for e in std::fs::read_dir(from).into_iter().flatten().flatten() {
        let name = e.file_name();
        let Some(n) = name.to_str() else { continue };
        let link = to.join(&name);
        if !skip.contains(&n) && std::fs::symlink_metadata(&link).is_err() {
            link_one(&e.path(), &link);
        }
    }
}

#[cfg(unix)]
fn link_one(target: &Path, link: &Path) {
    let _ = std::os::unix::fs::symlink(target, link);
}

/// Windows asks for administrator rights for a symlink, but not for a folder junction or a hard link.
#[cfg(windows)]
fn link_one(target: &Path, link: &Path) {
    let name = link.file_name().and_then(|n| n.to_str()).unwrap_or("").to_lowercase();
    if name.starts_with("ntuser") {
        return; // the account's registry
    }
    // "My Documents" and the like are links already, closed to everybody
    if std::fs::symlink_metadata(target).map(|m| m.file_type().is_symlink()).unwrap_or(true) {
        return;
    }
    if target.is_dir() {
        // not `mklink`: one `cmd` per entry took minutes on a busy computer
        let _ = junction::create(target, link);
    } else {
        let _ = std::fs::hard_link(target, link);
    }
}

/// A profile's home on Windows and Linux: the same links, no Keychain to make.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn plain_home(data_dir: &Path, entries: &[&str]) -> Result<Vec<(&'static str, std::path::PathBuf)>, Error> {
    let real = directories::BaseDirs::new().ok_or(Error::NoHome)?.home_dir().to_path_buf();
    let home = data_dir.parent().ok_or_else(|| fail("profile has no parent"))?.join("home");
    if home == real {
        return Err(fail("profile home would be the real home"));
    }
    own_dir(&home)?;
    #[cfg(unix)]
    set_mode(&home, 0o700)?;
    link_home(&home, &real, entries)?;
    if cfg!(windows) {
        let (roaming, local) = (home.join("AppData").join("Roaming"), home.join("AppData").join("Local"));
        own_dir(&roaming)?;
        own_dir(&local)?;
        return Ok(vec![("USERPROFILE", home), ("APPDATA", roaming), ("LOCALAPPDATA", local)]);
    }
    Ok(vec![("HOME", home)])
}

#[cfg(unix)]
fn own_home_with(data_dir: &Path, real: &Path, service: &str, entries: &[&str]) -> Result<std::path::PathBuf, Error> {
    let base = data_dir.parent().ok_or_else(|| fail("profile has no parent"))?;
    let home = base.join("home");
    if home == real {
        return Err(fail("profile home would be the real home"));
    }
    let keychains = home.join("Library/Keychains");
    for d in [&home, &home.join("Library"), &keychains] {
        own_dir(d)?;
    }
    set_mode(&home, 0o700)?;
    set_mode(&keychains, 0o700)?;

    link_home(&home, real, entries)?;

    // macOS finds the login keychain at `login.keychain-db`, but securityd refuses to unlock a file
    // of that name with an explicit password (the error says the password is wrong, even for the
    // right one). So the keychain is the real file `multiproapp.keychain-db`, and `login.keychain-db`
    // is a relative link to it: the app resolves the link, we unlock the real file.
    let kc = keychains.join(PROFILE_KC_FILE);
    let login = keychains.join("login.keychain-db");
    if std::fs::symlink_metadata(&kc).map(|m| m.file_type().is_symlink()).unwrap_or(false) {
        return Err(fail("the profile keychain is a link"));
    }
    // Versions up to 0.4.0 gave the real file another name, and the link still says which.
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
pub fn own_home(_data_dir: &Path, _entries: &[&str]) -> Result<std::path::PathBuf, Error> {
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
        "multiproapp-probe-{}-{}",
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
        let service = format!("MultiProapp TEST profile keychain {tag}-{}", std::process::id());
        let base = std::env::temp_dir().join(format!("multiproapp home test {tag}-{}", std::process::id()));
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
        let home = own_home_with(&data, &real_home(), &c.service, &[".gemini"]).unwrap();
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
        assert_eq!(own_home_with(&data, &real, &c.service, &[".gemini"]).unwrap(), home);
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

        own_home_with(&data, &real_home(), &c.service, &[".gemini"]).unwrap();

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
        let home = own_home_with(&data, &real, &c.service, &[".gemini"]).unwrap();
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
        own_home_with(&data, &real, &c.service, &[".gemini"]).unwrap();
        assert!(t.elapsed().as_secs() < 20, "took suspiciously long");

        let aside: Vec<_> = std::fs::read_dir(home.join("Library/Keychains")).unwrap().flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("multiproapp.keychain-db.lost-")).collect();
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
        let home = own_home_with(&data, &real, &c.service, &[".gemini"]).unwrap();
        let id = read_id(&home).unwrap();
        let moved = c.base.with_file_name(format!("{} moved", c.base.file_name().unwrap().to_string_lossy()));
        std::fs::rename(&c.base, &moved).unwrap();
        let guard = Cleanup { service: String::new(), base: moved.clone() };
        let home2 = own_home_with(&moved.join("data"), &real, &c.service, &[".gemini"]).unwrap();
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
        assert!(own_home_with(&data, &real_home(), &c.service, &[".gemini"]).is_err());
    }

    #[test]
    fn clone_and_export_leave_the_keychain_out() {
        assert!(is_private_keychain_path(Path::new("/x/profiles/a/p/home/Library/Keychains/login.keychain-db")));
        assert!(is_private_keychain_path(Path::new("/x/profiles/a/p/home/.keychain-id")));
        assert!(!is_private_keychain_path(Path::new("/x/profiles/a/p/home/.gemini/state")));
        assert!(!is_private_keychain_path(Path::new("/Users/me/Library/Keychains/login.keychain-db")));
        assert!(!is_private_keychain_path(Path::new("/x/profiles/a/p/data/Cookies")));
    }

    /// Run the bash `own_home` from the `multiproapp` script against a profile dir.
    fn bash_own_home(profile: &Path, service: &str) -> bool {
        let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../multiproapp");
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
        own_home_with(&p1.join("data"), &real, &c.service, &[".gemini"]).unwrap();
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
        own_home_with(&p2.join("data"), &real, &c.service, &[".gemini"]).unwrap();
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

#[cfg(test)]
mod home_links {
    use super::*;

    #[test]
    fn each_opencode_profile_gets_a_port_and_keeps_its_password() {
        let t = std::env::temp_dir().join(format!("mp-port-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let port = |p: &str| {
            let (home, data) = (t.join(p).join("home"), t.join(p).join("data"));
            opencode_port(&home, &data).unwrap();
            let v: serde_json::Value = serde_json::from_slice(&std::fs::read(home.join(".config/opencode/service.json")).unwrap()).unwrap();
            (v["port"].as_u64().unwrap(), v["password"].as_str().map(String::from))
        };
        let (a, _) = port("a");
        assert!((20000..28000).contains(&a));
        std::fs::write(t.join("a/home/.config/opencode/service.json"), r#"{"password":"x","port":49374}"#).unwrap();
        assert_eq!(port("a"), (a, Some("x".into())));
        assert_ne!(port("b").0, a);
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn a_profiles_home_links_all_but_the_apps_own_entries() {
        let t = std::env::temp_dir().join(format!("mp-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let (real, home) = (t.join("real"), t.join("p").join("home"));
        for d in [".ssh", ".devin", ".config/devin", ".config/gh", ".local/share/devin", ".local/share/fonts", "Library"] {
            std::fs::create_dir_all(real.join(d)).unwrap();
        }
        std::fs::write(real.join(".devin/account"), "main").unwrap();
        std::fs::write(real.join(".gitconfig"), "git").unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let entries = [".devin", ".config/devin", ".local/share/devin"];
        link_one(&real.join(".config"), &home.join(".config")); // as an earlier version left it
        for _ in 0..2 {
            link_home(&home, &real, &entries).unwrap();
            for shared in [".ssh", ".config/gh", ".local/share/fonts"] {
                assert!(std::fs::symlink_metadata(home.join(shared)).unwrap().file_type().is_symlink(), "{shared}");
            }
            for own in entries {
                assert!(std::fs::symlink_metadata(home.join(own)).unwrap().is_dir(), "{own}");
                assert_eq!(std::fs::read_dir(home.join(own)).unwrap().count(), 0, "{own}");
            }
            assert!(home.join(".gitconfig").exists());
            assert!(!home.join("Library").exists());
        }
        assert!(real.join(".config/gh").is_dir() && real.join(".devin/account").exists());
        std::fs::remove_dir_all(&t).unwrap();
    }
}
