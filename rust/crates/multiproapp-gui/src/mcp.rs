//! The MCP server: lets an AI (Claude, Codex, Antigravity, a local model in LM Studio…) work with
//! clones through MultiProapp.
//!
//! It is this same program started as `multiproapp-gui mcp`: the AI app starts it and talks to it over
//! stdin and stdout, one JSON-RPC message per line. So there is nothing more to install, no port is
//! opened, and it works alike on every system.
//!
//! What an AI does has to be SEEN. Every changing call is written to `ai-activity.json`; the window
//! and the menu bar panel read it and show who does what, on the clone's own page. A window that is
//! closed is opened by the first such call.
//!
//! Nothing here is irreversible: a clone can go to the Trash and come back, but erasing for good,
//! and files that hold a login (backups, exports), stay with the person at the window.
use multiproapp_core::{batch, chats, launch, paths, proc, profile, trash};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PROTOCOLS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const INSTRUCTIONS: &str = "MultiProapp runs several clones of one desktop app side by side, each with its own login. \
Call list_clones or list_apps first and use the app and clone names exactly as they are returned. \
The person sees every change in the MultiProapp window. A new clone is signed out: the person signs in themselves. \
Ask before stopping a clone (unsaved work) or moving one to the Trash.";

/* ------------------------------------------------------------------ what the window shows */

#[derive(Serialize, Deserialize, Clone)]
pub struct Event {
    id: String,
    /// Grows with every write, so a reader can ask for what is new.
    rev: u64,
    /// Seconds since 1970 of the last change.
    at: u64,
    client: String,
    /// create, clone, launch, stop, rename, trash, restore, sessions, show
    verb: String,
    app: String,
    names: Vec<String>,
    /// working, done, failed
    state: String,
    note: String,
}

fn root_file(name: &str) -> Option<PathBuf> {
    let r = paths::root().ok()?;
    std::fs::create_dir_all(&r).ok()?;
    Some(r.join(name))
}

fn open_lock(name: &str) -> Option<File> {
    OpenOptions::new().create(true).truncate(false).write(true).open(root_file(name)?).ok()
}

/// Held by the desktop window for as long as it runs; the system frees it even after a crash.
static WINDOW: Mutex<Option<File>> = Mutex::new(None);

/// Called by the window's own process at start.
pub fn window_is_here() {
    if let Some(f) = open_lock("window.lock") {
        if f.try_lock().is_ok() {
            *WINDOW.lock().unwrap() = Some(f);
        }
    }
}

fn window_runs() -> bool {
    open_lock("window.lock").is_some_and(|f| f.try_lock().is_err())
}

fn read_events() -> Vec<Event> {
    root_file("ai-activity.json")
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// What an AI did since `after`, oldest first; nothing older than a few seconds, so a window opened
/// later does not replay the day.
#[tauri::command(async)]
pub fn ai_activity(after: u64) -> Vec<Event> {
    let now = now();
    read_events().into_iter().filter(|e| e.rev > after && now.saturating_sub(e.at) < 15).collect()
}

/// The program an AI app has to start. An AppImage is mounted anew each time, so its own file it is.
#[tauri::command(async)]
pub fn mcp_command() -> Result<String, String> {
    if let Ok(p) = std::env::var("APPIMAGE") {
        return Ok(p);
    }
    std::env::current_exe().map(|p| p.display().to_string()).map_err(|e| e.to_string())
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Adds or updates one event. Showing is a courtesy: a full disk must not stop the work itself.
fn post(e: &mut Event) {
    let Some(lock) = open_lock("ai-activity.lock") else { return };
    if lock.lock().is_err() {
        return;
    }
    let mut all = read_events();
    e.rev = all.iter().map(|x| x.rev).max().unwrap_or(0) + 1;
    e.at = now();
    all.retain(|x| x.id != e.id);
    all.push(e.clone());
    let skip = all.len().saturating_sub(20);
    let Some(f) = root_file("ai-activity.json") else { return };
    let tmp = f.with_extension("tmp");
    // written aside and swapped in, so the window never reads half a file
    if serde_json::to_vec(&all[skip..]).ok().and_then(|b| std::fs::write(&tmp, b).ok()).is_some() {
        let _ = std::fs::rename(&tmp, &f);
    }
}

/// Opens the MultiProapp window, or brings it to the front (on a Mac; elsewhere a running window
/// raises itself when it reads the "show" event).
fn open_window(front: bool) {
    #[cfg(target_os = "macos")]
    {
        let exe = std::env::current_exe().unwrap_or_default();
        let flags: &[&str] = if front { &[] } else { &["-g"] };
        match exe.ancestors().find(|p| p.extension().is_some_and(|x| x == "app")) {
            Some(b) if !b.to_string_lossy().contains("Menu Bar") => {
                let quiet = std::process::Stdio::null;
                let _ = std::process::Command::new("/usr/bin/open").args(flags).arg(b)
                    .stdin(quiet()).stdout(quiet()).stderr(quiet()).status();
            }
            _ => crate::tray::open_desktop_app(flags),
        };
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = front;
        if window_runs() {
            return;
        }
        let Ok(exe) = mcp_command() else { return };
        let quiet = std::process::Stdio::null;
        let mut c = std::process::Command::new(exe);
        c.stdin(quiet()).stdout(quiet()).stderr(quiet());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0000_0008 | 0x0000_0200); // detached, own group: it outlives the AI app
        }
        let _ = c.spawn();
    }
}

