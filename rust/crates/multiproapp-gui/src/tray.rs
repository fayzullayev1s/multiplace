//! The menu bar (tray) icon and its panel.
//!
//! The panel is the same UI as the window — the same files, told by `window.__TRAY` to lay itself
//! out for a narrow column — so every feature is in both places and neither can fall behind.
//! It is created on the first click: until then it costs nothing.
//!
//! On a Mac the menu bar is an app of its own, "MultiProapp Menu Bar" (`tauri.menubar.conf.json`):
//! the same program under another name and id, with no window. So it is found in Applications and
//! Spotlight, and it stays when the window's app quits. Elsewhere the tray belongs to the window.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, Rect, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

const PANEL: &str = "panel";
const W: f64 = 384.0;
/// On a Mac the panel points at its icon: a beak of this height on top of it.
const BEAK: f64 = if cfg!(target_os = "macos") { 10.0 } else { 0.0 };
const H: f64 = 580.0 + BEAK;

/// A file dialog takes the focus from the panel; while one is open the panel must not hide.
static HOLD: AtomicBool = AtomicBool::new(false);
/// Clicking the icon while the panel is open first blurs (hides) it and then reports the click.
/// Without this the same click would open it again.
static HIDDEN_AT: Mutex<Option<Instant>> = Mutex::new(None);
/// Open, or opening. The window stays visible a moment longer while it fades out.
static OPEN: AtomicBool = AtomicBool::new(false);
/// Counts openings and closings, so a fade that was overtaken does not hide a reopened panel.
static TURN: AtomicU64 = AtomicU64::new(0);
const FADE_OUT: Duration = Duration::from_millis(160);
/// Where the beak stands, in points from the panel's left edge.
static BEAK_X: AtomicU64 = AtomicU64::new(0);

/// Keep the icon lit for as long as its panel is open, with the menu bar's own box.
/// macOS 27 ignores `highlight:` and lights an icon only while something of the system's hangs from
/// it. So an invisible popover does, for as long as the panel is open.
#[cfg(target_os = "macos")]
fn light(app: &AppHandle, on: bool) {
    use objc2::{class, msg_send, runtime::AnyObject};
    use objc2_foundation::{NSPoint, NSRect, NSSize};
    use std::sync::atomic::AtomicPtr;
    /// One popover, made once and kept for the life of the app; used on the main thread only.
    static POP: AtomicPtr<AnyObject> = AtomicPtr::new(std::ptr::null_mut());
    let Some(t) = app.tray_by_id("main") else { return };
    let _ = t.with_inner_tray_icon(move |t| {
        let Some(item) = t.ns_status_item() else { return };
        // SAFETY: tauri runs this closure on the main thread; the button belongs to the live item,
        // and the popover is never released.
        unsafe {
            let b: *mut AnyObject = msg_send![&**item, button];
            if b.is_null() {
                return;
            }
            let mut pop = POP.load(Ordering::Relaxed);
            if pop.is_null() {
                let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(20.0, 20.0));
                let view: *mut AnyObject = msg_send![class!(NSView), alloc];
                let view: *mut AnyObject = msg_send![view, initWithFrame: frame];
                let host: *mut AnyObject = msg_send![class!(NSViewController), new];
                let _: () = msg_send![host, setView: view];
                pop = msg_send![class!(NSPopover), new];
                let _: () = msg_send![pop, setContentViewController: host];
                let _: () = msg_send![pop, setAnimates: false];
                let _: () = msg_send![pop, setBehavior: 0isize]; // closes only when told to
                POP.store(pop, Ordering::Relaxed);
            }
            let shown: bool = msg_send![pop, isShown];
            if !on {
                let _: () = msg_send![pop, close];
            } else if !shown {
                let at: NSRect = msg_send![b, bounds];
                let _: () = msg_send![pop, showRelativeToRect: at, ofView: b, preferredEdge: 1usize];
                let host: *mut AnyObject = msg_send![pop, contentViewController];
                let view: *mut AnyObject = msg_send![host, view];
                let win: *mut AnyObject = msg_send![view, window];
                if !win.is_null() {
                    let _: () = msg_send![win, setAlphaValue: 0.0f64];
                    let _: () = msg_send![win, setHasShadow: false];
                    let _: () = msg_send![win, setIgnoresMouseEvents: true];
                }
            }
        }
    });
}

