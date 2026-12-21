// The MultiProapp desktop UI.
//
// `windows_subsystem = "windows"` is what stops a console window appearing behind the UI on
// Windows. Without it a Tauri app still opens a terminal, which is exactly the complaint that
// prompted this program: "when I open it, it works like a terminal — that is unprofessional".
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use multiproapp_core::{appdata, archive, batch, icons, launch, paths, profile, trash};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{Emitter, Manager};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_updater::UpdaterExt;

mod mcp;
mod tray;

#[derive(Serialize)]
struct ProfileDto {
    app: String,
    name: String,
    running: bool,
    /// false when processes existed that we could not inspect — the UI must not claim "stopped"
    certain: bool,
}

#[derive(Serialize)]
struct AppDto {
    name: String,
    path: String,
}

#[tauri::command(async)]
fn list_profiles() -> Result<Vec<ProfileDto>, String> {
    let mut v: Vec<ProfileDto> = profile::list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|p| ProfileDto { app: p.app, name: p.name, running: p.running, certain: p.certain })
        .collect();
    v.sort_by_key(|p| (p.app.to_lowercase(), p.name.to_lowercase()));
    Ok(v)
}

#[tauri::command(async)]
fn create_profile(app: String, name: String) -> Result<String, String> {
    profile::create(&app, &name)
        .map(|p| p.display().to_string())
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn launch_profile(app: String, name: String) -> Result<(), String> {
    profile::launch_profile(&app, &app, &name, &[]).map_err(|e| e.to_string())
}

/// Ask the app to quit. Never force-kills — a refusal is reported to the UI as a message, not as a
/// silent failure, and the profile stays exactly as it was.
#[tauri::command(async)]
fn stop_profile(app: String, name: String) -> Result<bool, String> {
    profile::stop(&app, &name, 20).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn profiles_root() -> Result<String, String> {
    paths::profiles_root().map(|p| p.display().to_string()).map_err(|e| e.to_string())
}

/// Apps on this machine that can hold a SEPARATE LOGIN in a profile, for the New Profile dialog.
/// Not every installed app: a sandboxed or native app (Telegram for macOS, Gemini) shares one
/// login across every window, and an app nobody signs in to (OBS, UTM) gains nothing from a
/// profile. `adapter::offered` decides.
#[tauri::command(async)]
fn detect_apps() -> Vec<AppDto> {
    let mut out: Vec<AppDto> = Vec::new();
    let mut push = |name: String, path: PathBuf| {
        if path.exists()
            && !out.iter().any(|a| a.name == name)
            && multiproapp_core::adapter::offered(&path).is_some()
        {
            out.push(AppDto { name, path: path.display().to_string() });
        }
    };

    if cfg!(target_os = "macos") {
        for dir in ["/Applications", "/Applications/Utilities"] {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.extension().and_then(|s| s.to_str()) == Some("app") {
                        if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                            push(stem.to_string(), p.clone());
                        }
                    }
                }
            }
        }
    } else {
        for (name, path) in multiproapp_core::installed::apps() {
            push(name, path);
        }
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// Does this app reference resolve to something launchable? Lets the dialog say so before a profile
/// is created, rather than failing at first launch.
#[tauri::command(async)]
fn app_exists(app: String) -> bool {
    launch::resolve_app(&app).is_ok()
}

/// Can a profile for this app hold its own login? "ok", "missing" (no such app), or "nologin"
/// (it exists, but every window of it shares one login — a profile would be for show).
#[tauri::command(async)]
fn app_check(app: String) -> &'static str {
    match launch::resolve_app(&app) {
        Err(_) => "missing",
        Ok(p) if multiproapp_core::adapter::kind_of(&p).is_none() => "nologin",
        Ok(_) => "ok",
    }
}


/// Where a Start Menu shortcut for this build would live.
#[cfg(windows)]
fn start_menu_lnk() -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    Some(PathBuf::from(appdata).join(r"Microsoft\Windows\Start Menu\Programs\MultiProapp.lnk"))
}