/* ------------------------------------------------------------------ the server */

static OUT: Mutex<()> = Mutex::new(());
static CLIENT: Mutex<String> = Mutex::new(String::new());
/// One change at a time, whatever the AI sends at once.
static CHANGING: Mutex<()> = Mutex::new(());
static OPENED: AtomicBool = AtomicBool::new(false);

fn send(v: &Value) {
    let _g = OUT.lock().unwrap_or_else(|e| e.into_inner());
    let mut o = std::io::stdout();
    let _ = writeln!(o, "{v}");
    let _ = o.flush();
}

/// An AI app inside a clone starts this server with the clone's environment. Apps launched from here
/// must not inherit it, and the clones have to be looked for in the real home.
fn clean_environment() {
    for (k, _) in std::env::vars_os() {
        let n = k.to_string_lossy().to_uppercase();
        if ["ELECTRON_", "CODEX_", "DSH_", "HERMES_", "MOLTEN_GLASS_", "CLAUDE"].iter().any(|p| n.starts_with(p)) || n == "NODE_OPTIONS" {
            std::env::remove_var(&k);
        }
    }
    if let Some(real) = std::env::var("HOME").ok().as_deref().and_then(real_home) {
        std::env::set_var("HOME", real);
    }
}

/// `/Users/me/Library/Application Support/MultiProapp/Profiles/antigravity/Work/home` → `/Users/me`
fn real_home(home: &str) -> Option<&str> {
    let i = home.find("/Library/Application Support/")?;
    home[i..].contains("/Profiles/").then(|| &home[..i])
}

pub fn serve() {
    clean_environment();
    let mut working: Vec<std::thread::JoinHandle<()>> = Vec::new();
    for line in std::io::stdin().lock().split(b'\n') {
        let Ok(line) = line else { break };
        let text = String::from_utf8_lossy(&line);
        let text = text.trim().trim_start_matches('\u{feff}');
        if text.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(text) {
            Ok(v) => v,
            Err(e) => {
                send(&json!({"jsonrpc":"2.0","id":null,"error":{"code":-32700,"message":format!("not JSON: {e}")}}));
                continue;
            }
        };
        working.retain(|w| !w.is_finished());
        // the 2025-03-26 protocol allows several messages in one array
        let many = if let Value::Array(a) = msg { a } else { vec![msg] };
        for m in many {
            // A call may take minutes (copying a big clone); pings must be answered meanwhile.
            if m["method"] == "tools/call" {
                working.push(std::thread::spawn(move || answer(&m)));
            } else {
                answer(&m);
            }
        }
    }
    // The AI app has gone; let a copy or a rename that is under way finish.
    for w in working {
        let _ = w.join();
    }
}

