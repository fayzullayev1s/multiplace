//! How a profile directory is handed to an app — and whether an app can take one at all.
//!
//! A profile is only worth having when it gives the app a SEPARATE LOGIN. That needs a switch the
//! app itself honours for "keep everything in this folder". Three families have one:
//!
//!  * Chromium / Electron      `--user-data-dir=<dir>`
//!  * Firefox                  `-profile <dir> -no-remote`
//!  * Telegram Desktop         `-many -workdir <dir>/`
//!
//! Everything else is refused, on purpose. A sandboxed app (Telegram for macOS, Gemini, anything
//! from the Mac App Store) keeps its login in a container the system keys by bundle id: a second
//! window is the same account. Offering a profile for it would be a lie that only shows after the
//! user has set it up.
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Chromium,
    Firefox,
    Tdesktop,
}

impl Kind {
    /// The arguments that point the app at `data_dir`.
    pub fn args(self, data_dir: &Path) -> Vec<String> {
        let d = data_dir.display().to_string();
        match self {
            Kind::Chromium => vec![format!("--user-data-dir={d}")], // equals form, always
            Kind::Firefox => vec!["-profile".into(), d, "-no-remote".into()],
            // tdesktop wants the trailing separator, and `-many` or it hands off to the running copy
            Kind::Tdesktop => vec!["-many".into(), "-workdir".into(), format!("{d}/")],
        }
    }
}

/// Does this command line belong to the profile at `data_dir`? Value match, never a prefix.
pub fn cmd_matches(cmd: &[String], data_dir: &str, same: impl Fn(&str, &str) -> bool) -> bool {
    cmd.iter().enumerate().any(|(i, a)| {
        if let Some(v) = a.strip_prefix("--user-data-dir=") {
            return same(v, data_dir);
        }
        matches!(a.as_str(), "-profile" | "--profile" | "-workdir")
            && cmd.get(i + 1).is_some_and(|v| same(v, data_dir))
    })
}

/// A process's arguments as they were given. On Linux Electron apps (Goose, Factory) write their whole
/// command line back as ONE string, so "--user-data-dir=..." was never an argument of its own and their
/// clones read as stopped while they ran (2026-12-20). Split again before each " --", which keeps a
/// value with spaces in one piece.
pub fn unsquash(cmd: Vec<String>) -> Vec<String> {
    if cmd.len() != 1 || !cmd[0].contains(" --") {
        return cmd;
    }
    let mut parts = cmd[0].split(" --");
    let first = parts.next().unwrap_or_default().to_string();
    std::iter::once(first).chain(parts.map(|p| format!("--{p}"))).collect()
}

/// A helper process, not the one to ask to quit.
pub fn is_child(cmd: &[String]) -> bool {
    cmd.iter().any(|a| a.starts_with("--type=") || a == "-contentproc")
}

/// Which family an executable name belongs to, for Windows and Linux where the path IS the binary.
/// `None` for an app whose account cannot be separated there (see `needs_own_home`).
fn kind_by_exe(app: &Path) -> Option<Kind> {
    let stem = app.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    match stem.as_str() {
        "firefox" | "firefox-esr" => Some(Kind::Firefox),
        "telegram" | "telegram-desktop" => Some(Kind::Tdesktop),
        // Its account sits in the system credential store (Credential Manager, Secret Service),
        // which no flag or home folder moves. Only macOS has a way round it.
        "antigravity" => None,
        _ => Some(Kind::Chromium),
    }
}

