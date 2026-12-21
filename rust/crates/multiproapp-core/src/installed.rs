//! Which apps on Windows and Linux can be opened as a clone, under the names the system shows.
//!
//! Windows: the Start menu's shortcuts, then folders of the form `<Name>\<Name>.exe`. Linux: the
//! `.desktop` files, then AppImages in `~/Applications`. An entry counts when Chromium's own files lie
//! beside its program, or when it is one of the few other apps known to work: without that check every
//! program on the computer (WinRAR, a guest agent) would be offered.
//!
//! Compiled on every system, so that a mistake here shows up on the Mac too.
#![cfg_attr(target_os = "macos", allow(dead_code))]
use crate::adapter;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub type Found = (String, PathBuf);

/// Every such app once, by name. Read again after a few seconds: each icon asks for its app's path.
pub fn apps() -> Vec<Found> {
    static SEEN: Mutex<Option<(Instant, Vec<Found>)>> = Mutex::new(None);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, v)) = seen.as_ref() {
        if at.elapsed() < Duration::from_secs(5) {
            return v.clone();
        }
    }
    let v = scan();
    *seen = Some((Instant::now(), v.clone()));
    v
}

/// The program of the app with this name or profile key.
pub fn find(name: &str) -> Option<PathBuf> {
    let key = |s: &str| s.to_lowercase().replace(' ', "-");
    let all = apps();
    all.iter()
        .find(|(n, _)| n == name)
        .or_else(|| all.iter().find(|(n, _)| key(n) == key(name)))
        .map(|(_, p)| p.clone())
}

fn scan() -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    if cfg!(target_os = "windows") {
        for (name, exe) in windows_candidates() {
            add(&mut out, name, exe);
        }
    } else if cfg!(target_os = "linux") {
        for (name, exe) in linux_candidates() {
            add(&mut out, name, exe);
        }
    }
    out
}

/// One app, one entry: the first name a program is seen under stays.
/// An app known by its program goes by its present name, whatever an old shortcut still says.
fn add(out: &mut Vec<Found>, name: String, exe: PathBuf) {
    let name = adapter::name_of_known(&exe).map_or(name, String::from);
    let same = |a: &Path, b: &Path| real(a) == real(b);
    if name.is_empty()
        || name.contains(['/', '\\'])
        || out.iter().any(|(n, p)| n.eq_ignore_ascii_case(&name) || same(p, &exe))
        || crate::appdata::no_account(&name)
        || !works_as_a_clone(&exe)
    {
        return;
    }
    out.push((name, exe));
}

fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

fn works_as_a_clone(exe: &Path) -> bool {
    if !exe.is_file() {
        return false;
    }
    match adapter::kind_of(exe) {
        None => false,
        Some(adapter::Kind::Chromium) => adapter::known_by_name(exe) || chromium_beside(exe),
        Some(_) => true,
    }
}

/// Chromium's data files beside the program, in a version folder under it (Chrome, Squirrel's `app-1.2`)
/// or, for a start script in `bin`, one folder up.
fn chromium_beside(exe: &Path) -> bool {
    // not `icudtl.dat`: Flutter apps (LocalSend) and Windows' own folder carry one too
    let here = |d: &Path| {
        ["chrome_100_percent.pak", "msedge_100_percent.pak", "v8_context_snapshot.bin", "resources/app.asar"].iter().any(|f| d.join(f).is_file())
    };
    // Chrome's and Edge's own helpers: a web page's shortcut, not an app
    if exe.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.to_lowercase().ends_with("_proxy")) {
        return false;
    }
    let target = real(exe);
    let Some(dir) = target.parent() else { return false };
    // a folder all programs share says nothing about one of them
    if matches!(dir.to_str(), Some("/usr/bin" | "/usr/local/bin" | "/bin")) {
        return false;
    }
    here(dir)
        || std::fs::read_dir(dir).into_iter().flatten().flatten().any(|e| here(&e.path()))
        || (dir.file_name().is_some_and(|n| n == "bin") && dir.parent().is_some_and(here))
}

// ---- Windows