/// Is this build already in the Start Menu?
#[tauri::command(async)]
fn in_start_menu() -> bool {
    #[cfg(windows)]
    {
        start_menu_lnk().map(|p| p.exists()).unwrap_or(false)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Put this build in the Start Menu, on request.
///
/// A portable .exe is not registered anywhere by Windows — only an installer creates Start Menu
/// entries — so running one from the Desktop leaves nothing in the Start Menu. This offers it as an
/// explicit action rather than doing it silently on first run, which would be a surprising thing for
/// a portable program to do to someone's machine.
///
/// The shortcut is written through WScript.Shell rather than by hand: a .lnk is a COM-serialised
/// binary format, and driving IShellLink from here would mean a pile of unsafe FFI for one file.
#[tauri::command(async)]
fn add_to_start_menu() -> Result<String, String> {
    #[cfg(windows)]
    {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let lnk = start_menu_lnk().ok_or("APPDATA is not set")?;
        if let Some(dir) = lnk.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let script = format!(
            "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('{lnk}');\
             $s.TargetPath='{exe}';$s.WorkingDirectory='{dir}';$s.IconLocation='{exe},0';\
             $s.Description='Run multiple isolated profiles of the same app';$s.Save()",
            lnk = lnk.display(),
            exe = exe.display(),
            dir = exe.parent().map(|p| p.display().to_string()).unwrap_or_default(),
        );
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .map_err(|e| e.to_string())?;
        if !lnk.exists() {
            return Err(format!(
                "could not create the shortcut: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        Ok(lnk.display().to_string())
    }
    #[cfg(not(windows))]
    {
        Err("Start Menu shortcuts are a Windows feature".into())
    }
}


#[tauri::command(async)]
fn clone_profile(app: String, from: String, to: String) -> Result<(), String> {
    profile::clone_profile(&app, &from, &to).map(|_| ()).map_err(|e| e.to_string())
}

/// Create one empty profile per name. Each name succeeds or fails on its own; at most 20 names and
/// no repeats (case-insensitive), otherwise those items come back with `ok: false`.
#[tauri::command(async)]
fn create_profiles(app: String, names: Vec<String>) -> Vec<batch::BatchItem> {
    batch::create_many(&app, &names)
}

/// Clone `from` once per name, with the same per-name results and limits as `create_profiles`.
#[tauri::command(async)]
fn clone_profiles(app: String, from: String, names: Vec<String>) -> Vec<batch::BatchItem> {
    batch::clone_many(&app, &from, &names)
}

/// The app's real icon as a `data:image/png;base64,...` URI (128 px; `image/svg+xml` on Linux for
/// vector icons), or null. `app` may be a name, a profile folder key or a path. Cached on disk.
#[tauri::command(async)]
fn app_icon(app: String) -> Option<String> {
    icons::app_icon(&app)
}

#[tauri::command(async)]
fn rename_profile(app: String, old: String, new: String) -> Result<(), String> {
    profile::rename(&app, &old, &new).map(|_| ()).map_err(|e| e.to_string())
}

/// Remove a profile. It is MOVED to MultiProapp's Trash, never deleted, and the caller is told where it
/// went so the UI can say so — a profile holds real logins and a misclick has to be recoverable.
#[tauri::command(async)]
fn delete_profile(app: String, name: String, stamp: String) -> Result<String, String> {
    profile::delete_to_trash(&app, &name, &stamp)
        .map(|p| p.display().to_string())
        .map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn profile_size(app: String, name: String) -> Result<u64, String> {
    profile::size_bytes(&app, &name).map_err(|e| e.to_string())
}

/// Open the folder that holds every profile.
#[tauri::command(async)]
fn reveal_root() -> Result<(), String> {
    let dir = paths::profiles_root().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    profile::open_folder(&dir).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn reveal_profile(app: String, name: String) -> Result<(), String> {
    profile::reveal(&app, &name).map_err(|e| e.to_string())
}

/// The account folders a Claude profile keeps sessions in. Claude shows only the signed-in one, so after
/// switching accounts the old sessions are still on disk, in a folder the app no longer opens.
#[tauri::command(async)]
fn claude_accounts(profile: String) -> Result<Vec<multiproapp_core::claude::Account>, String> {
    multiproapp_core::claude::accounts(&profile).map_err(|e| e.to_string())
}

/// Copy Claude Code sessions as independent copies. `to_account` names the destination's account folder;
/// without it a copy goes to the signed-in one, and one within a single install is refused.
#[tauri::command(async)]
fn transfer_sessions(from: String, to: String, ids: Vec<String>, to_account: Option<String>) -> Result<multiproapp_core::chats::Copied, String> {
    multiproapp_core::claude::copy(&from, &to, &ids, to_account.as_deref().filter(|a| !a.is_empty())).map_err(|e| e.to_string())
}

/// Chats of any app whose chats can be copied, Claude's too.
#[tauri::command(async)]
fn app_chats(app: String, profile: String) -> Result<Vec<multiproapp_core::chats::Chat>, String> {
    multiproapp_core::chats::list(&app, &profile).map_err(|e| e.to_string())
}

/// `None`: the destination is open, and must be closed first.
#[tauri::command(async)]
fn copy_chats(app: String, from: String, to: String, ids: Vec<String>) -> Result<Option<multiproapp_core::chats::Copied>, String> {
    match multiproapp_core::chats::copy(&app, &from, &to, &ids) {
        Ok(c) => Ok(Some(c)),
        Err(multiproapp_core::Error::Running(_)) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

/// Write chosen Claude sessions to a file that can be carried to another computer.
#[tauri::command(async)]
fn export_sessions(profile: String, out: String, ids: Vec<String>) -> Result<multiproapp_core::claude::Exported, String> {
    multiproapp_core::claude::export(&profile, std::path::Path::new(&out), &ids).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn import_sessions(profile: String, file: String) -> Result<multiproapp_core::chats::Copied, String> {
    multiproapp_core::claude::import(&profile, std::path::Path::new(&file)).map_err(|e| e.to_string())
}

#[derive(Serialize)]
struct AppDataDto {
    name: String,
    evidence: String,
    dirs: usize,
}

/// Applications on this machine that hold a session worth keeping.
///
/// Carries no sizes. It used to, and measuring them is what made the Back Up window sit on a
/// spinner: every app's tree was walked in full before the first row could be drawn, and Claude's
/// is gigabytes. The window now draws immediately and asks `app_data_size` per app afterwards.
#[tauri::command(async)]
fn list_app_data() -> Result<Vec<AppDataDto>, String> {
    Ok(appdata::installed()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|a| AppDataDto {
            name: a.name,
            evidence: a.evidence.label().to_string(),
            dirs: a.dirs.len(),
        })
        .collect())
}


/// Bytes one app holds. Slow on purpose — called once per visible row, never in a loop up front.
#[tauri::command(async)]
fn app_data_size(app: String) -> Result<u64, String> {
    appdata::size_of(&app).map_err(|e| e.to_string())
}

fn now_stamp() -> String {
    // no chrono for one string: seconds since the epoch is unique per archive and sorts correctly
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

/// Archive an app's data, or just the files that carry its login.
#[tauri::command(async)]
fn backup_app(app: String, out: String, scope: String) -> Result<String, String> {
    let scope = match scope.as_str() {
        "login" => archive::Scope::Login,
        "sessions" => archive::Scope::Sessions,
        "everything" => archive::Scope::Everything,
        other => return Err(format!("unknown backup scope '{other}'")),
    };
    let dirs = appdata::dirs_for(&app).map_err(|e| e.to_string())?;
    if dirs.is_empty() {
        return Err(format!("no local data found for '{app}'"));
    }
    let s = archive::create(&app, &dirs, std::path::Path::new(&out), scope, false, &now_stamp())
        .map_err(|e| e.to_string())?;
    Ok(format!("{} file(s), {} — {}", s.files, human(s.bytes), s.path.display()))
}

/// A whole profile into one file: login, settings and history. Restore brings it back.
#[tauri::command(async)]
fn export_profile(app: String, name: String, out: String) -> Result<String, String> {
    let s = profile::export(&app, &name, std::path::Path::new(&out), &now_stamp()).map_err(|e| e.to_string())?;
    Ok(format!("{} file(s), {} — {}", s.files, human(s.bytes), s.path.display()))
}

/// What is inside an archive, before anything is written.
#[tauri::command(async)]
fn archive_info(path: String) -> Result<serde_json::Value, String> {
    let m = archive::read_manifest(std::path::Path::new(&path)).map_err(|e| e.to_string())?;
    serde_json::to_value(m).map_err(|e| e.to_string())
}

/// Put an archive back. Merges into what is there; anything overwritten is staged to Trash first.
#[tauri::command(async)]
fn restore_archive(path: String) -> Result<String, String> {
    let s = archive::restore(std::path::Path::new(&path), &now_stamp()).map_err(|e| e.to_string())?;
    let mut msg = format!("{} file(s), {} restored", s.files, human(s.bytes));
    if let Some(t) = s.staged {
        msg.push_str(&format!(" — replaced files kept in {}", t.display()));
    }
    Ok(msg)
}

fn human(b: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{b} B") } else { format!("{v:.1} {}", U[i]) }
}


/// What is in MultiProapp's Trash: deleted profiles, moved-aside sessions, files a restore replaced.
#[tauri::command(async)]
fn trash_list() -> Result<Vec<trash::TrashItem>, String> {
    trash::list().map_err(|e| e.to_string())
}

/// How many entries are in Trash — cheap, for the header badge. `trash_list` walks every entry to
/// size it, which on gigabytes of deleted profiles is not something to do on every start.
#[tauri::command(async)]
fn trash_count() -> usize {
    paths::trash_root()
        .ok()
        .and_then(|r| std::fs::read_dir(r).ok())
        .map(|rd| rd.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)).count())
        .unwrap_or(0)
}

/// Put a deleted profile back. Refuses when a profile of that name exists again.
#[tauri::command(async)]
fn trash_restore(id: String) -> Result<String, String> {
    trash::restore(&id).map(|p| p.display().to_string()).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn trash_delete(id: String) -> Result<String, String> {
    trash::remove(&id).map(human).map_err(|e| e.to_string())
}

/// This and `trash_delete` are the only permanent deletions, each from an explicit, confirmed click.
#[tauri::command(async)]
fn trash_empty() -> Result<String, String> {
    let (n, bytes) = trash::empty().map_err(|e| e.to_string())?;
    Ok(format!("{n} item(s), {}", human(bytes)))
}

/* ---------------------------------------------------------------- updates
   New versions are GitHub releases. `latest.json` on the newest release names the file for each
   platform plus its signature; the updater refuses a file that the release key did not sign. */

#[derive(Serialize, Clone)]
struct UpdateDto {
    version: String,
    current: String,
    notes: String,
}

/// The update found by the last check, so a window that loads after the check still sees it.
#[derive(Default)]
struct UpdateState {
    found: Mutex<Option<UpdateDto>>,
    notified: Mutex<Option<String>>,
}

async fn find_update(app: &tauri::AppHandle) -> Result<Option<UpdateDto>, String> {
    let u = match app.updater().map_err(|e| e.to_string())?.check().await {
        Ok(u) => u,
        // The newest release carries no update file (older releases did not): nothing to install.
        Err(tauri_plugin_updater::Error::ReleaseNotFound) => None,
        Err(e) => return Err(format!("couldn't reach GitHub ({e})")),
    };
    let dto = u.map(|u| UpdateDto {
        version: u.version.clone(),
        current: u.current_version.clone(),
        notes: u.body.clone().unwrap_or_default(),
    });
    *app.state::<UpdateState>().found.lock().unwrap() = dto.clone();
    Ok(dto)
}

/// Tell the user once per version: a system notification and a banner in the window.
fn announce(app: &tauri::AppHandle, u: &UpdateDto) {
    let st = app.state::<UpdateState>();
    let mut seen = st.notified.lock().unwrap();
    if seen.as_deref() == Some(u.version.as_str()) {
        return;
    }
    *seen = Some(u.version.clone());
    let _ = app.emit("update-available", u.clone());
    let _ = app
        .notification()
        .builder()
        .title(format!("MultiProapp {} is available", u.version))
        .body("Open MultiProapp and click Update to install it.")
        .show();
}

/// Checks a few seconds after start, then every six hours. A failed check (offline, GitHub
/// down) is silent: the next one tries again.
fn watch_for_updates(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(5));
        loop {
            if let Ok(Some(u)) = tauri::async_runtime::block_on(find_update(&app)) {
                announce(&app, &u);
            }
            std::thread::sleep(std::time::Duration::from_secs(6 * 60 * 60));
        }
    });
}

/// The update already found, if any (the window asks on load).
#[tauri::command(async)]
fn pending_update(st: tauri::State<UpdateState>) -> Option<UpdateDto> {
    st.found.lock().unwrap().clone()
}

/// "Check for updates" in Settings.
#[tauri::command(async)]
async fn check_update(app: tauri::AppHandle) -> Result<Option<UpdateDto>, String> {
    find_update(&app).await
}

/// Download, verify the signature, install, restart. On Windows the installer closes the app
/// and starts the new one itself.
#[tauri::command(async)]
async fn install_update(app: tauri::AppHandle) -> Result<(), String> {
    let u = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "MultiProapp is already up to date.".to_string())?;
    u.download_and_install(|_, _| {}, || {}).await.map_err(|e| e.to_string())?;
    app.restart();
}

/// Language and theme, kept in one file because the window and the Mac's menu bar app are separate
/// apps and do not see each other's web storage.
fn prefs_file() -> Result<std::path::PathBuf, String> {
    multiproapp_core::paths::root().map(|r| r.join("ui.json")).map_err(|e| e.to_string())
}

fn read_prefs() -> Option<serde_json::Value> {
    serde_json::from_slice(&std::fs::read(prefs_file().ok()?).ok()?).ok()
}

#[tauri::command(async)]
fn shared_prefs(app: tauri::AppHandle) -> Option<serde_json::Value> {
    tray::relabel(&app);
    read_prefs()
}

#[tauri::command(async)]
fn set_shared_prefs(app: tauri::AppHandle, lang: String, theme: String) -> Result<(), String> {
    let f = prefs_file()?;
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    std::fs::write(f, serde_json::json!({ "lang": lang, "theme": theme }).to_string()).map_err(|e| e.to_string())?;
    tray::relabel(&app);
    Ok(())
}

#[tauri::command(async)]
fn app_version(app: tauri::AppHandle) -> String {
    app.package_info().version.to_string()
}

/// An update replaces what is inside the app but keeps its file, so one that came from 0.5.0 is still
/// `MultiPlace.app` in Applications. Give the file the new name and open it again from there.
/// `false` when there is nothing to do or it did not work: the app then just runs where it is.
#[cfg(target_os = "macos")]
fn take_new_file_name() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let Some(old) = exe.ancestors().find(|p| p.extension().is_some_and(|x| x == "app")) else { return false };
    let Some(new) = new_file_name(old) else { return false };
    if new.exists() || std::fs::rename(old, &new).is_err() {
        return false;
    }
    // "-n": this process still counts as the running app until it ends
    let mut open = std::process::Command::new("/usr/bin/open");
    // `open` starts it with a fresh environment, and another data folder must stay the one in use
    for name in ["MULTIPROAPP_HOME", "MULTIPLACE_HOME"] {
        if let Ok(v) = std::env::var(name) {
            open.arg("--env").arg(format!("{name}={v}"));
        }
    }
    let opened = open.arg("-n").arg(&new).status().is_ok_and(|s| s.success());
    if !opened {
        let _ = std::fs::rename(&new, old);
    }
    opened
}

#[cfg(target_os = "macos")]
fn new_file_name(app: &std::path::Path) -> Option<PathBuf> {
    let name = app.file_name()?.to_str()?;
    matches!(name, "MultiPlace.app" | "MultiPlace Menu Bar.app").then(|| app.with_file_name(name.replace("MultiPlace", "MultiProapp")))
}

#[cfg(all(test, target_os = "macos"))]
#[test]
fn only_the_earlier_file_names_change() {
    use std::path::Path;
    let n = |p: &str| new_file_name(Path::new(p)).map(|p| p.to_string_lossy().into_owned());
    assert_eq!(n("/Applications/MultiPlace.app").as_deref(), Some("/Applications/MultiProapp.app"));
    assert_eq!(n("/x/MultiPlace Menu Bar.app").as_deref(), Some("/x/MultiProapp Menu Bar.app"));
    assert_eq!(n("/Applications/MultiProapp.app"), None);
    assert_eq!(n("/Applications/My MultiPlace.app"), None);
}

fn main() {
    multiproapp_core::paths::take_over();
    // an AI app starts this same program as its MCP server: no window then
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        return mcp::serve();
    }
    #[cfg(target_os = "macos")]
    if take_new_file_name() {
        return;
    }
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .manage(UpdateState::default())
        .setup(|app| {
            watch_for_updates(app.handle().clone());
            if !tray::is_menu_bar_app(app.handle()) {
                mcp::window_is_here();
            }
            // A desktop without a tray (some Linux ones) still gets its window.
            if cfg!(not(target_os = "macos")) || tray::is_menu_bar_app(app.handle()) {
                if let Err(e) = tray::setup(app.handle()) {
                    eprintln!("no tray icon: {e}");
                }
            }
            #[cfg(target_os = "macos")]
            if tray::is_menu_bar_app(app.handle()) {
                app.set_activation_policy(tauri::ActivationPolicy::Accessory);
                // Show where it is. The icon has no position until the menu bar has laid it out.
                let h = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(700));
                    let a = h.clone();
                    let _ = h.run_on_main_thread(move || tray::show_panel(&a));
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_profiles,
            create_profile,
            launch_profile,
            stop_profile,
            profiles_root,
            detect_apps,
            app_exists,
            app_check,
            in_start_menu,
            add_to_start_menu,
            clone_profile,
            create_profiles,
            clone_profiles,
            app_icon,
            rename_profile,
            delete_profile,
            profile_size,
            reveal_profile,
            reveal_root,
            claude_accounts,
            transfer_sessions,
            app_chats,
            copy_chats,
            export_sessions,
            import_sessions,
            trash_list,
            trash_count,
            trash_restore,
            trash_delete,
            trash_empty,
            list_app_data,
            app_data_size,
            export_profile,
            backup_app,
            archive_info,
            restore_archive,
            pending_update,
            check_update,
            install_update,
            app_version,
            shared_prefs,
            set_shared_prefs,
            tray::panel_beak,
            tray::hold_panel,
            tray::open_main,
            tray::quit_app,
            mcp::ai_activity,
            mcp::mcp_command,
        ]);
    builder
        .build(tauri::generate_context!())
        .expect("failed to start the MultiProapp window")
        .run(|_app, _event| {
            // the menu bar app opened again, from Spotlight say: show its panel
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                if tray::is_menu_bar_app(_app) {
                    tray::show_panel(_app);
                }
            }
        });
}

#[cfg(test)]
mod ui_tests {
    /// Every file of the window's front end. Read at test time, not with `include_str!`, so the
    /// tests hold both for the single `index.html` and after it is split into `index.html`,
    /// `app.css`, `app.js` and `i18n.js` (a file that does not exist yet is simply skipped).
    fn ui_files() -> Vec<(String, String)> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
        let out: Vec<(String, String)> = ["index.html", "app.css", "app.js", "i18n.js"]
            .iter()
            .filter_map(|n| std::fs::read_to_string(dir.join(n)).ok().map(|t| (format!("ui/{n}"), t)))
            .collect();
        assert!(out.iter().any(|(n, _)| n == "ui/index.html"), "ui/index.html is missing");
        out
    }

    /// The packaged window drops inline style attributes: its CSP carries a nonce, and a nonce
    /// makes the browser ignore 'unsafe-inline'. They render in a plain browser and vanish in the
    /// app, which is how sheets shipped at the wrong width and Delete buttons shipped grey.
    /// Styling goes in the stylesheet; positions computed at runtime go through `el.style`.
    /// Scripts are scanned too: markup built in a template string and assigned to innerHTML is
    /// subject to the same rule.
    #[test]
    fn the_ui_has_no_inline_style_attributes() {
        let mut hits: Vec<String> = Vec::new();
        for (name, text) in ui_files() {
            for (i, l) in text.lines().enumerate() {
                if l.contains("style=\"") || l.contains("style='") {
                    hits.push(format!("{name}:{}", i + 1));
                }
            }
        }
        assert!(hits.is_empty(), "inline style attribute(s) at {hits:?}");
    }

    /// Every command the front end invokes must be registered, or the click does nothing and the
    /// only symptom is a rejected promise. Plugin commands (`plugin:dialog|open`) are not ours.
    #[test]
    fn every_invoked_command_is_registered() {
        let src = include_str!("main.rs");
        let start = src.find("generate_handler![").expect("handler list") + "generate_handler![".len();
        let end = start + src[start..].find(']').unwrap();
        let registered: Vec<&str> = src[start..end].split(',').map(|s| s.trim().rsplit("::").next().unwrap_or("")).filter(|s| !s.is_empty()).collect();

        let mut missing: Vec<String> = Vec::new();
        for (file, text) in ui_files() {
            let mut rest = text.as_str();
            while let Some(i) = rest.find("invoke(") {
                rest = &rest[i + "invoke(".len()..];
                let t = rest.trim_start();
                let Some(q) = t.chars().next().filter(|c| matches!(c, '"' | '\'' | '`')) else { continue };
                let body = &t[1..];
                let Some(e) = body.find(q) else { continue };
                let cmd = &body[..e];
                if !cmd.contains(':') && !cmd.contains('$') && !registered.contains(&cmd) {
                    missing.push(format!("{file}: {cmd}"));
                }
            }
        }
        assert!(missing.is_empty(), "invoked but not registered: {missing:?}");
    }

    /// Tauri runs a plain `#[tauri::command]` on the window's main thread. Every command here
    /// touches the disk or spawns a process — measuring Claude's profile walks 15 GB — so a
    /// plain one freezes the whole window until it returns. That was the "Settings opens slowly"
    /// report: the click waited behind a size measurement. `(async)` moves it to a worker.
    #[test]
    fn no_command_runs_on_the_main_thread() {
        let src = include_str!("main.rs");
        let plain = concat!("#[tauri::", "command]");
        let hits: Vec<usize> = src
            .lines()
            .enumerate()
            .filter(|(_, l)| l.trim() == plain)
            .map(|(i, _)| i + 1)
            .collect();
        assert!(hits.is_empty(), "main-thread command(s) at src/main.rs line(s) {hits:?}");
    }
}