/// Apps whose account or sessions live in the user's home folder, with the entries that hold them.
/// `--user-data-dir` moves none of these, so a profile gets a home folder of its own: links to
/// everything in the real one except these entries (and, on macOS, `Library` with its Keychain).
///
/// Antigravity (the agent app, not Antigravity IDE) keeps its Google sign-in in the login Keychain
/// and its agent state in `~/.gemini`. Tested 2026-11-26 against the running main app (2.35.2),
/// which stayed signed in throughout. The others were seen writing to the folders named here while
/// running as a profile, 2026-12-20. An entry may be two folders deep (`.config/devin`).
const OWN_HOME: &[(&str, &str, &[&str])] = &[
    // bundle id, executable name elsewhere, entries
    ("com.google.antigravity", "antigravity", &[".gemini"]),
    ("com.qoder.app", "qoder", &[".qoder", ".config/Qoder", ".config/com.qoder.app.stable"]),
    ("com.qoder.work", "qoderwork", &[".qoderwork", ".qoder"]),
    ("com.trae.app", "trae", &[".trae", ".config/Trae"]),
    (
        "com.exafunction.windsurf",
        "devin",
        &[".codeium", ".devin", ".devin-shared", ".windsurf", ".config/devin", ".local/share/devin"],
    ),
    ("dev.zcode.app", "zcode", &[".zcode"]), // its agent looks nowhere else; see `ENV_HOME` too
    (
        "com.github.githubapp",
        "githubcopilot",
        &[".copilot", ".config/github-copilot", ".config/com.github.githubapp", ".local/share/com.github.githubapp", ".cache/copilot"],
    ),
    (
        "ai.opencode.desktop",
        "opencode",
        &[
            ".config/opencode", ".local/share/opencode", ".local/state/opencode", ".cache/opencode",
            ".config/ai.opencode.desktop", ".local/share/ai.opencode.desktop",
        ],
    ),
    ("dev.kiro.desktop", "kiro", &[".kiro", ".kiro-shared", ".aws/sso"]),
];

/// Native apps that a home folder alone separates: they ignore `--user-data-dir`, which then only says
/// whose process it is. Two profiles of each ran side by side, 2026-12-20. Three others cannot be
/// separated: Zed and Cline close their second copy themselves, and Warp keeps its database in a group
/// container, which macOS gives to the app and not to the home folder.
const NATIVE: &[&str] = &["com.github.githubapp", "ai.opencode.desktop"];

/// The executable name without its separators, in small letters: "Kimi Code.exe" = "kimi-code".
/// An AppImage also says its version: "Cursor-3.35.11-aarch64.AppImage" = "cursor".
fn plain_stem(app: &Path) -> String {
    let mut stem = app.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    if app.extension().is_some_and(|e| e.eq_ignore_ascii_case("appimage")) {
        let tail = ["-", "_"].iter().flat_map(|c| stem.match_indices(c)).map(|(i, _)| i).filter(|i| {
            let t = &stem[i + 1..];
            t.starts_with(|c: char| c.is_ascii_digit()) || ["linux", "x64", "x86", "arm64", "aarch64", "amd64"].iter().any(|w| t.starts_with(w))
        });
        if let Some(i) = tail.min() {
            stem.truncate(i);
        }
    }
    let stem = stem.replace([' ', '-', '_'], "");
    if stem == "github" {
        return "githubcopilot".into(); // what the Copilot app calls its program on Windows; GitHub Desktop's differs
    }
    // "opencode-desktop.exe", "factory-desktop": the app's window, next to a command-line tool
    match stem.strip_suffix("desktop") {
        Some(s) if KNOWN.iter().any(|(e, _)| *e == s) => s.to_string(),
        _ => stem,
    }
}

/// Executable names, plain, of the apps that need no other sign of being able to run as a clone, with
/// the name people know. For Windows and Linux.
const KNOWN: &[(&str, &str)] = &[
    ("cursor", "Grok Build"), ("grokbuild", "Grok Build"), ("deepseekharness", "DeepSeek Harness"), ("hermes", "Hermes"),
    ("hermessetup", "Hermes"), ("kimicode", "Kimi Code"), ("zcode", "ZCode"), ("factory", "Factory"), ("goose", "Goose"),
    ("qoder", "Qoder"), ("qoderwork", "QoderWork"), ("trae", "Trae"), ("devin", "Devin"), ("kiro", "Kiro"),
    ("githubcopilot", "GitHub Copilot"), ("opencode", "OpenCode"),
];

