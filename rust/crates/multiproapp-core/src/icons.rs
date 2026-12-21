//! App icons for the UI grid, as `data:` URIs.
//!
//! Every failure is `None`: a missing icon is a grey placeholder in the window, never an error
//! dialog and never a panic. Results are cached on disk under `<root>/IconCache`, keyed by the app's
//! path and modification time, so the second call is a file read and an app update refreshes itself.
use crate::{launch, paths};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Size handed to the UI. Sources of up to 256 px are scaled to this where a tool exists to do it.
const SIZE: u32 = 128;

/// `data:image/png;base64,...` (or `image/svg+xml` on Linux) for an app name, profile folder key
/// or path. `None` when the app is unknown or no icon could be produced.
pub fn app_icon(app: &str) -> Option<String> {
    let path = launch::resolve_app(app).ok()?;
    let cache = paths::root().ok()?.join("IconCache");
    let key = cache_key(&path)?;

    // cached?
    for (ext, mime) in [("png", "image/png"), ("svg", "image/svg+xml")] {
        let f = cache.join(format!("{key}.{ext}"));
        if let Ok(bytes) = std::fs::read(&f) {
            if !bytes.is_empty() {
                return Some(data_uri(mime, &bytes));
            }
        }
    }

    std::fs::create_dir_all(&cache).ok()?;
    let (ext, mime) = render(&path, &cache, &key)?;
    let f = cache.join(format!("{key}.{ext}"));
    let bytes = std::fs::read(&f).ok()?;
    if bytes.is_empty() {
        let _ = std::fs::remove_file(&f);
        return None;
    }
    Some(data_uri(mime, &bytes))
}

fn data_uri(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", base64(bytes))
}

/// FNV-1a over path + mtime (+ a format version). Not `DefaultHasher`: its output is allowed to
/// change between Rust releases, which would silently orphan the whole cache.
fn cache_key(app: &Path) -> Option<String> {
    // on macOS a bundle's own mtime changes rarely; Info.plist is what an update rewrites
    let probe = if cfg!(target_os = "macos") { app.join("Contents/Info.plist") } else { app.to_path_buf() };
    let meta = std::fs::metadata(&probe).or_else(|_| std::fs::metadata(app)).ok()?;
    let mtime = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut h: u64 = 0xcbf29ce484222325;
    for b in format!("v1|{}|{mtime}", app.display()).bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    Some(format!("{h:016x}"))
}

/// Produce `<cache>/<key>.<ext>`; returns (ext, mime).
fn render(app: &Path, cache: &Path, key: &str) -> Option<(&'static str, &'static str)> {
    #[cfg(target_os = "macos")]
    {
        let out = cache.join(format!("{key}.png"));
        return mac_icon(app, &out).then_some(("png", "image/png"));
    }
    #[cfg(target_os = "windows")]
    {
        let out = cache.join(format!("{key}.png"));
        return windows_icon(app, &out).then_some(("png", "image/png"));
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        return linux_icon(app, cache, key);
    }
    #[allow(unreachable_code)]
    {
        let _ = (app, cache, key);
        None
    }
}

/// Run a helper with no stdin, bounded by a timeout so a stuck tool cannot hang the UI thread
/// pool. Returns true on a zero exit.
#[cfg_attr(not(any(target_os = "macos", target_os = "windows")), allow(dead_code))]
fn run_bounded(cmd: &mut Command, secs: u64) -> bool {
    let Ok(mut child) = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else {
        return false;
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return st.success(),
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(10))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/* ------------------------------------------------------------------ macOS */

/// The icon file name a bundle declares, if any. Parsed with `plutil` because Info.plist is XML or
/// binary and no plist crate is vendored.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn icon_file_name(plist_json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(plist_json).ok()?;
    let name = v.get("CFBundleIconFile").and_then(|x| x.as_str()).filter(|s| !s.is_empty())?;
    // the extension is optional in the plist
    Some(if name.to_lowercase().ends_with(".icns") { name.to_string() } else { format!("{name}.icns") })
}