fn answer(m: &Value) {
    let Some(id) = m.get("id").filter(|i| !i.is_null()) else { return }; // a notification
    let Some(method) = m["method"].as_str() else {
        if m.get("result").is_none() && m.get("error").is_none() {
            send(&json!({"jsonrpc":"2.0","id":id,"error":{"code":-32600,"message":"no method"}}));
        }
        return;
    };
    let r = match method {
        "initialize" => Ok(initialize(&m["params"])),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => call(&m["params"]),
        _ => Err((-32601, format!("no such method: {method}"))),
    };
    send(&match r {
        Ok(r) => json!({"jsonrpc":"2.0","id":id,"result":r}),
        Err((code, message)) => json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}),
    });
}

fn initialize(p: &Value) -> Value {
    let info = &p["clientInfo"];
    *CLIENT.lock().unwrap() = client_name(info["title"].as_str().or(info["name"].as_str()).unwrap_or(""));
    let asked = p["protocolVersion"].as_str().unwrap_or("");
    let v = PROTOCOLS.iter().find(|x| **x == asked).unwrap_or(&PROTOCOLS[0]);
    json!({
        "protocolVersion": v,
        "capabilities": { "tools": {} },
        "serverInfo": { "name": "multiproapp", "title": "MultiProapp", "version": env!("CARGO_PKG_VERSION") },
        "instructions": INSTRUCTIONS,
    })
}

/// The AI's name as a person knows it. It comes from outside, so it is cut short and kept plain.
fn client_name(s: &str) -> String {
    let l = s.to_lowercase();
    let known = [("claude-code", "Claude Code"), ("claude", "Claude"), ("codex", "Codex"), ("antigravity", "Antigravity"),
                 ("lm-studio", "LM Studio"), ("lmstudio", "LM Studio"), ("cursor", "Cursor")];
    if let Some((_, n)) = known.iter().find(|(k, _)| l.contains(k)) {
        return n.to_string();
    }
    let s: String = s.chars().filter(|c| !c.is_control()).take(32).collect();
    if s.trim().is_empty() { "AI".into() } else { s.trim().into() }
}

/* ------------------------------------------------------------------ the tools */

fn tools() -> Value {
    let app = json!({"type":"string","description":"App name as returned by list_apps or list_clones, e.g. \"Claude\""});
    let name = json!({"type":"string","description":"Clone name as returned by list_clones, e.g. \"Work\""});
    let chat_side = |what: &str| json!({"type":"string","description":format!("{what}: a clone name, or \"main\" for the app itself")});
    let tool = |n: &str, title: &str, d: &str, props: Value, need: &[&str], read: bool, hurts: bool| {
        json!({"name":n,"title":title,"description":d,
            "inputSchema":{"type":"object","properties":props,"required":need,"additionalProperties":false},
            "annotations":{"title":title,"readOnlyHint":read,"destructiveHint":hurts,"openWorldHint":false}})
    };
    json!([
        tool("list_apps", "List apps", "Apps on this computer that can be cloned, with how many clones each has.", json!({}), &[], true, false),
        tool("list_clones", "List clones", "Existing clones and whether each one is running now. Give app to see only that app's clones.",
            json!({"app":app}), &[], true, false),
        tool("create_clones", "Create clones", "Create one or more clones of an app (at most 20). Each opens as its own window with its own login and starts signed out. With copy_from, the new clones are copies of that clone, including its login.",
            json!({"app":app,"names":{"type":"array","items":{"type":"string"},"description":"A name for each new clone: letters, digits, spaces, _ and -, beginning with a letter or digit"},
                   "copy_from":{"type":"string","description":"Optional: an existing clone of the same app to copy"}}), &["app","names"], false, false),
        tool("launch_clone", "Launch a clone", "Open a clone in its own window. Does nothing if it is already running.",
            json!({"app":app,"name":name}), &["app","name"], false, false),
        tool("stop_clone", "Stop a clone", "Ask a clone to quit and wait up to 20 seconds. It is never forced, so it may refuse (an unsaved document, for example).",
            json!({"app":app,"name":name}), &["app","name"], false, true),
        tool("rename_clone", "Rename a clone", "Give a stopped clone another name. Its login and data stay.",
            json!({"app":app,"name":name,"new_name":{"type":"string","description":"The new name"}}), &["app","name","new_name"], false, false),
        tool("trash_clone", "Move a clone to the Trash", "Move a stopped clone to MultiProapp's Trash. It can be restored with restore_clone; only the person can erase it for good.",
            json!({"app":app,"name":name}), &["app","name"], false, true),
        tool("list_trash", "List the Trash", "Deleted clones that can be restored, with the id restore_clone needs.", json!({}), &[], true, false),
        tool("restore_clone", "Restore a clone", "Put a deleted clone back from the Trash.",
            json!({"id":{"type":"string","description":"The id returned by list_trash"}}), &["id"], false, false),
        tool("list_sessions", "List sessions", "Titles of the sessions stored in one clone. Works for Claude (Claude Code), ChatGPT (Codex), Antigravity, Grok Build, DeepSeek Harness, Hermes, OpenCode, Goose, Kimi Code and Factory.",
            json!({"app":app,"clone":chat_side("Where to look")}), &["app","clone"], true, false),
        tool("copy_sessions", "Copy sessions", "Copy sessions from one clone to another, or to and from the app itself. The originals stay. The destination has to be closed; Claude may stay open and shows the copies after a restart. Works for Claude (Claude Code), ChatGPT (Codex), Antigravity, Grok Build, DeepSeek Harness, Hermes, OpenCode, Goose, Kimi Code and Factory.",
            json!({"app":app,"from":chat_side("Where the sessions are"),"to":chat_side("Where the copies go"),
                   "ids":{"type":"array","items":{"type":"string"},"description":"Session ids returned by list_sessions"}}), &["app","from","to","ids"], false, false),
        tool("show_window", "Show MultiProapp", "Bring the MultiProapp window to the front, at an app's page if app is given.",
            json!({"app":app}), &[], false, false),
    ])
}