/// A moment after opening the page has drawn its beak where this icon is: the shadow is cast anew.
#[cfg(target_os = "macos")]
fn settle(w: &WebviewWindow, turn: u64) {
    let w = w.clone();
    std::thread::spawn(move || {
        for ms in [20, 100, 200] {
            std::thread::sleep(Duration::from_millis(ms));
            let (app, w) = (w.app_handle().clone(), w.clone());
            let _ = app.run_on_main_thread(move || {
                if TURN.load(Ordering::Relaxed) != turn {
                    return;
                }
                if let Ok(ns) = w.ns_window() {
                    // SAFETY: main thread, live NSWindow.
                    unsafe {
                        let _: () = objc2::msg_send![ns as *mut objc2::runtime::AnyObject, invalidateShadow];
                    }
                }
            });
        }
    });
}

/// The panel drops out of the icon and goes back into it: macOS fades and moves the window itself,
/// shadow included, which a page cannot do to its own window.
/// `open_at` is the top left corner in points when opening, `None` when closing. The window is
/// placed and shown here as well: tauri does both a moment later, after the fade has begun.
#[cfg(target_os = "macos")]
fn fade(w: &WebviewWindow, open_at: Option<(f64, f64)>) {
    use objc2::{class, msg_send, runtime::AnyObject};
    use objc2_foundation::{NSRect, NSString};
    const DROP: f64 = 10.0;
    let Ok(ns) = w.ns_window() else { return };
    let ns = ns as *mut AnyObject;
    // SAFETY: called on the main thread only, with the live NSWindow of `w`; plain AppKit setters.
    unsafe {
        let opening = open_at.is_some();
        let mut end: NSRect = msg_send![ns, frame];
        if let Some((x, y)) = open_at {
            // AppKit counts from the bottom of the first screen
            let all: *mut AnyObject = msg_send![class!(NSScreen), screens];
            let first: *mut AnyObject = msg_send![all, firstObject];
            let screen: NSRect = msg_send![first, frame];
            end.origin.x = x;
            end.origin.y = screen.size.height - y - end.size.height;
        }
        let mut up = end;
        up.origin.y += DROP;
        if opening {
            let _: () = msg_send![ns, setAlphaValue: 0.0f64];
            let _: () = msg_send![ns, setFrame: up, display: false];
            let _: () = msg_send![ns, makeKeyAndOrderFront: std::ptr::null_mut::<AnyObject>()];
        }
        let (alpha, to, secs, curve) =
            if opening { (1.0f64, end, 0.24f64, "easeOut") } else { (0.0, up, FADE_OUT.as_secs_f64(), "easeIn") };
        let ctx = class!(NSAnimationContext);
        let _: () = msg_send![ctx, beginGrouping];
        let now: *mut AnyObject = msg_send![ctx, currentContext];
        let _: () = msg_send![now, setDuration: secs];
        let name = NSString::from_str(curve);
        let f: *mut AnyObject = msg_send![class!(CAMediaTimingFunction), functionWithName: &*name];
        let _: () = msg_send![now, setTimingFunction: f];
        let a: *mut AnyObject = msg_send![ns, animator];
        let _: () = msg_send![a, setAlphaValue: alpha];
        let _: () = msg_send![a, setFrame: to, display: true];
        let _: () = msg_send![ctx, endGrouping];
    }
}

/// Is this the Mac's menu bar app, rather than the one with the window?
pub fn is_menu_bar_app(app: &AppHandle) -> bool {
    app.config().identifier.ends_with(".menubar")
}

