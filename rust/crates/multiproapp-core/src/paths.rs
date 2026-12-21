//! Per-OS locations. One place, so a wrong root can't be introduced piecemeal.
use crate::Error;
use std::path::PathBuf;

/// Root for all MultiProapp state.
///
/// Windows uses **LocalAppData**, not Roaming: profiles are gigabytes (Claude alone downloads ~11 GB
/// of Cowork bundles per profile), and Roaming is synced by enterprise roaming-profile policy — that
/// combination is how you fill a fileserver and make logins take ten minutes.
///
/// NOTE for Windows: the NSIS installer also installs into `%LOCALAPPDATA%\MultiProapp`, so the program
/// and the profiles share a directory. That was tested rather than assumed — a canary file inside
/// Profiles/ survived a silent uninstall, because Tauri's uninstaller removes the files it installed
/// instead of the tree. It stays safe only while that remains true, so if the installer ever gains a
/// "remove all data" step, the profiles root must move out from under it first.
pub fn root() -> Result<PathBuf, Error> {
    // the second is what the variable was called up to 0.5.0
    for name in ["MULTIPROAPP_HOME", "MULTIPLACE_HOME"] {
        if let Ok(over) = std::env::var(name) {
            if !over.is_empty() {
                return Ok(PathBuf::from(over));
            }
        }
    }
    let new = default_root("MultiProapp")?;
    if !new.join("Profiles").exists() {
        // the move waits while a clone is open, so until then its folder is still the one to use
        for n in EARLIER_NAMES {
            let old = default_root(n)?;
            if old.join("Profiles").is_dir() {
                return Ok(old);
            }
        }
    }
    Ok(new)
}

/// Where the app keeps its state when no variable says otherwise, under the name `brand`.
fn default_root(brand: &str) -> Result<PathBuf, Error> {
    let base = directories::BaseDirs::new().ok_or(Error::NoHome)?;
    Ok(if cfg!(target_os = "macos") {
        base.home_dir().join("Library/Application Support").join(brand)
    } else if cfg!(target_os = "windows") {
        base.data_local_dir().join(brand)
    } else {
        base.data_local_dir().join(brand.to_lowercase())
    })
}

/// Bring what earlier versions stored under the new name. The programs call this once, when they
/// start; `root()` never does, so a test or an example cannot move somebody's real clones.
pub fn take_over() {
    if ["MULTIPROAPP_HOME", "MULTIPLACE_HOME"].iter().any(|n| std::env::var(n).is_ok_and(|v| !v.is_empty())) {
        return;
    }
    let Ok(new) = default_root("MultiProapp") else { return };
    for n in EARLIER_NAMES {
        if let Ok(old) = default_root(n) {
            adopt(&old, &new);
        }
    }
}

/// What the app was called before, newest first: up to 0.5.0, the first 0.4.0 builds, and up to 0.3.6.
/// Kept in this one place:
/// without it, clones made by those versions would seem to be gone after an update.
const EARLIER_NAMES: [&str; 3] = ["MultiPlace", "MultiP-lace", "Multiapp"];

/// Move what an older version stored into the folder with the new name, unless a clone is open.
///
/// Entry by entry, because on Windows the installer also puts the program in both folders, so the
/// new one already exists. An entry that is already there is never replaced.
///
/// The old place of the profiles becomes a link to the new one: some apps note full paths inside their
/// own data (Kimi Code its sessions, editors their extensions), and those go on leading somewhere.
fn adopt(old: &std::path::Path, new: &std::path::Path) {
    let from = old.join("Profiles");
    if !from.is_dir() || new.join("Profiles").exists() || crate::proc::any_under(&from) {
        return;
    }
    if std::fs::create_dir_all(new).is_err() {
        return;
    }
    // Profiles first: whether it moved decides which folder is used
    if std::fs::rename(&from, new.join("Profiles")).is_err() {
        return;
    }
    #[cfg(unix)]
    let _ = std::os::unix::fs::symlink(new.join("Profiles"), &from);
    #[cfg(windows)]
    let _ = junction::create(new.join("Profiles"), &from);
    for name in ["Trash", "IconCache", "registry.local", "migrate-cache", "ui.json", "ai-activity.json"] {
        let to = new.join(name);
        if old.join(name).exists() && !to.exists() {
            let _ = std::fs::rename(old.join(name), to);
        }
    }
}