type Rpc = Result<Value, (i64, String)>;

fn call(p: &Value) -> Rpc {
    let name = p["name"].as_str().unwrap_or("").to_string();
    if !tools().as_array().unwrap().iter().any(|t| t["name"] == name.as_str()) {
        return Err((-32602, format!("no such tool: {name}")));
    }
    let args = p["arguments"].clone();
    let token = p["_meta"].get("progressToken").cloned();
    // "Still working" every few seconds, for apps that would otherwise give up waiting.
    let (done, wait) = mpsc::channel::<()>();
    let beat = token.map(|token| {
        std::thread::spawn(move || {
            let mut n = 0;
            while let Err(mpsc::RecvTimeoutError::Timeout) = wait.recv_timeout(Duration::from_secs(5)) {
                n += 5;
                send(&json!({"jsonrpc":"2.0","method":"notifications/progress","params":{"progressToken":token,"progress":n}}));
            }
        })
    });
    let r = std::panic::catch_unwind(|| run(&name, &args)).unwrap_or_else(|_| Err("MultiProapp hit an unexpected error".into()));
    drop(done);
    if let Some(b) = beat {
        let _ = b.join(); // no progress may follow the answer
    }
    let (text, failed) = match r {
        Ok(v) => (if let Value::String(s) = v { s } else { v.to_string() }, false),
        Err(e) => (e, true),
    };
    Ok(json!({ "content": [{ "type": "text", "text": text }], "isError": failed }))
}

/// Shows the person what is being done while it is done, and how it ended.
fn shown<T>(verb: &str, app: &str, names: &[String], work: impl FnOnce() -> Result<(T, String), String>) -> Result<T, String> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut e = Event {
        id: format!("{}-{}-{}", std::process::id(), now(), N.fetch_add(1, Ordering::Relaxed)),
        rev: 0,
        at: 0,
        client: match CLIENT.lock().unwrap().as_str() {
            "" => "AI".into(),
            c => c.to_string(),
        },
        verb: verb.into(),
        app: app.into(),
        names: names.to_vec(),
        state: "working".into(),
        note: String::new(),
    };
    post(&mut e);
    // Once per connection: if the person closes the window after that, it stays closed.
    if verb != "show" && !OPENED.swap(true, Ordering::Relaxed) && !window_runs() {
        open_window(false);
    }
    let r = work();
    (e.state, e.note) = match &r {
        Ok((_, note)) => ("done".into(), note.clone()),
        Err(why) => ("failed".into(), why.clone()),
    };
    post(&mut e);
    r.map(|(v, _)| v)
}