/// Open the panel under the icon: at start, and when the app is opened again.
#[cfg(target_os = "macos")]
pub fn show_panel(app: &AppHandle) {
    if OPEN.load(Ordering::Relaxed) {
        return;
    }
    if let Some(Ok(Some(r))) = app.tray_by_id("main").map(|t| t.rect()) {
        toggle(app, r);
    }
}

/// The icon's own right-click menu, kept so its words can follow the chosen language.
struct IconMenu {
    open: MenuItem<tauri::Wry>,
    quit: MenuItem<tauri::Wry>,
}

/// "Open MultiProapp" and "Quit". The page has its own words in i18n.js; this menu is the system's.
fn menu_words(lang: Option<&str>) -> (&'static str, &'static str) {
    match lang {
        Some("uz") => ("MultiProapp’ni ochish", "Chiqish"),
        Some("ru") => ("Открыть MultiProapp", "Выйти"),
        Some("fr") => ("Ouvrir MultiProapp", "Quitter"),
        Some("de") => ("MultiProapp öffnen", "Beenden"),
        Some("zh") => ("打开 MultiProapp", "退出"),
        Some("ar") => ("فتح MultiProapp", "إنهاء"),
        Some("es") => ("Abrir MultiProapp", "Salir"),
        _ => ("Open MultiProapp", "Quit"),
    }
}

/// Reads the shared language and words the icon's menu in it. Called at start, whenever the page
/// reads or saves the settings, and when the pointer reaches the icon (the other Mac app may have
/// changed the language meanwhile).
pub fn relabel(app: &AppHandle) {
    let Some(m) = app.try_state::<IconMenu>() else { return };
    let prefs = crate::read_prefs();
    let (o, q) = menu_words(prefs.as_ref().and_then(|p| p["lang"].as_str()));
    let _ = m.open.set_text(o);
    let _ = m.quit.set_text(q);
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let (o, q) = menu_words(None);
    let open = MenuItem::with_id(app, "open", o, true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", q, true, None::<&str>)?;
    app.manage(IconMenu { open: open.clone(), quit: quit.clone() });
    let menu = Menu::with_items(app, &[&open, &quit])?;
    let b = TrayIconBuilder::with_id("main").tooltip("MultiProapp").menu(&menu).show_menu_on_left_click(false);
    // macOS tints a template image itself, black or white to suit the menu bar
    #[cfg(target_os = "macos")]
    let b = b.icon(tauri::include_image!("icons/tray.png")).icon_as_template(true);
    #[cfg(not(target_os = "macos"))]
    let b = b.icon(tauri::include_image!("icons/32x32.png"));
    b.on_menu_event(|app, e| match e.id.as_ref() {
        "open" => show_main(app),
        "quit" => app.exit(0),
        _ => {}
    })
    .on_tray_icon_event(|tray, e| {
        if matches!(e, TrayIconEvent::Enter { .. }) {
            relabel(tray.app_handle());
        }
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, rect, .. } = e {
            toggle(tray.app_handle(), rect);
        }
    })
    .build(app)?;
    relabel(app);
    Ok(())
}

fn panel(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    if let Some(w) = app.get_webview_window(PANEL) {
        return Ok(w);
    }
    let w = WebviewWindowBuilder::new(app, PANEL, WebviewUrl::App("index.html".into()))
        .initialization_script("window.__TRAY = true;")
        .title("MultiProapp")
        .inner_size(W, H)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .visible(false)
        .build()?;
    let me = w.clone();
    w.on_window_event(move |e| {
        if matches!(e, WindowEvent::Focused(false)) && !HOLD.load(Ordering::Relaxed) {
            hide(&me);
        }
    });
    Ok(w)
}

fn hide(w: &WebviewWindow) {
    if !OPEN.swap(false, Ordering::Relaxed) {
        return;
    }
    *HIDDEN_AT.lock().unwrap_or_else(|p| p.into_inner()) = Some(Instant::now());
    let turn = TURN.fetch_add(1, Ordering::Relaxed) + 1;
    if cfg!(not(target_os = "macos")) {
        let _ = w.hide();
        return;
    }
    #[cfg(target_os = "macos")]
    {
        fade(w, None);
        light(w.app_handle(), false);
    }
    let w = w.clone();
    std::thread::spawn(move || {
        std::thread::sleep(FADE_OUT);
        let app = w.app_handle().clone();
        let _ = app.run_on_main_thread(move || {
            if TURN.load(Ordering::Relaxed) == turn {
                let _ = w.hide();
            }
        });
    });
}