pub fn profiles_root() -> Result<PathBuf, Error> {
    Ok(root()?.join("Profiles"))
}

pub fn trash_root() -> Result<PathBuf, Error> {
    Ok(root()?.join("Trash"))
}

/// The directory actually passed to `--user-data-dir=`.
pub fn profile_data_dir(app: &str, name: &str) -> Result<PathBuf, Error> {
    Ok(profiles_root()?.join(app).join(name).join("data"))
}

/// Refuse to touch anything outside our own root. Ported from the bash `assert_inside_root`, which
/// exists because every destructive path in this tool is one bad join away from someone's home dir.
pub fn assert_inside_root(p: &std::path::Path) -> Result<(), Error> {
    // BOTH sides go through the same resolution. Resolving only one of them is what broke this
    // twice: canonicalising just the root rejected new children under a symlinked root, and then
    // canonicalising just the path rejected everything under a root that does not exist yet.
    let root_c = resolve_existing_prefix(&root()?);
    let p_c = resolve_existing_prefix(p);
    if p_c.starts_with(&root_c) {
        Ok(())
    } else {
        Err(Error::OutsideRoot(p_c.display().to_string()))
    }
}

/// Resolve as much of `p` as exists on disk, then re-attach the part that does not.
///
/// Canonicalising only when the WHOLE path exists is wrong, and wrong precisely on the write path.
/// On macOS `/var` and `/tmp` are symlinks: the root resolves to `/private/var/...` while a
/// not-yet-created child stays `/var/...`, so a plain `starts_with` rejected paths that were plainly
/// inside the root — every create, clone and rename into a fresh directory. Resolving the existing
/// prefix puts both sides in the same form, and still resolves any symlinked ancestor, which is what
/// the check is defending against.
fn resolve_existing_prefix(p: &std::path::Path) -> PathBuf {
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = p.to_path_buf();
    loop {
        if let Ok(c) = cur.canonicalize() {
            let mut out = c;
            for part in tail.iter().rev() {
                out.push(part);
            }
            return out;
        }
        let Some(name) = cur.file_name().map(|n| n.to_os_string()) else {
            return p.to_path_buf(); // reached the root without finding anything that exists
        };
        let Some(parent) = cur.parent().map(|q| q.to_path_buf()) else {
            return p.to_path_buf();
        };
        tail.push(name);
        cur = parent;
    }
}

/// Profile names may contain spaces and underscores (macOS allowed them; the PowerShell port did not,
/// so a profile made on one OS was unusable on the other). Path separators are never allowed.
pub fn validate_name(name: &str) -> Result<(), Error> {
    let bad = name.is_empty()
        || name.len() > 41
        || !name.chars().next().map(|c| c.is_ascii_alphanumeric()).unwrap_or(false)
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ' || c == '_' || c == '-')
        || name.ends_with(' ');
    if bad {
        return Err(Error::BadName(name.to_string()));
    }
    Ok(())
}