pub fn name_of_known(app: &Path) -> Option<&'static str> {
    let stem = plain_stem(app);
    KNOWN.iter().find(|(e, _)| *e == stem).map(|(_, n)| *n)
}

pub fn known_by_name(app: &Path) -> bool {
    name_of_known(app).is_some()
}

fn is_app(app: &Path, bundle: &str, exe: &str) -> bool {
    if cfg!(target_os = "macos") {
        return plist(app, "CFBundleIdentifier").as_deref() == Some(bundle);
    }
    plain_stem(app) == exe
}

/// OpenCode: its windows talk to a service of its own on one fixed port, see `launch::opencode_port`.
pub fn is_opencode(app: &Path) -> bool {
    is_app(app, "ai.opencode.desktop", "opencode")
}

/// GitHub Copilot: it must be told its folder by name, see `launch`.
pub fn is_copilot(app: &Path) -> bool {
    is_app(app, "com.github.githubapp", "githubcopilot")
}

/// The home entries this app must have of its own, when it needs a home folder of its own.
pub fn own_home_entries(app: &Path) -> Option<&'static [&'static str]> {
    OWN_HOME.iter().find(|(b, e, _)| is_app(app, b, e)).map(|(_, _, v)| *v)
}

/// Must macOS itself be told of that home folder? `HOME` moves what an app finds through it, but not
/// `~/Library/Application Support` as Foundation gives it, where Qoder and a part of Trae keep theirs.
/// Antigravity was proven without.
pub fn moves_library(app: &Path) -> bool {
    needs_own_home(app) && plist(app, "CFBundleIdentifier").as_deref() != Some("com.google.antigravity")
}

/// Must this app be launched with a home folder of its own to get a separate login?
pub fn needs_own_home(app: &Path) -> bool {
    own_home_entries(app).is_some()
}