fn toggle(app: &AppHandle, icon: Rect) {
    let just_hidden = HIDDEN_AT
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .is_some_and(|t| t.elapsed() < Duration::from_millis(300));
    if just_hidden {
        return;
    }
    let Ok(w) = panel(app) else { return };
    if OPEN.load(Ordering::Relaxed) {
        return hide(&w);
    }
    let scale = w.scale_factor().unwrap_or(1.0);
    let (pos, size) = (icon.position.to_physical::<f64>(scale), icon.size.to_physical::<f64>(scale));
    let mid = pos.x + size.width / 2.0;
    // the screen the icon is on, not the one the panel was last shown on
    let mon = app.monitor_from_point(mid, pos.y + size.height / 2.0).ok().flatten();
    let k = mon.as_ref().map_or(scale, |m| m.scale_factor());
    let (pw, ph, gap) = (W * k, H * k, 6.0 * k);
    // the tip of the beak touches the menu bar; without a beak the panel keeps its distance
    let (mut x, mut y) = (mid - pw / 2.0, pos.y + size.height + if BEAK > 0.0 { 0.0 } else { gap });
    if let Some(m) = mon {
        let (o, s) = (m.position(), m.size());
        let (left, top) = (o.x as f64, o.y as f64);
        let (right, bottom) = (left + s.width as f64, top + s.height as f64);
        x = x.clamp(left + gap, (right - pw - gap).max(left + gap));
        if y + ph > bottom {
            y = pos.y - ph - gap; // a taskbar at the bottom: open upwards
        }
    }
    OPEN.store(true, Ordering::Relaxed);
    let turn = TURN.fetch_add(1, Ordering::Relaxed) + 1;
    let beak = ((mid - x) / k).clamp(34.0, W - 34.0).round() as u64;
    BEAK_X.store(beak, Ordering::Relaxed);
    let _ = w.emit_to(PANEL, "panel-open", beak);
    #[cfg(target_os = "macos")]
    {
        fade(&w, Some((x / k, y / k)));
        light(app, true);
        settle(&w, turn);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = turn;
    #[cfg(not(target_os = "macos"))]
    {
        let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
        let _ = w.show();
    }
    let _ = w.set_focus();
}

/// Open the Mac's desktop app by its id; the second id is the one it had up to 0.5.0, for somebody who
/// has updated only the menu bar app.
#[cfg(target_os = "macos")]
pub fn open_desktop_app(flags: &[&str]) {
    let quiet = std::process::Stdio::null;
    for id in ["com.multiproapp.desktop", "com.multiplace.desktop"] {
        let r = std::process::Command::new("/usr/bin/open").args(flags).args(["-b", id])
            .stdin(quiet()).stdout(quiet()).stderr(quiet()).status();
        if r.is_ok_and(|s| s.success()) {
            return;
        }
    }
}

/// Bring the window to the front. The menu bar app has none, so it opens the app that does.
pub fn show_main(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    if is_menu_bar_app(app) {
        open_desktop_app(&[]);
        return;
    }
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Asked once by the page: the first opening happens before it listens.
#[tauri::command(async)]
pub fn panel_beak() -> u64 {
    BEAK_X.load(Ordering::Relaxed)
}

#[tauri::command(async)]
pub fn hold_panel(on: bool) {
    HOLD.store(on, Ordering::Relaxed);
}

#[tauri::command(async)]
pub fn open_main(app: AppHandle) {
    let h = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(w) = h.get_webview_window(PANEL) {
            hide(&w);
        }
        show_main(&h);
    });
}

#[tauri::command(async)]
pub fn quit_app(app: AppHandle) {
    app.exit(0);
}