#[cfg(target_os = "macos")]
fn mac_icon(app: &Path, out: &Path) -> bool {
    if !app.is_dir() {
        return false;
    }
    let tmp = out.with_extension("tmp.png");
    let _ = std::fs::remove_file(&tmp);
    let ok = mac_icon_from_icns(app, &tmp) || mac_icon_from_workspace(app, &tmp);
    let done = ok && std::fs::metadata(&tmp).map(|m| m.len() > 0).unwrap_or(false) && std::fs::rename(&tmp, out).is_ok();
    if !done {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Fast path: the .icns the bundle names, converted by `sips`.
#[cfg(target_os = "macos")]
fn mac_icon_from_icns(app: &Path, tmp: &Path) -> bool {
    let plist = app.join("Contents/Info.plist");
    let Ok(o) = Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-"])
        .arg(&plist)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
    else {
        return false;
    };
    let Some(name) = icon_file_name(&String::from_utf8_lossy(&o.stdout)) else { return false };
    let icns = app.join("Contents/Resources").join(&name);
    if !icns.is_file() {
        return false;
    }
    sips_to_png(&icns, tmp)
}

#[cfg(target_os = "macos")]
fn sips_to_png(src: &Path, dst: &Path) -> bool {
    let s = SIZE.to_string();
    run_bounded(
        Command::new("/usr/bin/sips").args(["-s", "format", "png", "-z", &s, &s]).arg(src).arg("--out").arg(dst),
        15,
    )
}

/// Fallback for apps whose icon lives only in Assets.car (CFBundleIconName, no .icns): ask
/// NSWorkspace, which is what Finder does. Works without a window server session.
#[cfg(target_os = "macos")]
fn mac_icon_from_workspace(app: &Path, tmp: &Path) -> bool {
    // paths go in as argv, never into the script text
    const JXA: &str = r#"
function run(argv) {
  ObjC.import('AppKit');
  var img = $.NSWorkspace.sharedWorkspace.iconForFile(argv[0]);
  var best = null, bestW = 0, reps = img.representations;
  for (var i = 0; i < reps.count; i++) {
    var r = reps.objectAtIndex(i);
    if (r.pixelsWide > bestW) { best = r; bestW = r.pixelsWide; }
  }
  if (!best) return 'none';
  var png = $.NSBitmapImageRep.alloc.initWithData(img.TIFFRepresentation).representationUsingTypeProperties($.NSBitmapImageFileTypePNG, $());
  png.writeToFileAtomically(argv[1], true);
  return 'ok';
}"#;
    // the full-size PNG goes to a sibling file; sips then scales it down
    let big = tmp.with_extension("big.png");
    let _ = std::fs::remove_file(&big);
    let made = run_bounded(
        Command::new("/usr/bin/osascript").args(["-l", "JavaScript", "-e", JXA]).arg(app).arg(&big),
        20,
    );
    let ok = made && sips_to_png(&big, tmp);
    let _ = std::fs::remove_file(&big);
    ok
}

/* ---------------------------------------------------------------- Windows */

/// PowerShell script text. Constant: the exe path and output path travel in environment
/// variables, so nothing user-controlled is ever interpolated into code.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
const PS_ICON: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class MaIcon {
  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  public static extern uint PrivateExtractIcons(string f, int i, int cx, int cy, IntPtr[] h, uint[] id, uint n, uint fl);
  [DllImport("user32.dll")]
  public static extern bool DestroyIcon(IntPtr h);
}
'@
$src = $env:MULTIPROAPP_ICON_SRC
$out = $env:MULTIPROAPP_ICON_OUT
$bmp = $null
try {
  $h = New-Object IntPtr[] 1
  $id = New-Object uint32[] 1
  $n = [MaIcon]::PrivateExtractIcons($src, 0, 256, 256, $h, $id, 1, 0)
  if ($n -ge 1 -and $h[0] -ne [IntPtr]::Zero) {
    $bmp = ([System.Drawing.Icon]::FromHandle($h[0])).ToBitmap()
  }
} catch { }
if (-not $bmp) {
  $bmp = ([System.Drawing.Icon]::ExtractAssociatedIcon($src)).ToBitmap()
}
$o = New-Object System.Drawing.Bitmap 128, 128
$g = [System.Drawing.Graphics]::FromImage($o)
$g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
$g.DrawImage($bmp, 0, 0, 128, 128)
$g.Dispose()
$o.Save($out, [System.Drawing.Imaging.ImageFormat]::Png)
"#;

/// PowerShell's `-EncodedCommand` takes base64 of UTF-16LE: no quoting rules to get wrong.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn encode_ps(script: &str) -> String {
    let mut bytes = Vec::with_capacity(script.len() * 2);
    for u in script.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    base64(&bytes)
}

#[cfg(target_os = "windows")]
fn windows_icon(app: &Path, out: &Path) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if !app.is_file() {
        return false;
    }
    let tmp = out.with_extension("tmp.png");
    let _ = std::fs::remove_file(&tmp);
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-EncodedCommand", &encode_ps(PS_ICON)])
        .env("MULTIPROAPP_ICON_SRC", app)
        .env("MULTIPROAPP_ICON_OUT", &tmp)
        .creation_flags(CREATE_NO_WINDOW);
    let ok = run_bounded(&mut cmd, 30)
        && std::fs::metadata(&tmp).map(|m| m.len() > 0).unwrap_or(false)
        && std::fs::rename(&tmp, out).is_ok();
    if !ok {
        let _ = std::fs::remove_file(&tmp);
    }
    ok
}