/// Apps that let the environment name the folder of their sign-in and sessions: the folder's name in
/// the profile's data folder, then each variable. Read in their code, 2026-12-20.
///
/// Goose keeps the AI keys, and Factory the key that locks its sign-in, in the system's credential
/// store, one for all profiles. Told not to, they keep them in that folder, which only its owner reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvIs {
    /// the profile's data folder
    Data,
    /// the app's folder in it
    Home,
    Text(&'static str),
}
type EnvVars = &'static [(&'static str, EnvIs)];
type EnvHome = (&'static str, &'static str, &'static str, EnvVars);
const ENV_HOME: &[EnvHome] = &[
    ("com.kimi.code.desktop", "kimicode", "kimi-home", &[("KIMI_CODE_HOME", EnvIs::Home)]),
    (
        "dev.zcode.app",
        "zcode",
        "",
        // it sets its own data folder at start, so the switch alone is ignored
        &[("ZCODE_DESKTOP_USER_DATA_DIR", EnvIs::Data)],
    ),
    (
        "com.electron.factory",
        "factory",
        "factory-home",
        &[("FACTORY_HOME_OVERRIDE", EnvIs::Home), ("FACTORY_DISABLE_KEYRING", EnvIs::Text("1"))],
    ),
    (
        "com.electron.goose",
        "goose",
        "goose-home",
        &[("GOOSE_PATH_ROOT", EnvIs::Home), ("GOOSE_DISABLE_KEYRING", EnvIs::Text("true"))],
    ),
];

/// This app's folder name and variables, when it is one of those.
pub fn env_home(app: &Path) -> Option<(&'static str, EnvVars)> {
    ENV_HOME.iter().find(|(b, e, _, _)| is_app(app, b, e)).map(|(_, _, dir, v)| (*dir, *v))
}

/// The ChatGPT app that carries Codex. It keeps its sign-in and its chats in `$CODEX_HOME`
/// (`~/.codex`), which `--user-data-dir` does not move. Given both `CODEX_ELECTRON_USER_DATA_PATH`
/// and `CODEX_HOME` it starts signed out beside the main one and takes another account. Tested
/// 2026-12-14 with ChatGPT 26.1204: the main `~/.codex` was not touched. The Keychain item it
/// shares, "Codex Safe Storage", is an encryption key and not an account.
pub fn is_codex(app: &Path) -> bool {
    if cfg!(target_os = "macos") {
        return plist(app, "CFBundleIdentifier").as_deref() == Some("com.openai.codex");
    }
    let stem = app.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    matches!(stem.as_str(), "chatgpt" | "codex")
}

/// Grok Build (Cursor until 2026-11-30). Its window's data moves with `--user-data-dir`, but the helper
/// that runs the agents keeps their sessions in `~/.grok/agent-host-daemon`, one for the whole
/// computer, unless `MOLTEN_GLASS_DAEMON_DIR` names another folder. Read in 3.35.4.
pub fn is_grok(app: &Path) -> bool {
    if cfg!(target_os = "macos") {
        return plist(app, "CFBundleIdentifier").as_deref() == Some("com.todesktop.230313mzl4w4u92");
    }
    matches!(plain_stem(app).as_str(), "cursor" | "grokbuild")
}

/// DeepSeek Harness. It keeps its sign-in, sessions and settings in `$DSH_HOME` (`~/.dsh`), which
/// `--user-data-dir` does not move. Given both, two profiles ran side by side, each asking to sign
/// in, and the main `~/.dsh` was not touched. Tested 2026-12-19 with 0.3.0-rc.4.
pub fn is_dsh(app: &Path) -> bool {
    if cfg!(target_os = "macos") {
        return plist(app, "CFBundleIdentifier").as_deref() == Some("com.deepseek.dsh");
    }
    is_dsh_exe(app)
}

/// "DeepSeek Harness.exe", "deepseek-harness": the name without its separators.
#[cfg_attr(target_os = "macos", allow(dead_code))]
fn is_dsh_exe(app: &Path) -> bool {
    let stem = app.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    stem.replace([' ', '-', '_'], "") == "deepseekharness"
}

/// Hermes (Nous Research). Its sign-ins, chats and settings are in `$HERMES_HOME` (`~/.hermes`), which
/// `--user-data-dir` does not move. Given a home of its own, two profiles ran side by side, each
/// asking to be set up, and the main one's files did not change. Tested 2026-12-19 on macOS.
pub fn is_hermes(app: &Path) -> bool {
    if cfg!(target_os = "macos") {
        return plist(app, "CFBundleIdentifier").is_some_and(|b| b == HERMES || b == HERMES_SETUP);
    }
    is_hermes_exe(app)
}

const HERMES: &str = "com.nousresearch.hermes";
/// What sits in /Applications is often only the installer, which opens the app it built in `~/.hermes`.
const HERMES_SETUP: &str = "com.nousresearch.hermes.setup";

#[cfg_attr(target_os = "macos", allow(dead_code))]
fn is_hermes_exe(app: &Path) -> bool {
    let stem = app.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    matches!(stem.as_str(), "hermes" | "hermes-setup")
}

/// The main install's checkout (4.6 GB). Profiles run from it instead of each fetching a copy.
pub fn hermes_root() -> Option<PathBuf> {
    let home = if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var("LOCALAPPDATA").ok()?).join("hermes")
    } else {
        PathBuf::from(std::env::var("HOME").ok()?).join(".hermes")
    };
    Some(home.join("hermes-agent")).filter(|d| d.is_dir())
}