fn windows_candidates() -> Vec<Found> {
    let var = |k: &str| std::env::var(k).ok().map(PathBuf::from);
    let mut out: Vec<Found> = Vec::new();
    // These keep the names and places they always had here.
    for (label, rel) in [
        ("Microsoft Edge", r"Microsoft\Edge\Application\msedge.exe"),
        ("Google Chrome", r"Google\Chrome\Application\chrome.exe"),
        ("Brave", r"BraveSoftware\Brave-Browser\Application\brave.exe"),
        ("Firefox", r"Mozilla Firefox\firefox.exe"),
    ] {
        for k in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            out.extend(var(k).map(|b| (label.to_string(), b.join(rel))));
        }
    }
    out.extend(var("APPDATA").map(|b| ("Telegram Desktop".to_string(), b.join(r"Telegram Desktop\Telegram.exe"))));

    let mut links = Vec::new();
    for k in ["APPDATA", "ProgramData"] {
        if let Some(b) = var(k) {
            shortcuts(&b.join(r"Microsoft\Windows\Start Menu\Programs"), 3, &mut links);
        }
    }
    links.sort_by_key(|l| l.as_os_str().len()); // the shortest name is the app's own
    for l in links {
        let name = l.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
        if let Some(exe) = std::fs::read(&l).ok().and_then(|b| lnk_target(&b)) {
            let lower = exe.to_ascii_lowercase();
            let of_windows = std::env::var("SystemRoot").is_ok_and(|w| lower.starts_with(&w.to_ascii_lowercase()));
            if lower.ends_with(".exe") && !of_windows && !name.to_lowercase().contains("uninstall") {
                out.push((name, PathBuf::from(exe)));
            }
        }
    }
    for k in ["LOCALAPPDATA", "ProgramFiles", "ProgramFiles(x86)"] {
        let Some(base) = var(k) else { continue };
        for root in [base.join("Programs"), base] {
            for dir in std::fs::read_dir(&root).into_iter().flatten().flatten().map(|e| e.path()) {
                if let Some(nm) = dir.file_name().and_then(|s| s.to_str()) {
                    out.push((nm.to_string(), dir.join(format!("{nm}.exe"))));
                }
            }
        }
    }
    out
}

fn shortcuts(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    for p in std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()) {
        if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
            out.push(p);
        } else if depth > 0 && p.is_dir() {
            shortcuts(&p, depth - 1, out);
        }
    }
}

/// The program a shell link starts ([MS-SHLLINK]: header, then the id list, then LinkInfo).
fn lnk_target(b: &[u8]) -> Option<String> {
    let u16_at = |p: usize| Some(u16::from_le_bytes(b.get(p..p + 2)?.try_into().ok()?) as usize);
    let u32_at = |p: usize| Some(u32::from_le_bytes(b.get(p..p + 4)?.try_into().ok()?) as usize);
    if u32_at(0)? != 0x4c {
        return None;
    }
    let flags = u32_at(0x14)?;
    let mut at = 0x4c;
    if flags & 1 != 0 {
        at += 2 + u16_at(at)?;
    }
    if flags & 2 == 0 || u32_at(at + 8)? & 1 == 0 {
        return None; // no path on this computer
    }
    if u32_at(at + 4)? >= 0x24 {
        let from = at + u32_at(at + 28)?;
        let wide: Vec<u16> = b.get(from..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
        if !wide.is_empty() {
            return String::from_utf16(&wide).ok();
        }
    }
    let path: Vec<u8> = b.get(at + u32_at(at + 16)?..)?.iter().copied().take_while(|c| *c != 0).collect();
    Some(String::from_utf8_lossy(&path).into_owned()).filter(|s| !s.is_empty())
}

// ---- Linux

fn linux_candidates() -> Vec<Found> {
    let mut out: Vec<Found> = Vec::new();
    // These keep the names they always had here: clones are filed under them.
    for p in ["google-chrome", "chromium", "chromium-browser", "firefox", "telegram-desktop"] {
        out.push((p.to_string(), Path::new("/usr/bin").join(p)));
    }
    let home = directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf());
    let mut dirs: Vec<PathBuf> = home.iter().map(|h| h.join(".local/share/applications")).collect();
    dirs.extend(["/usr/local/share/applications", "/usr/share/applications"].map(PathBuf::from));
    for d in dirs {
        let mut files: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).collect();
        files.sort();
        for f in files {
            let ours = f.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("multiproapp") || n.starts_with("multiplace"));
            if !ours && f.extension().is_some_and(|e| e == "desktop") {
                if let Some((name, exe)) = std::fs::read_to_string(&f).ok().and_then(|t| desktop_entry(&t)) {
                    out.extend(on_path(&exe).map(|p| (name, p)));
                }
            }
        }
    }
    // an AppImage is one file without a menu entry; only the apps known by name can be told
    for d in home.iter().flat_map(|h| [h.join("Applications"), h.join("AppImages")]) {
        for p in std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()) {
            if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("appimage")) {
                out.extend(adapter::name_of_known(&p).map(|n| (n.to_string(), p.clone())));
            }
        }
    }
    out
}

fn on_path(exe: &str) -> Option<PathBuf> {
    if exe.contains('/') {
        return Some(PathBuf::from(exe));
    }
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(exe)).find(|p| p.is_file())
}