/* ------------------------------------------------------------------ Linux */

/// `Icon=` of the .desktop entry that belongs to this executable. Matches on the `Exec=` program's
/// file name, then on the entry's own file stem.
#[cfg_attr(any(target_os = "macos", target_os = "windows"), allow(dead_code))]
fn desktop_icon_name(desktop_dirs: &[PathBuf], exe: &Path) -> Option<String> {
    let want = exe.file_name()?.to_str()?.to_lowercase();
    let mut by_stem: Option<String> = None;
    for dir in desktop_dirs {
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        for f in rd.flatten().map(|e| e.path()) {
            if f.extension().and_then(|s| s.to_str()) != Some("desktop") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&f) else { continue };
            let (mut icon, mut exec) = (None, None);
            let mut in_entry = false;
            for line in text.lines() {
                let line = line.trim();
                if line.starts_with('[') {
                    in_entry = line == "[Desktop Entry]";
                } else if in_entry {
                    if let Some(v) = line.strip_prefix("Icon=") {
                        icon.get_or_insert(v.trim().to_string());
                    } else if let Some(v) = line.strip_prefix("Exec=") {
                        exec.get_or_insert(v.trim().to_string());
                    }
                }
            }
            let Some(icon) = icon.filter(|i| !i.is_empty()) else { continue };
            let prog = exec
                .as_deref()
                .and_then(|e| e.split_whitespace().next())
                .and_then(|p| Path::new(p.trim_matches('"')).file_name().map(|n| n.to_string_lossy().to_lowercase()));
            if prog.as_deref() == Some(want.as_str()) {
                return Some(icon);
            }
            if by_stem.is_none() && f.file_stem().and_then(|s| s.to_str()).map(|s| s.to_lowercase()) == Some(want.clone()) {
                by_stem = Some(icon);
            }
        }
    }
    by_stem
}

/// Resolve an `Icon=` value to a file: absolute path as is, otherwise hicolor sizes (png first,
/// near 128 first), other themes, pixmaps, then scalable svg.
#[cfg_attr(any(target_os = "macos", target_os = "windows"), allow(dead_code))]
fn find_icon_file(icon_roots: &[PathBuf], pixmaps: &[PathBuf], name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    if name.contains('/') || name.contains("..") {
        return None;
    }
    let sizes = ["128x128", "256x256", "96x96", "64x64", "48x48", "512x512", "32x32"];
    let mut themes: Vec<PathBuf> = Vec::new();
    for r in icon_roots {
        themes.push(r.join("hicolor"));
    }
    for r in icon_roots {
        if let Ok(rd) = std::fs::read_dir(r) {
            let mut others: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir() && !p.ends_with("hicolor")).collect();
            others.sort();
            themes.extend(others);
        }
    }
    for t in &themes {
        for s in sizes {
            let f = t.join(s).join("apps").join(format!("{name}.png"));
            if f.is_file() {
                return Some(f);
            }
        }
    }
    for d in pixmaps {
        for ext in ["png", "xpm"] {
            let f = d.join(format!("{name}.{ext}"));
            if ext == "png" && f.is_file() {
                return Some(f);
            }
        }
    }
    for t in &themes {
        let f = t.join("scalable").join("apps").join(format!("{name}.svg"));
        if f.is_file() {
            return Some(f);
        }
    }
    for d in pixmaps {
        let f = d.join(format!("{name}.svg"));
        if f.is_file() {
            return Some(f);
        }
    }
    None
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn linux_icon(app: &Path, cache: &Path, key: &str) -> Option<(&'static str, &'static str)> {
    let home = std::env::var("HOME").ok().map(PathBuf::from);
    let mut desktop_dirs = vec![PathBuf::from("/usr/share/applications"), PathBuf::from("/usr/local/share/applications")];
    let mut icon_roots = vec![PathBuf::from("/usr/share/icons")];
    if let Some(h) = &home {
        desktop_dirs.push(h.join(".local/share/applications"));
        icon_roots.push(h.join(".local/share/icons"));
    }
    let pixmaps = vec![PathBuf::from("/usr/share/pixmaps")];
    // follow a symlinked launcher (/usr/bin/chromium -> /usr/lib/chromium/chromium.sh) as well
    let name = desktop_icon_name(&desktop_dirs, app)
        .or_else(|| app.canonicalize().ok().and_then(|c| desktop_icon_name(&desktop_dirs, &c)))?;
    let file = find_icon_file(&icon_roots, &pixmaps, &name)?;
    let svg = file.extension().and_then(|s| s.to_str()) == Some("svg");
    let ext = if svg { "svg" } else { "png" };
    let dst = cache.join(format!("{key}.{ext}"));
    std::fs::copy(&file, &dst).ok()?;
    Some(if svg { ("svg", "image/svg+xml") } else { ("png", "image/png") })
}