/// The app that really runs when `app` is opened: for the Hermes installer, the Hermes it built.
/// `None` = the installer has not built one yet, so there is nothing to launch into a profile.
pub fn program(app: &Path) -> Option<PathBuf> {
    let setup = if cfg!(target_os = "macos") {
        plist(app, "CFBundleIdentifier").as_deref() == Some(HERMES_SETUP)
    } else {
        app.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("hermes-setup"))
    };
    if !setup {
        return Some(app.to_path_buf());
    }
    hermes_built(&hermes_root()?)
}

fn hermes_built(root: &Path) -> Option<PathBuf> {
    let places: &[&str] = if cfg!(target_os = "macos") {
        &["mac-arm64/Hermes.app", "mac/Hermes.app"]
    } else if cfg!(target_os = "windows") {
        &["win-unpacked/Hermes.exe", "win-arm64-unpacked/Hermes.exe"]
    } else {
        &["linux-unpacked/hermes", "linux-unpacked/Hermes", "linux-arm64-unpacked/hermes", "linux-arm64-unpacked/Hermes"]
    };
    places.iter().map(|p| root.join("apps/desktop/release").join(p)).find(|p| p.exists())
}

/// How to launch `app` into a profile. `None` = this app cannot hold a separate login.
///
/// macOS reads the bundle; elsewhere the executable name decides and unknown names are treated
/// as Chromium, which is what every other launchable entry on those systems is.
pub fn kind_of(app: &Path) -> Option<Kind> {
    if !cfg!(target_os = "macos") {
        return program(app).and_then(|p| kind_by_exe(&p));
    }
    // Mac App Store builds are sandboxed: the container is fixed, whatever the runtime.
    if app.join("Contents/_MASReceipt").exists() {
        return None;
    }
    let bid = plist(app, "CFBundleIdentifier").unwrap_or_default();
    if bid == "com.tdesktop.Telegram" {
        return Some(Kind::Tdesktop);
    }
    if NATIVE.contains(&bid.as_str()) {
        return Some(Kind::Chromium);
    }
    if bid == HERMES_SETUP {
        return program(app).map(|_| Kind::Chromium); // native itself; the app it opens is Electron
    }
    if bid.starts_with("org.mozilla.") {
        return Some(Kind::Firefox);
    }
    // Apps that carry the runtime but override where they keep data, so the switch is ignored.
    // (HDRezka-Client sets its own userData path; Arc manages its own profiles.)
    let stem = app.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    if bid == "com.openai.codex" {
        return Some(Kind::Chromium); // with a Codex folder of its own, see `is_codex`
    }
    // ChatGPT Classic is native and shares one OpenAI identity through the Keychain.
    // Codync and Magnitude set their own userData path at start and keep the account in ~/.codync and
    // ~/.magnitude, served by one background process on a fixed port. Read in their code 2026-12-13.
    if stem == "HDRezka-Client"
        || matches!(stem, "Codync" | "Magnitude")
        || bid == "company.thebrowser.Browser"
        || bid.starts_with("com.openai.")
        || bid.starts_with("com.multiproapp.")
        || bid.starts_with("com.multiplace.") // this app under its earlier name
    {
        return None;
    }
    let electron = app.join("Contents/Frameworks/Electron Framework.framework").exists();
    let browser = !electron && plist(app, "NSPrincipalClass").as_deref() == Some("BrowserCrApplication");
    if (electron || browser) && !sandboxed(app) {
        return Some(Kind::Chromium);
    }
    None
}

/// AI apps that all ask for an account. Opened once and not signed in to yet, they leave the same
/// traces as an app without accounts, so they are known by name.
fn signs_in(name: &str) -> bool {
    const APPS: [&str; 12] = [
        "kiro", "kimicode", "zcode", "qoder", "qoderwork", "trae", "factory", "devin", "windsurf", "deepseekharness", "grokbuild", "cursor",
    ];
    APPS.contains(&name.to_lowercase().replace([' ', '-', '_'], "").as_str())
}