/// A word the AI must give. Small models send numbers where words are asked for; those are fine too.
fn word(a: &Value, k: &str) -> Result<String, String> {
    let s = match &a[k] {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    if s.is_empty() { Err(format!("'{k}' is missing")) } else { Ok(s) }
}

fn words(a: &Value, k: &str) -> Result<Vec<String>, String> {
    let v: Vec<String> = match &a[k] {
        Value::Array(v) => v.iter().filter_map(|x| x.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
        Value::String(s) if !s.trim().is_empty() => vec![s.trim().to_string()],
        _ => vec![],
    };
    if v.is_empty() { Err(format!("'{k}' needs at least one entry")) } else { Ok(v) }
}

/// "Google Chrome" and "google-chrome" are the same app (see `keyOf` in app.js).
fn key(s: &str) -> String {
    s.to_lowercase().split_whitespace().collect::<Vec<_>>().join("-")
}

fn list_all() -> Result<Vec<profile::Profile>, String> {
    profile::list().map_err(|e| e.to_string())
}

/// The clone the AI means, or an error that says what there is.
fn find(app: &str, name: &str) -> Result<profile::Profile, String> {
    let all = list_all()?;
    let (mut mine, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|p| key(&p.app) == key(app));
    if mine.is_empty() {
        let mut apps: Vec<String> = rest.into_iter().map(|p| p.app).collect();
        apps.dedup();
        return Err(format!("{app} has no clones. Apps with clones: {}", none_or(apps)));
    }
    let at = mine.iter().position(|p| p.name == name).or_else(|| mine.iter().position(|p| p.name.to_lowercase() == name.to_lowercase()));
    match at {
        Some(i) => Ok(mine.swap_remove(i)),
        None => Err(format!("{app} has no clone named '{name}'. Its clones: {}", none_or(mine.into_iter().map(|p| p.name).collect()))),
    }
}

fn none_or(v: Vec<String>) -> String {
    if v.is_empty() { "none".into() } else { v.join(", ") }
}

/// The name to file a new clone under: the app's own, as the window shows it.
fn app_to_clone(app: &str) -> Result<String, String> {
    let there = crate::detect_apps();
    if let Some(a) = there.iter().find(|a| key(&a.name) == key(app)) {
        return Ok(a.name.clone());
    }
    let list = || none_or(there.iter().map(|a| a.name.clone()).collect());
    // A path would become part of a folder name; the window takes those, an AI gets the list.
    if app.contains(['/', '\\']) || app.contains("..") {
        return Err(format!("give an app name, not a path. Apps that can be cloned: {}", list()));
    }
    match launch::resolve_app(app) {
        Err(_) => Err(format!("'{app}' is not installed. Apps that can be cloned: {}", list())),
        Ok(p) if multiproapp_core::adapter::kind_of(&p).is_none() => {
            Err(format!("{app} keeps one login for every window, so a clone would not be separate. Apps that can be cloned: {}", list()))
        }
        Ok(p) => Ok(p.file_stem().and_then(|s| s.to_str()).filter(|_| cfg!(target_os = "macos")).unwrap_or(app).to_string()),
    }
}

fn state_of(p: &profile::Profile) -> &'static str {
    if p.running { "running" } else if p.certain { "stopped" } else { "unknown" }
}

fn side(app: &str, name: &str) -> Result<(String, String), String> {
    if name.eq_ignore_ascii_case("main") {
        let a = list_all()?.into_iter().find(|p| key(&p.app) == key(app)).map(|p| p.app);
        return Ok((a.map_or_else(|| app_to_clone(app), Ok)?, "main".into()));
    }
    find(app, name).map(|p| (p.app, p.name))
}

fn chats_ok(app: &str) -> Result<(), String> {
    if chats::supported(app) {
        return Ok(());
    }
    Err(format!("sessions of {app} cannot be copied from here: only Claude (Claude Code), ChatGPT (Codex), Antigravity, Grok Build, DeepSeek Harness, Hermes, OpenCode, Goose, Kimi Code and Factory."))
}

fn run(tool: &str, a: &Value) -> Result<Value, String> {
    let err = |e: multiproapp_core::Error| e.to_string();
    let changing = || CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    match tool {
        "list_apps" => {
            let all = list_all()?;
            let mut v: Vec<(String, bool)> = crate::detect_apps().into_iter().map(|a| (a.name, true)).collect();
            for p in &all {
                if !v.iter().any(|(n, _)| key(n) == key(&p.app)) {
                    v.push((p.app.clone(), false));
                }
            }
            Ok(json!({ "apps": v.iter().map(|(n, on)| json!({"app":n,"installed":on,"clones":all.iter().filter(|p| key(&p.app) == key(n)).count()})).collect::<Vec<_>>() }))
        }
        "list_clones" => {
            let only = word(a, "app").ok();
            let v: Vec<Value> = list_all()?.iter().filter(|p| only.as_ref().is_none_or(|o| key(o) == key(&p.app)))
                .map(|p| json!({"app":p.app,"name":p.name,"state":state_of(p)})).collect();
            Ok(json!({ "clones": v }))
        }
        "create_clones" => {
            let (app, names) = (word(a, "app")?, words(a, "names")?);
            let from = word(a, "copy_from").ok();
            let _g = changing();
            let (app, from) = match from {
                Some(f) => find(&app, &f).map(|p| (p.app, Some(p.name)))?,
                None => {
                    // an app that has clones already keeps them together in one folder
                    let there = list_all()?.into_iter().find(|p| key(&p.app) == key(&app)).map(|p| p.app);
                    (there.map_or_else(|| app_to_clone(&app), Ok)?, None)
                }
            };
            shown(if from.is_some() { "clone" } else { "create" }, &app, &names, || {
                let r = match &from {
                    Some(f) => batch::clone_many(&app, f, &names),
                    None => batch::create_many(&app, &names),
                };
                let bad: Vec<String> = r.iter().filter(|i| !i.ok).map(|i| format!("{}: {}", i.name, i.error.clone().unwrap_or_default())).collect();
                if bad.len() == r.len() {
                    return Err(bad.join("; "));
                }
                let made: Vec<&str> = r.iter().filter(|i| i.ok).map(|i| i.name.as_str()).collect();
                Ok((json!({"app":app,"created":made,"failed":bad}), bad.join("; ")))
            })
        }
        "launch_clone" => {
            let p = find(&word(a, "app")?, &word(a, "name")?)?;
            let _g = changing();
            shown("launch", &p.app, std::slice::from_ref(&p.name), || {
                let up = || proc::sweep(&p.data_dir).is_open();
                if up() {
                    return Ok((json!(format!("{} · {} is already running.", p.app, p.name)), String::new()));
                }
                profile::launch_profile(&p.app, &p.app, &p.name, &[]).map_err(err)?;
                // "launched" is said only when it can be seen running
                let end = Instant::now() + Duration::from_secs(20);
                while !up() {
                    if Instant::now() > end {
                        return Err(format!("{} · {} was started, but no window process appeared within 20 seconds", p.app, p.name));
                    }
                    std::thread::sleep(Duration::from_millis(400));
                }
                Ok((json!(format!("{} · {} is running.", p.app, p.name)), String::new()))
            })
        }
        "stop_clone" => {
            let p = find(&word(a, "app")?, &word(a, "name")?)?;
            let _g = changing();
            shown("stop", &p.app, std::slice::from_ref(&p.name), || {
                if profile::stop(&p.app, &p.name, 20).map_err(err)? {
                    Ok((json!(format!("{} · {} is stopped.", p.app, p.name)), String::new()))
                } else {
                    Err(format!("{} · {} did not quit. It is never forced: the person can close it in the app itself.", p.app, p.name))
                }
            })
        }
        "rename_clone" => {
            let (p, new) = (find(&word(a, "app")?, &word(a, "name")?)?, word(a, "new_name")?);
            let _g = changing();
            shown("rename", &p.app, &[p.name.clone(), new.clone()], || {
                profile::rename(&p.app, &p.name, &new).map_err(err)?;
                Ok((json!(format!("{} · {} is now named {new}.", p.app, p.name)), String::new()))
            })
        }
        "trash_clone" => {
            let p = find(&word(a, "app")?, &word(a, "name")?)?;
            let _g = changing();
            shown("trash", &p.app, std::slice::from_ref(&p.name), || {
                let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S").to_string();
                let to = profile::delete_to_trash(&p.app, &p.name, &stamp).map_err(err)?;
                let id = to.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                Ok((json!({"moved_to_trash":format!("{} · {}", p.app, p.name),"restore_id":id}), String::new()))
            })
        }
        "list_trash" => {
            let v: Vec<Value> = trash::list().map_err(err)?.into_iter().filter(|i| i.restorable)
                .map(|i| json!({"id":i.id,"app":i.app,"name":i.name,"deleted_at":i.deleted_at})).collect();
            Ok(json!({ "trash": v }))
        }
        "restore_clone" => {
            let id = word(a, "id")?;
            let it = trash::list().map_err(err)?.into_iter().find(|i| i.id == id && i.restorable);
            let Some(it) = it else { return Err(format!("'{id}' is not in the Trash; take an id from list_trash")) };
            let (app, name) = (it.app.unwrap_or_default(), it.name.unwrap_or_default());
            let _g = changing();
            shown("restore", &app, std::slice::from_ref(&name), || {
                trash::restore(&id).map_err(err)?;
                Ok((json!(format!("{app} · {name} is back.")), String::new()))
            })
        }
        "list_sessions" => {
            let (app, at) = side(&word(a, "app")?, &word(a, "clone")?)?;
            chats_ok(&app)?;
            Ok(json!({ "sessions": chats::list(&app, &at).map_err(err)?.iter().map(|c| json!({"id":c.id,"title":c.title,"archived":c.archived})).collect::<Vec<_>>() }))
        }
        "copy_sessions" => {
            let (app, from) = side(&word(a, "app")?, &word(a, "from")?)?;
            let (_, to) = side(&app, &word(a, "to")?)?;
            let ids = words(a, "ids")?;
            chats_ok(&app)?;
            if from == to {
                return Err("'from' and 'to' are the same place".into());
            }
            let _g = changing();
            shown("sessions", &app, &[from.clone(), to.clone()], || {
                let c = chats::copy(&app, &from, &to, &ids).map_err(err)?;
                Ok((json!({"copied":c.copied,"already_there":c.skipped}), c.copied.to_string()))
            })
        }
        "show_window" => {
            let app = word(a, "app").unwrap_or_default();
            shown("show", &app, &[], || {
                open_window(true);
                Ok((json!("The MultiProapp window is open."), String::new()))
            })
        }
        _ => Err(format!("no such tool: {tool}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clones_home_leads_back_to_the_real_one() {
        assert_eq!(real_home("/Users/me/Library/Application Support/MultiProapp/Profiles/antigravity/Work/home"), Some("/Users/me"));
        assert_eq!(real_home("/Users/me"), None);
    }

    #[test]
    fn arguments_of_small_models_are_understood() {
        assert_eq!(words(&json!({"names":"Work"}), "names").unwrap(), ["Work"]);
        assert_eq!(words(&json!({"names":["A"," ","B "]}), "names").unwrap(), ["A", "B"]);
        assert!(words(&json!({}), "names").is_err());
        assert_eq!(word(&json!({"name":2}), "name").unwrap(), "2");
        assert!(word(&json!(null), "name").is_err());
    }

    #[test]
    fn an_unknown_protocol_gets_the_newest_and_a_known_one_itself() {
        assert_eq!(initialize(&json!({"protocolVersion":"2024-11-05"}))["protocolVersion"], "2024-11-05");
        assert_eq!(initialize(&json!({"protocolVersion":"1999-01-01"}))["protocolVersion"], PROTOCOLS[0]);
    }

    #[test]
    fn every_tool_is_handled_and_every_required_word_is_described() {
        for t in tools().as_array().unwrap() {
            for r in t["inputSchema"]["required"].as_array().unwrap() {
                assert!(t["inputSchema"]["properties"].get(r.as_str().unwrap()).is_some(), "{t}");
            }
            assert!(include_str!("mcp.rs").contains(&format!("{} => {{", t["name"])), "{} has no handler", t["name"]);
        }
    }
}