/// MULTIPROAPP_HOME is process-global, so every test that sets it must serialise against every other
/// one. cargo runs tests on threads by default, and without this a test reads the root another test
/// had just replaced — which showed up as one failure in parallel and none when run with
/// --test-threads=1, the most misleading shape a test failure can take.
#[cfg(test)]
pub(crate) static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
pub(crate) fn env_guard() -> std::sync::MutexGuard<'static, ()> {
    ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_allow_spaces_and_underscores() {
        // macOS allowed these; the PowerShell port rejected them, so a profile made on one OS was
        // unusable on the other. One implementation, one rule.
        for ok in ["work", "Work Account", "work_2", "a", "A1-b_c d"] {
            assert!(validate_name(ok).is_ok(), "{ok:?} should be valid");
        }
    }

    #[test]
    fn names_reject_path_tricks_and_edges() {
        for bad in ["", " lead", "trail ", "../escape", "a/b", "a\\b", "-dash", "_under", "a:b"] {
            assert!(validate_name(bad).is_err(), "{bad:?} should be rejected");
        }
        assert!(validate_name(&"x".repeat(64)).is_err(), "over-long name should be rejected");
    }

    #[test]
    fn root_honours_the_env_override() {
        let _g = super::env_guard();
        std::env::set_var("MULTIPROAPP_HOME", "/tmp/multiproapp-test-root");
        assert_eq!(root().unwrap(), std::path::PathBuf::from("/tmp/multiproapp-test-root"));
        std::env::remove_var("MULTIPROAPP_HOME");
    }

    /// The regression: a root reached through a symlinked ancestor, with a child that does not
    /// exist yet. macOS puts every temp dir behind the /var -> /private/var symlink, so this is the
    /// ordinary case there, not an exotic one.
    #[test]
    fn containment_allows_a_new_child_under_a_symlinked_root() {
        let _g = super::env_guard();
        let base = std::env::temp_dir().join(format!("ma-sym-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("real")).unwrap();
        std::env::set_var("MULTIPROAPP_HOME", base.join("real"));
        let child = base.join("real").join("Profiles").join("App").join("brand-new");
        assert!(child.canonicalize().is_err(), "the child must NOT exist for this test to mean anything");
        assert!(assert_inside_root(&child).is_ok(), "a new child inside the root must be allowed");
        assert!(assert_inside_root(&base.join("elsewhere")).is_err(), "outside the root must still be refused");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn containment_guard_rejects_outside_paths() {
        let _g = super::env_guard();
        std::env::set_var("MULTIPROAPP_HOME", "/tmp/multiproapp-test-root");
        assert!(assert_inside_root(std::path::Path::new("/tmp/multiproapp-test-root/Profiles/a")).is_ok());
        assert!(assert_inside_root(std::path::Path::new("/tmp/somewhere-else")).is_err());
        assert!(assert_inside_root(std::path::Path::new("/")).is_err());
        std::env::remove_var("MULTIPROAPP_HOME");
    }

    #[test]
    fn data_dir_layout_is_stable() {
        let _g = super::env_guard();
        std::env::set_var("MULTIPROAPP_HOME", "/tmp/multiproapp-test-root");
        let d = profile_data_dir("claude", "Work Account").unwrap();
        assert!(d.ends_with("Profiles/claude/Work Account/data") || d.ends_with(r"Profiles\claude\Work Account\data"));
        std::env::remove_var("MULTIPROAPP_HOME");
    }

    /// What an older version stored comes along under the new name, and nothing already there is replaced.
    #[test]
    fn adopts_the_folder_from_before_the_rename() {
        let base = std::env::temp_dir().join(format!("multiproapp-adopt-{}", std::process::id()));
        let (old, new) = (base.join("old"), base.join("new"));
        std::fs::create_dir_all(old.join("Profiles/claude/Work/data")).unwrap();
        std::fs::write(old.join("Profiles/claude/Work/data/login"), "x").unwrap();
        std::fs::create_dir_all(old.join("Trash/one")).unwrap();
        std::fs::write(old.join("ui.json"), "old").unwrap();
        // the Windows installer has already made the new folder and put the program in it
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join("program.exe"), "p").unwrap();
        std::fs::write(new.join("ui.json"), "new").unwrap();
        adopt(&old, &new);
        assert_eq!(std::fs::read_to_string(new.join("Profiles/claude/Work/data/login")).unwrap(), "x");
        assert!(new.join("Trash/one").is_dir() && new.join("program.exe").is_file());
        assert_eq!(std::fs::read_to_string(new.join("ui.json")).unwrap(), "new");
        // a full path an app noted inside its data still leads to the same file
        std::fs::write(old.join("Profiles/claude/Work/data/login"), "y").unwrap();
        assert_eq!(std::fs::read_to_string(new.join("Profiles/claude/Work/data/login")).unwrap(), "y");
        adopt(&old, &new);
        assert!(new.join("Profiles/claude/Work/data/login").is_file(), "a second start changes nothing");
        // profiles on both sides: both are left alone
        let other = base.join("other");
        std::fs::create_dir_all(other.join("Profiles/x")).unwrap();
        adopt(&other, &new);
        assert!(other.join("Profiles/x").is_dir() && !new.join("Profiles/x").exists());
        std::fs::remove_dir_all(&base).unwrap();
    }
}