/// Should the New Profile list offer this app?
///
/// Stricter than `kind_of`: a separate profile is pointless for an app nobody signs in to. An
/// Electron app that has been used on this machine and left no trace of a session (no cookies, no
/// web storage, no account file) is such an app, and is left out. One that has never been opened
/// has no data to judge by, so it stays.
pub fn offered(app: &Path) -> Option<Kind> {
    let kind = kind_of(app)?;
    let electron = app.join("Contents/Frameworks/Electron Framework.framework").exists();
    if kind == Kind::Chromium && electron {
        let name = app.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        // A dotfolder alone says little: Kiro makes `~/.kiro` before anybody signs in, and the
        // command-line tool of the same name may have made it. Its web data is what counts.
        let dot = |d: &Path| d.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.'));
        let used = crate::appdata::dirs_for(name).map(|v| v.iter().any(|d| !dot(d))).unwrap_or(false);
        let session = crate::appdata::evidence_for(name).unwrap_or(crate::appdata::Evidence::None);
        if used && session == crate::appdata::Evidence::None && !signs_in(name) {
            return None;
        }
    }
    Some(kind)
}

#[cfg(target_os = "macos")]
fn plist(app: &Path, key: &str) -> Option<String> {
    let out = std::process::Command::new("/usr/libexec/PlistBuddy")
        .arg("-c")
        .arg(format!("Print :{key}"))
        .arg(app.join("Contents/Info.plist"))
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}
#[cfg(not(target_os = "macos"))]
fn plist(_app: &Path, _key: &str) -> Option<String> {
    None
}