/* ----------------------------------------------------------------- base64 */

/// Standard base64 with padding. Hand-written because no base64 crate is a dependency of this
/// crate and an icon is the only place it is needed.
pub(crate) fn base64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_rfc_vectors() {
        for (i, o) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(i.as_bytes()), o);
        }
        // every byte value survives the 3-byte grouping
        assert_eq!(base64(&[0xff, 0xfe, 0xfd, 0x00]), "//79AA==");
    }

    #[test]
    fn the_icon_file_name_gets_its_extension() {
        assert_eq!(icon_file_name(r#"{"CFBundleIconFile":"AppIcon"}"#).as_deref(), Some("AppIcon.icns"));
        assert_eq!(icon_file_name(r#"{"CFBundleIconFile":"electron.icns"}"#).as_deref(), Some("electron.icns"));
        assert_eq!(icon_file_name(r#"{"CFBundleIconFile":""}"#), None);
        assert_eq!(icon_file_name(r#"{"CFBundleIconName":"AppIcon"}"#), None);
        assert_eq!(icon_file_name("not json"), None);
    }

    #[test]
    fn powershell_gets_the_script_as_utf16_base64_and_no_paths() {
        // "A" in UTF-16LE is 41 00
        assert_eq!(encode_ps("A"), base64(&[0x41, 0x00]));
        assert!(!PS_ICON.contains("Program Files"), "the script must not embed a path");
        assert!(PS_ICON.contains("$env:MULTIPROAPP_ICON_SRC"));
    }

    #[test]
    fn an_unknown_app_has_no_icon_and_does_not_panic() {
        assert_eq!(app_icon("Zqx Not An App 12345"), None);
        assert_eq!(app_icon(""), None);
    }

    #[test]
    fn the_cache_key_follows_path_and_mtime() {
        let dir = std::env::temp_dir().join(format!("ma-icon-key-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a"), dir.join("b"));
        std::fs::write(&a, "x").unwrap();
        std::fs::write(&b, "x").unwrap();
        let ka = cache_key(&a);
        assert!(ka.is_some());
        assert_eq!(ka, cache_key(&a), "stable for the same file");
        assert_ne!(ka, cache_key(&b), "different path, different key");
        assert_eq!(cache_key(&dir.join("missing")), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_desktop_entry_is_found_by_exec_and_its_icon_by_size() {
        let dir = std::env::temp_dir().join(format!("ma-icon-lin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let apps = dir.join("applications");
        let icons = dir.join("icons");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::create_dir_all(icons.join("hicolor/48x48/apps")).unwrap();
        std::fs::create_dir_all(icons.join("hicolor/128x128/apps")).unwrap();
        std::fs::create_dir_all(icons.join("hicolor/scalable/apps")).unwrap();
        std::fs::write(
            apps.join("org.example.Foo.desktop"),
            "[Desktop Entry]\nName=Foo\nExec=/usr/bin/foo --new-window %U\nIcon=foo-icon\n[Desktop Action x]\nIcon=wrong\n",
        )
        .unwrap();
        std::fs::write(icons.join("hicolor/48x48/apps/foo-icon.png"), "p48").unwrap();
        std::fs::write(icons.join("hicolor/128x128/apps/foo-icon.png"), "p128").unwrap();
        std::fs::write(icons.join("hicolor/scalable/apps/foo-icon.svg"), "<svg/>").unwrap();

        let name = desktop_icon_name(std::slice::from_ref(&apps), Path::new("/opt/x/foo")).unwrap();
        assert_eq!(name, "foo-icon");
        assert_eq!(desktop_icon_name(std::slice::from_ref(&apps), Path::new("/usr/bin/nothing")), None);
        let f = find_icon_file(std::slice::from_ref(&icons), &[], &name).unwrap();
        assert!(f.ends_with("128x128/apps/foo-icon.png"), "png near 128 wins over svg: {f:?}");
        std::fs::remove_file(icons.join("hicolor/128x128/apps/foo-icon.png")).unwrap();
        std::fs::remove_file(icons.join("hicolor/48x48/apps/foo-icon.png")).unwrap();
        let f = find_icon_file(std::slice::from_ref(&icons), &[], &name).unwrap();
        assert!(f.extension().unwrap() == "svg");
        assert_eq!(find_icon_file(std::slice::from_ref(&icons), &[], "../etc/passwd"), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