/// Name and program of a `.desktop` file that the menu shows.
fn desktop_entry(text: &str) -> Option<(String, String)> {
    let (mut name, mut exec, mut main) = (None, None, false);
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') {
            main = l == "[Desktop Entry]";
            continue;
        }
        let Some((k, v)) = l.split_once('=').filter(|_| main) else { continue };
        match (k.trim_end(), v.trim_start()) {
            ("NoDisplay" | "Hidden" | "Terminal", "true") => return None,
            ("Name", v) => name = Some(v.to_string()),
            ("Exec", v) => exec = Some(v.to_string()),
            _ => {}
        }
    }
    Some((name?, program(&exec?)?))
}

/// The program in an `Exec=` line: past `env` and its variables, with or without quotes.
fn program(exec: &str) -> Option<String> {
    let mut rest = exec.trim();
    loop {
        let (word, after) = match rest.strip_prefix('"') {
            Some(q) => q.split_once('"')?,
            None => rest.split_once(' ').unwrap_or((rest, "")),
        };
        if word.is_empty() {
            return None;
        }
        let skip = matches!(word, "env" | "/usr/bin/env") || (word.contains('=') && !word.starts_with('/'));
        if !skip {
            return Some(word.to_string());
        }
        rest = after.trim_start();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lnk(path: &str, wide: bool, ids: &[u8]) -> Vec<u8> {
        let mut b = vec![0u8; 0x4c];
        b[0] = 0x4c;
        b[0x14] = 2 | u8::from(!ids.is_empty());
        if !ids.is_empty() {
            b.extend((ids.len() as u16).to_le_bytes());
            b.extend(ids);
        }
        let head: u32 = if wide { 0x24 } else { 0x1c };
        let text: Vec<u8> = if wide { path.encode_utf16().flat_map(u16::to_le_bytes).chain([0, 0]).collect() } else { path.bytes().chain([0]).collect() };
        let mut info = vec![head + text.len() as u32, head, 1, 0, if wide { 0 } else { head }, 0, 0];
        if wide {
            info.extend([head, 0]);
        }
        b.extend(info.into_iter().flat_map(u32::to_le_bytes));
        b.extend(text);
        b
    }

    #[test]
    fn a_shortcut_tells_its_program() {
        let p = r"C:\Users\a\AppData\Local\Programs\cursor\Cursor.exe";
        assert_eq!(lnk_target(&lnk(p, false, &[])).as_deref(), Some(p));
        let o = r"C:\Users\Исмоил\Programs\Kiro\Kiro.exe";
        assert_eq!(lnk_target(&lnk(o, true, &[9; 30])).as_deref(), Some(o));
        for cut in 0..0x60 {
            lnk_target(&lnk(o, true, &[9; 30])[..cut]); // a damaged one is skipped, not a crash
        }
        assert_eq!(lnk_target(b"not a link"), None);
    }

    #[test]
    fn a_menu_entry_tells_its_program() {
        let d = |exec: &str, more: &str| desktop_entry(&format!("[Desktop Entry]\nName=Kiro\nName[ru]=x\nExec={exec}\n{more}\n[Desktop Action n]\nName=New\nExec=/bin/no"));
        assert_eq!(d("/usr/share/kiro/kiro %F", ""), Some(("Kiro".into(), "/usr/share/kiro/kiro".into())));
        assert_eq!(d("\"/opt/My App/app\" --x %U", "").unwrap().1, "/opt/My App/app");
        assert_eq!(d("env A=/b/c GTK=1 goose %U", "").unwrap().1, "goose");
        assert_eq!(d("x", "NoDisplay=true"), None);
    }

    #[test]
    fn only_apps_with_chromium_beside_them_are_offered() {
        let t = std::env::temp_dir().join(format!("mp-inst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&t);
        let file = |p: &str| {
            std::fs::create_dir_all(t.join(p).parent().unwrap()).unwrap();
            std::fs::write(t.join(p), "x").unwrap();
            t.join(p)
        };
        assert!(!chromium_beside(&file("WinRAR/WinRAR.exe")));
        file("LocalSend/data/icudtl.dat");
        assert!(!chromium_beside(&file("LocalSend/localsend_app.exe")), "a Flutter app");
        let mut out = Vec::new();
        add(&mut out, "Cursor".into(), file("cursor/Cursor.exe"));
        add(&mut out, "Grok Build".into(), t.join("cursor/Cursor.exe"));
        if cfg!(not(target_os = "macos")) {
            assert_eq!(out, vec![("Grok Build".to_string(), t.join("cursor/Cursor.exe"))]);
        }
        let code = file("code/Code.exe");
        file("code/chrome_100_percent.pak");
        assert!(chromium_beside(&code));
        assert!(!chromium_beside(&file("code/chrome_proxy.exe")));
        let squirrel = file("Desk/Desk.exe");
        file("Desk/app-1.2/resources/app.asar");
        assert!(chromium_beside(&squirrel));
        let script = file("k/bin/k");
        file("k/v8_context_snapshot.bin");
        assert!(chromium_beside(&script));
        std::fs::remove_dir_all(&t).unwrap();
    }
}