#[cfg(target_os = "macos")]
fn sandboxed(app: &Path) -> bool {
    std::process::Command::new("/usr/bin/codesign")
        .args(["-d", "--entitlements", "-", "--xml"])
        .arg(app)
        .output()
        .map(|o| {
            let s = String::from_utf8_lossy(&o.stdout);
            // <key>com.apple.security.app-sandbox</key><true/>
            s.split("com.apple.security.app-sandbox</key>")
                .nth(1)
                .is_some_and(|rest| rest.trim_start().starts_with("<true"))
        })
        .unwrap_or(false)
}
#[cfg(not(target_os = "macos"))]
fn sandboxed(_app: &Path) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }
    fn same(a: &str, b: &str) -> bool {
        a.trim_end_matches('/') == b.trim_end_matches('/')
    }

    #[test]
    fn each_family_gets_its_own_switch() {
        let d = Path::new("/p/data");
        assert_eq!(Kind::Chromium.args(d), v(&["--user-data-dir=/p/data"]));
        assert_eq!(Kind::Firefox.args(d), v(&["-profile", "/p/data", "-no-remote"]));
        assert_eq!(Kind::Tdesktop.args(d), v(&["-many", "-workdir", "/p/data/"]));
    }

    #[test]
    fn a_running_profile_is_recognised_in_every_family() {
        for k in [Kind::Chromium, Kind::Firefox, Kind::Tdesktop] {
            let mut cmd = v(&["/x/app"]);
            cmd.extend(k.args(Path::new("/p/work/data")));
            assert!(cmd_matches(&cmd, "/p/work/data", same), "{k:?}");
            assert!(!cmd_matches(&cmd, "/p/work2/data", same), "{k:?} must not match a sibling");
            assert!(!cmd_matches(&cmd, "/p/work", same), "{k:?} must not match a parent");
        }
    }

    #[test]
    fn helpers_are_not_the_main_process() {
        assert!(is_child(&v(&["x", "--type=renderer"])));
        assert!(is_child(&v(&["firefox", "-contentproc", "-profile", "/p"])));
        assert!(!is_child(&v(&["firefox", "-profile", "/p", "-no-remote"])));
    }

    #[test]
    fn antigravity_is_refused_where_its_account_cannot_be_moved() {
        assert_eq!(kind_by_exe(Path::new("Antigravity.exe")), None);
        assert_eq!(kind_by_exe(Path::new("/opt/antigravity/antigravity")), None);
        // the IDE keeps its sign-in in its data directory and stays offered
        assert_eq!(kind_by_exe(Path::new("/x/Antigravity IDE.exe")), Some(Kind::Chromium));
    }

    #[test]
    fn a_command_line_written_back_as_one_string_is_split_again() {
        let one = vec!["/usr/lib/goose/Goose --type=renderer --user-data-dir=/h/a b/data --lang=en-US".to_string()];
        let args = unsquash(one);
        assert!(is_child(&args));
        assert!(cmd_matches(&args, "/h/a b/data", |a, b| a == b));
        let plain = vec!["/usr/bin/goose".to_string(), "--user-data-dir=/x".to_string()];
        assert_eq!(unsquash(plain.clone()), plain);
        assert_eq!(unsquash(vec!["/opt/My App/app".into()]), vec!["/opt/My App/app".to_string()]);
    }

    #[test]
    fn executables_are_known_however_they_are_written() {
        let n = |p: &str| name_of_known(Path::new(p));
        assert_eq!(n("/p/opencode-desktop.exe"), Some("OpenCode"));
        assert_eq!(n("/opt/factory-desktop"), Some("Factory"));
        assert_eq!(n("/a/Cursor-3.35.11-aarch64.AppImage"), Some("Grok Build"));
        assert_eq!(n("/a/ZCode-4.2.1-linux-arm64.AppImage"), Some("ZCode"));
        assert_eq!(n("/a/GitHub-Copilot-linux-arm64.AppImage"), Some("GitHub Copilot"));
        assert_eq!(n("/p/GitHub Copilot/github.exe"), Some("GitHub Copilot"));
        assert_eq!(n("/p/GitHubDesktop.exe"), None);
        assert_eq!(n("/usr/bin/github-desktop"), None);
        assert_eq!(n("/p/telegram-desktop"), None);
    }

    #[test]
    fn deepseek_harness_is_known_by_its_executable() {
        assert!(is_dsh_exe(Path::new("/x/DeepSeek Harness.exe")));
        assert!(is_dsh_exe(Path::new("/opt/DeepSeek Harness/deepseek-harness")));
        assert!(!is_dsh_exe(Path::new("/x/DeepSeek.exe")));
    }

    #[test]
    fn hermes_is_found_where_its_installer_built_it() {
        assert!(is_hermes_exe(Path::new("/x/Hermes.exe")));
        assert!(is_hermes_exe(Path::new("/x/Hermes-Setup.exe")));
        assert!(!is_hermes_exe(Path::new("/x/Hermes Light.exe")));
        let root = std::env::temp_dir().join(format!("mp-hermes-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        assert_eq!(hermes_built(&root), None, "nothing built yet");
        let rel = if cfg!(target_os = "macos") {
            "mac/Hermes.app"
        } else if cfg!(target_os = "windows") {
            "win-unpacked/Hermes.exe"
        } else {
            "linux-unpacked/hermes"
        };
        let app = root.join("apps/desktop/release").join(rel);
        std::fs::create_dir_all(&app).unwrap();
        assert_eq!(hermes_built(&root), Some(app));
        std::fs::remove_dir_all(&root).unwrap();
        // any other app is its own program
        assert_eq!(program(Path::new("/x/Notion.app")), Some(PathBuf::from("/x/Notion.app")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_app_that_moves_with_the_switch_keeps_the_real_home() {
        let ag = Path::new("/Applications/Antigravity.app");
        if ag.exists() {
            assert!(needs_own_home(ag));
        }
        let ide = Path::new("/Applications/Antigravity IDE.app");
        if ide.exists() {
            assert!(!needs_own_home(ide), "the IDE must keep the plain --user-data-dir launch");
        }
        assert!(!needs_own_home(Path::new("/nonexistent/Nothing.app")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_folder_that_is_not_an_app_gets_no_profile() {
        assert_eq!(kind_of(Path::new("/nonexistent/Nothing.app")), None);
    }
}
